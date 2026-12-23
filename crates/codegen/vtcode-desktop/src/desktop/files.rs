//! Workspace files on disk: the bounded listing behind the Files tab, bounded
//! previews, the current branch, and confined rename and trash.
//!
//! Everything here touches the filesystem, so call it from a background task.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod model;
mod mutate;

pub(super) use model::{
    SEARCH_MAX_HITS, SNAPSHOT_MAX_DEPTH, SNAPSHOT_MAX_ENTRIES, WorkspaceSnapshot, fuzzy_search, scan_snapshot,
};
#[cfg(test)]
pub(super) use mutate::trash_entry_into;
pub(super) use mutate::{rename_entry, trash_entry, validated_file_name};

/// Text preview bound. Enough for almost every source file, and small enough
/// to highlight without a visible pause.
const MAX_PREVIEW_BYTES: usize = 256 * 1024;
/// Image read bound for thumbnails and previews.
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
/// Parent directories searched for a repository. Git itself has no limit; this
/// only stops a pathological mount.
const MAX_REPOSITORY_DEPTH: usize = 32;

/// One workspace entry in the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileEntry {
    /// Path relative to the workspace root, using `/` separators.
    pub rel_path: String,
    /// Nesting depth below the root; the root's children are depth 0.
    pub depth: usize,
    pub is_dir: bool,
}

/// Final segment of a workspace-relative path.
pub(super) fn file_name(rel_path: &str) -> &str {
    rel_path.rsplit('/').next().unwrap_or(rel_path)
}

/// What a file preview can show.
pub(super) enum FilePreview {
    Text { text: String, truncated: bool },
    Image(Arc<gpui_kit::Image>),
}

/// Resolve a file for reading. Relative paths stay inside the workspace, and a
/// symlink that leaves it fails. Absolute paths come only from an explicit
/// drop, paste, or picker choice, so they resolve directly.
pub(super) fn resolve_readable(root: &Path, path: &Path) -> Option<PathBuf> {
    let resolved = if path.is_absolute() {
        vtcode_commons::paths::canonicalize(path).ok()?
    } else {
        vtcode_commons::paths::resolve_workspace_path(root, path).ok()?
    };
    // Opening a fifo or a device could block forever.
    fs::metadata(&resolved).ok()?.is_file().then_some(resolved)
}

/// The renderer's decoder for a provider-supported image extension. The shared
/// allowlist decides what counts as an image.
fn image_format(path: &str) -> Option<gpui_kit::ImageFormat> {
    if !vtcode_commons::image::has_supported_image_extension(Path::new(path)) {
        return None;
    }
    match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "png" => Some(gpui_kit::ImageFormat::Png),
        "jpg" | "jpeg" => Some(gpui_kit::ImageFormat::Jpeg),
        "gif" => Some(gpui_kit::ImageFormat::Gif),
        "webp" => Some(gpui_kit::ImageFormat::Webp),
        _ => None,
    }
}

/// Bounded image bytes, ready for the renderer to decode.
pub(super) fn read_image(root: &Path, path: &str) -> Option<Arc<gpui_kit::Image>> {
    let format = image_format(path)?;
    let resolved = resolve_readable(root, Path::new(path))?;
    if fs::metadata(&resolved).ok()?.len() > MAX_IMAGE_BYTES {
        return None;
    }
    Some(Arc::new(gpui_kit::Image::from_bytes(format, fs::read(&resolved).ok()?)))
}

/// Preview one workspace file. `None` for a missing file, one outside the
/// workspace, and one that is neither text nor a supported image.
pub(super) fn read_preview(root: &Path, rel_path: &str) -> Option<FilePreview> {
    if image_format(rel_path).is_some() {
        return read_image(root, rel_path).map(FilePreview::Image);
    }
    let file = fs::File::open(resolve_readable(root, Path::new(rel_path))?).ok()?;
    // One extra byte detects truncation even when the file is still growing.
    let mut bytes = Vec::new();
    let _read = file.take((MAX_PREVIEW_BYTES + 1) as u64).read_to_end(&mut bytes).ok()?;
    let truncated = bytes.len() > MAX_PREVIEW_BYTES;
    bytes.truncate(MAX_PREVIEW_BYTES);
    if bytes.contains(&0_u8) {
        return None;
    }
    // A multi-byte character may straddle the bound.
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(bytes.get(..error.valid_up_to())?).ok()?
        }
        Err(_) => return None,
    };
    Some(FilePreview::Text { text: text.to_owned(), truncated })
}

