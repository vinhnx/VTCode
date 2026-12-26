//! Cheap workspace-state fingerprint used as mutation evidence for shell
//! commands whose syntax cannot be statically proven non-mutating.
//!
//! Static classification must stay conservative for permission and admission,
//! but using it alone for verification debt made `git commit`, `osascript`,
//! `screencapture /tmp/x.png`, or `gh gist create` force a harness `cargo
//! check`. Comparing the visible workspace before and after a terminal command
//! turns that guess into evidence: unchanged files mean no code debt.
//!
//! The fingerprint covers every non-ignored file (same ignore rules and
//! excluded directories as the rest of VT Code's traversal), recording relative
//! path, size, and modification time. Ignored build output (`target/`), Python tool
//! caches (`__pycache__/`), and VCS metadata (`.git/`) are deliberately outside it: they are not source code.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::constants::tools;
use crate::tools::tool_intent;

/// Above this many entries the walk costs more than the verification it would
/// save; callers fall back to conservative static accounting.
const MAX_FINGERPRINT_ENTRIES: usize = 50_000;

/// Caches that Python tools write beside the source. Many repositories do not
/// ignore them, and running or cleaning up after a check must not look like an
/// edit made after that check.
const TOOL_CACHE_DIRS: &[&str] = &["__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache"];

fn is_tool_cache_dir(entry: &ignore::DirEntry) -> bool {
    entry.file_type().is_some_and(|kind| kind.is_dir())
        && entry.file_name().to_str().is_some_and(|name| TOOL_CACHE_DIRS.contains(&name))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileState {
    is_symlink: bool,
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WorkspaceFingerprint {
    files: BTreeMap<PathBuf, FileState>,
}

/// Same rule as the file tools, which exempt document writes by path.
fn is_document(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|path| tool_intent::is_docs_only_write(tools::WRITE_FILE, &serde_json::json!({"path": path})))
}

/// Whether a link inside `root` leads only to documents of the same workspace.
/// A linked folder is walked without ignore rules, so code that the fingerprint
/// skips still counts, and an empty folder proves nothing.
fn links_only_documents(root: &Path, link: &Path) -> bool {
    let (Ok(root), Ok(target)) = (vtcode_commons::canonicalize(root), vtcode_commons::canonicalize(root.join(link)))
    else {
        return false;
    };
    if target == root || !target.starts_with(&root) {
        return false;
    }
    let mut documents = 0usize;
    for entry in ignore::WalkBuilder::new(&target).standard_filters(false).build() {
        let Ok(entry) = entry else {
            return false;
        };
        match entry.file_type() {
            Some(kind) if kind.is_dir() => {}
            Some(kind) if kind.is_file() && is_document(entry.path()) && documents < MAX_FINGERPRINT_ENTRIES => {
                documents += 1;
            }
            _ => return false,
        }
    }
    documents > 0
}

impl WorkspaceFingerprint {
    /// Capture the state before a command, off the async runtime. `None` means
    /// "no evidence" (walk error, oversized tree, join failure) and must keep
    /// conservative debt.
    pub(super) async fn capture(root: PathBuf) -> Option<Self> {
        tokio::task::spawn_blocking(move || {
            let baseline = Self::capture_blocking(&root)?;
            // A same-size write in the tick of an earlier one would be invisible.
            if let Some(newest) = baseline.files.values().filter_map(|state| state.modified).max() {
                vtcode_commons::fs::wait_out_mtime_tick(newest);
            }
            Some(baseline)
        })
        .await
        .ok()
        .flatten()
    }

    /// Whether nothing but documents changed since this fingerprint, so the
    /// command in between left no code to check. Missing evidence is `false`.
    pub(super) async fn only_documents_changed_since(self, root: PathBuf) -> bool {
        tokio::task::spawn_blocking(move || {
            Self::capture_blocking(&root).is_some_and(|after| self.only_documents_differ(&after, &root))
        })
        .await
        .unwrap_or(false)
    }

    fn only_documents_differ(&self, after: &Self, root: &Path) -> bool {
        let regular_document = |path: &Path, state: &FileState| !state.is_symlink && is_document(path);
        let old_states_are_documents = self
            .files
            .iter()
            .filter(|(path, state)| after.files.get(*path) != Some(*state))
            .all(|(path, state)| regular_document(path, state));
        old_states_are_documents
            && after
                .files
                .iter()
                .filter(|(path, state)| self.files.get(*path) != Some(*state))
                .all(|(path, state)| {
                    regular_document(path, state) || (state.is_symlink && links_only_documents(root, path))
                })
    }

    pub(super) fn capture_blocking(root: &Path) -> Option<Self> {
        let mut builder = vtcode_commons::walk::build_default_walker(root);
        builder.filter_entry(|entry| !vtcode_commons::walk::is_excluded_dir(entry) && !is_tool_cache_dir(entry));
        let mut files = BTreeMap::new();
        for entry in builder.build() {
            let entry = entry.ok()?;
            let Some(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                continue;
            }
            if files.len() >= MAX_FINGERPRINT_ENTRIES {
                return None;
            }
            let relative = entry.path().strip_prefix(root).unwrap_or(entry.path());
            // Symlinks are fingerprinted by their own metadata, never followed.
            let metadata = std::fs::symlink_metadata(entry.path()).ok()?;
            files.insert(
                relative.to_path_buf(),
                FileState {
                    is_symlink: file_type.is_symlink(),
                    len: metadata.len(),
                    modified: metadata.modified().ok(),
                },
            );
        }
        Some(Self { files })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(root: &Path) -> WorkspaceFingerprint {
        WorkspaceFingerprint::capture_blocking(root).expect("fingerprint")
    }

    #[test]
    fn unchanged_tree_is_stable_and_source_edits_change_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "fn a() {}\n").unwrap();
        let before = capture(dir.path());
        assert_eq!(before, capture(dir.path()));

        std::fs::write(dir.path().join("src/lib.rs"), "fn a() { 1; }\n").unwrap();
        assert_ne!(before, capture(dir.path()), "content/size change must be visible");

        let edited = capture(dir.path());
        std::fs::write(dir.path().join("src/new.rs"), "").unwrap();
        assert_ne!(edited, capture(dir.path()), "new file must be visible");

        let added = capture(dir.path());
        std::fs::remove_file(dir.path().join("src/new.rs")).unwrap();
        assert_ne!(added, capture(dir.path()), "deletion must be visible");
    }

    #[tokio::test]
    async fn baseline_reveals_a_same_size_edit_right_after_another() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("lib.rs");
        for _ in 0..20 {
            std::fs::write(&source, "fn a() {}\n").unwrap();
            let before = WorkspaceFingerprint::capture(dir.path().to_path_buf()).await.unwrap();
            std::fs::write(&source, "fn b() {}\n").unwrap();
            assert_ne!(before, capture(dir.path()));
        }
    }

    #[test]
    fn vcs_metadata_build_output_and_outside_writes_are_not_source_changes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("README.md"), "hi\n").unwrap();
        std::fs::write(dir.path().join(".gitignore"), "build-out/\n").unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        let before = capture(dir.path());

        // `git commit` writes only under .git; `cargo build` only under target/.
        std::fs::write(dir.path().join(".git/COMMIT_EDITMSG"), "msg\n").unwrap();
        std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
        std::fs::write(dir.path().join("target/debug/app"), "bin").unwrap();
        std::fs::create_dir_all(dir.path().join("build-out")).unwrap();
        std::fs::write(dir.path().join("build-out/x"), "ignored").unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("shot.png"), "png").unwrap();

        assert_eq!(before, capture(dir.path()));
    }
}
