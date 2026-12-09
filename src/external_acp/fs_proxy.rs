//! Client-side filesystem for agents that route file access through ACP
//! (`fs/read_text_file`, `fs/write_text_file`).
//!
//! Every request is untrusted. A path is accepted only when it is absolute,
//! has no `..` component, and resolves (symlinks followed, at the time of
//! use) inside one of the session roots. Writes are also refused under the
//! protected directory names the sandbox guards (`.git`, `.vtcode`, ...), at
//! any depth, and replace the target atomically (temp file plus rename) so a
//! failed write never leaves a truncated file behind.
//!
//! Threat model: the proxy confines what the agent's *model* can be steered
//! into reading or writing through VT Code. It is not a boundary against the
//! agent process itself, which runs as the same user (its own tools and the
//! agent sandbox govern that), so check-then-use races with that process are
//! out of scope.

use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use agent_client_protocol::v1::schema::{
    ReadTextFileRequest, ReadTextFileResponse, WriteTextFileRequest, WriteTextFileResponse,
};
use anyhow::{Context, Result, bail};
use vtcode_commons::paths::canonicalize;
use vtcode_core::sandboxing::PROTECTED_WRITABLE_ROOT_DIR_NAMES;

/// Largest file the proxy reads, in bytes. Agents page through bigger files
/// with `line` and `limit` against their own tools; this cap bounds memory
/// and the reply frame.
pub(crate) const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;

/// The filesystem view one agent connection may use.
#[derive(Debug, Clone)]
pub(crate) struct FsProxy {
    /// Canonical session roots.
    roots: Vec<PathBuf>,
}