/// Open one workspace file in the default text editor. `-t` matters: without
/// it, opening a script or an app bundle from the workspace would run it.
pub(super) fn open_in_text_editor(root: &Path, rel_path: &str) -> Result<(), String> {
    let path = resolve_readable(root, Path::new(rel_path)).ok_or_else(missing_entry)?;
    let output = std::process::Command::new("/usr/bin/open")
        .arg("-t")
        .arg(path)
        .output()
        .map_err(|error| rust_i18n::t!("app.files.launch_failed", error = error.to_string()).to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(rust_i18n::t!("app.files.open_failed").to_string())
    }
}

fn missing_entry() -> String {
    rust_i18n::t!("app.files.missing").to_string()
}

/// The branch checked out in `workspace`, or a short commit hash when HEAD is
/// detached. Reads the git directory directly, so it launches no process.
pub(super) fn git_branch(workspace: &Path) -> Option<String> {
    let current = workspace
        .ancestors()
        .take(MAX_REPOSITORY_DEPTH)
        .find(|dir| dir.join(".git").exists())?;
    let dot_git = current.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        // Worktrees and submodules store a pointer: `gitdir: <path>`.
        let pointer = fs::read_to_string(&dot_git).ok()?;
        current.join(pointer.strip_prefix("gitdir:")?.trim())
    };
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(branch) = head.strip_prefix("ref: refs/heads/") {
        return Some(branch.to_owned());
    }
    (head.len() >= 7 && head.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| head.chars().take(7).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path().join("workspace");
        fs::create_dir(&root).expect("workspace dir");
        (dir, root)
    }

    #[test]
    fn previews_are_bounded_text_and_reject_binary() {
        let (_dir, root) = workspace();
        fs::write(root.join("exact.txt"), "a".repeat(MAX_PREVIEW_BYTES)).unwrap();
        // A two-byte character starts on the last byte inside the bound.
        fs::write(root.join("long.txt"), format!("{}é tail", "a".repeat(MAX_PREVIEW_BYTES - 1))).unwrap();
        fs::write(root.join("data.bin"), b"ab\0cd").unwrap();
        fs::write(root.join("latin.txt"), b"caf\xe9").unwrap();

        let read = |name: &str| match read_preview(&root, name) {
            Some(FilePreview::Text { text, truncated }) => Some((text.len(), truncated)),
            _ => None,
        };
        assert_eq!(read("exact.txt"), Some((MAX_PREVIEW_BYTES, false)));
        assert_eq!(read("long.txt"), Some((MAX_PREVIEW_BYTES - 1, true)));
        assert_eq!(read("data.bin"), None);
        assert_eq!(read("latin.txt"), None);
        assert_eq!(read("missing.txt"), None);
    }

    #[test]
    fn reads_never_leave_the_workspace_or_open_special_files() {
        let (dir, root) = workspace();
        fs::write(dir.path().join("secret.txt"), "secret").unwrap();
        symlink(dir.path().join("secret.txt"), root.join("link.txt")).unwrap();
        fs::create_dir(root.join("folder")).unwrap();
        for path in ["link.txt", "../secret.txt", "folder", "folder/../../secret.txt"] {
            assert!(read_preview(&root, path).is_none(), "{path} must not resolve");
            assert!(open_in_text_editor(&root, path).is_err(), "{path} must not open");
        }
    }

    #[test]
    fn branch_follows_subfolders_worktrees_and_detached_heads() {
        let (_dir, root) = workspace();
        assert_eq!(git_branch(&root), None);
        fs::create_dir_all(root.join(".git/worktrees/side")).unwrap();
        fs::create_dir_all(root.join("crates/app")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/feat/side-pane\n").unwrap();
        assert_eq!(git_branch(&root.join("crates/app")).as_deref(), Some("feat/side-pane"));

        fs::write(root.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert_eq!(git_branch(&root).as_deref(), Some("0123456"));

        let side = root.join("side");
        fs::create_dir(&side).unwrap();
        fs::write(side.join(".git"), "gitdir: ../.git/worktrees/side\n").unwrap();
        fs::write(root.join(".git/worktrees/side/HEAD"), "ref: refs/heads/side\n").unwrap();
        assert_eq!(git_branch(&side).as_deref(), Some("side"));
    }
}