impl FsProxy {
    /// Build the proxy for `roots` (the session cwd plus any additional
    /// directories). Fails when a root cannot be resolved.
    pub(crate) fn new<'a>(roots: impl IntoIterator<Item = &'a Path>) -> Result<Self> {
        let roots = roots
            .into_iter()
            .map(|root| canonicalize(root).with_context(|| format!("cannot resolve session root {}", root.display())))
            .collect::<Result<Vec<_>>>()?;
        if roots.is_empty() {
            bail!("the filesystem proxy needs at least one session root");
        }
        Ok(Self { roots })
    }

    /// Serve `fs/read_text_file`. `line` is 1-based; `limit` caps the
    /// number of lines returned. Line endings are kept as stored.
    pub(crate) fn read_text_file(&self, request: &ReadTextFileRequest) -> Result<ReadTextFileResponse> {
        let path = self.resolve_existing(&request.path)?;
        let metadata = fs::metadata(&path).with_context(|| format!("cannot read {}", request.path.display()))?;
        if !metadata.is_file() {
            bail!("{} is not a regular file", request.path.display());
        }
        if metadata.len() > MAX_READ_BYTES {
            bail!("{} is larger than the {MAX_READ_BYTES}-byte read limit", request.path.display());
        }
        let bytes = fs::read(&path).with_context(|| format!("cannot read {}", request.path.display()))?;
        let text = String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8 text", request.path.display()))?;
        Ok(ReadTextFileResponse::new(slice_lines(&text, request.line, request.limit)))
    }

    /// Serve `fs/write_text_file`: create or replace the file, creating
    /// missing parent directories inside the root.
    pub(crate) fn write_text_file(&self, request: &WriteTextFileRequest) -> Result<WriteTextFileResponse> {
        let target = self.resolve_for_write(&request.path)?;
        let parent = target
            .parent()
            .with_context(|| format!("{} has no parent directory", request.path.display()))?;
        fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
        // The parent now exists; re-resolve it so a directory swapped for a
        // symlink between the check and the create is caught.
        let resolved_parent = canonicalize(parent).with_context(|| format!("cannot resolve {}", parent.display()))?;
        let target = resolved_parent.join(target.file_name().unwrap_or_default());
        self.require_writable(&target, &request.path)?;

        let existing = fs::metadata(&target).ok();
        if existing.as_ref().is_some_and(|metadata| !metadata.is_file()) {
            bail!("{} is not a regular file", request.path.display());
        }
        let mut staged = tempfile::NamedTempFile::new_in(&resolved_parent)
            .with_context(|| format!("cannot stage a write in {}", resolved_parent.display()))?;
        staged
            .write_all(request.content.as_bytes())
            .and_then(|()| staged.as_file().sync_all())
            .with_context(|| format!("cannot write {}", request.path.display()))?;
        if let Some(metadata) = existing {
            // A staged file is created owner-only; keep the original mode.
            fs::set_permissions(staged.path(), metadata.permissions())
                .with_context(|| format!("cannot keep the permissions of {}", request.path.display()))?;
        }
        staged
            .persist(&target)
            .map_err(|error| error.error)
            .with_context(|| format!("cannot replace {}", request.path.display()))?;
        Ok(WriteTextFileResponse::new())
    }

    /// Resolve an existing path, following symlinks, and require it inside a root.
    fn resolve_existing(&self, path: &Path) -> Result<PathBuf> {
        require_plain_absolute(path)?;
        let resolved = canonicalize(path).with_context(|| format!("cannot resolve {}", path.display()))?;
        self.require_contained(&resolved, path)?;
        Ok(resolved)
    }

    /// Resolve a write target that may not exist yet: the nearest existing
    /// ancestor is canonicalized (following symlinks) and the missing tail
    /// appended. The result must be a writable path inside a root.
    fn resolve_for_write(&self, path: &Path) -> Result<PathBuf> {
        require_plain_absolute(path)?;
        let mut existing = path;
        let mut missing_tail = Vec::new();
        // `symlink_metadata` counts a dangling symlink as present, so it is
        // canonicalized below and rejected rather than written through.
        while fs::symlink_metadata(existing).is_err() {
            let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                bail!("cannot resolve {}", path.display());
            };
            missing_tail.push(name);
            existing = parent;
        }
        let mut resolved = canonicalize(existing).with_context(|| format!("cannot resolve {}", path.display()))?;
        resolved.extend(missing_tail.into_iter().rev());
        self.require_writable(&resolved, path)?;
        Ok(resolved)
    }

    fn require_writable(&self, resolved: &Path, requested: &Path) -> Result<()> {
        let relative = self.require_contained(resolved, requested)?;
        if relative.as_os_str().is_empty() {
            bail!("{} is a workspace root, not a file", requested.display());
        }
        if let Some(protected) = relative.components().find_map(|component| match component {
            Component::Normal(name) => PROTECTED_WRITABLE_ROOT_DIR_NAMES
                .iter()
                .find(|protected| name.eq_ignore_ascii_case(protected)),
            _ => None,
        }) {
            bail!("writes under `{protected}` are not allowed: {}", requested.display());
        }
        Ok(())
    }

    /// The path relative to the root that contains it (empty for a root).
    fn require_contained<'a>(&self, resolved: &'a Path, requested: &Path) -> Result<&'a Path> {
        self.roots
            .iter()
            .find_map(|root| resolved.strip_prefix(root).ok())
            .with_context(|| format!("{} is outside the session workspace", requested.display()))
    }
}

/// Require an absolute path with no `..` or `.` components. ACP paths are
/// absolute by contract; anything else is refused instead of guessed at.
fn require_plain_absolute(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        bail!("{} is not an absolute path", path.display());
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        bail!("{} contains `.` or `..` components", path.display());
    }
    Ok(())
}

/// Lines `line..line + limit` (1-based), keeping their terminators.
fn slice_lines(text: &str, line: Option<u32>, limit: Option<u32>) -> String {
    if line.is_none() && limit.is_none() {
        return text.to_string();
    }
    let skip = line.map_or(0, |line| line.saturating_sub(1) as usize);
    let take = limit.map_or(usize::MAX, |limit| limit as usize);
    text.split_inclusive('\n').skip(skip).take(take).collect()
}

#[cfg(test)]
mod tests;
