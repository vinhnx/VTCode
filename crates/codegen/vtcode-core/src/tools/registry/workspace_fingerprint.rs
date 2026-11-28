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
//! excluded directories as the rest of VT Code's traversal), hashing relative
//! path, size, and modification time. Ignored build output (`target/`) and VCS
//! metadata (`.git/`) are deliberately outside it: they are not source code.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Above this many entries the walk costs more than the verification it would
/// save; callers fall back to conservative static accounting.
const MAX_FINGERPRINT_ENTRIES: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WorkspaceFingerprint {
    digest: u64,
    entries: usize,
}

impl WorkspaceFingerprint {
    /// Capture off the async runtime. `None` means "no evidence" (walk error,
    /// oversized tree, join failure) and must keep conservative debt.
    pub(super) async fn capture(root: PathBuf) -> Option<Self> {
        tokio::task::spawn_blocking(move || Self::capture_blocking(&root))
            .await
            .ok()
            .flatten()
    }

    pub(super) fn capture_blocking(root: &Path) -> Option<Self> {
        let mut builder = vtcode_commons::walk::build_default_walker(root);
        builder.sort_by_file_name(std::ffi::OsStr::cmp);
        builder.filter_entry(|entry| !vtcode_commons::walk::is_excluded_dir(entry));
        let mut hasher = DefaultHasher::new();
        let mut entries = 0usize;
        for entry in builder.build() {
            let entry = entry.ok()?;
            let Some(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                continue;
            }
            entries += 1;
            if entries > MAX_FINGERPRINT_ENTRIES {
                return None;
            }
            let relative = entry.path().strip_prefix(root).unwrap_or(entry.path());
            relative.hash(&mut hasher);
            file_type.is_symlink().hash(&mut hasher);
            // Symlinks are fingerprinted by their own metadata, never followed.
            let metadata = std::fs::symlink_metadata(entry.path()).ok()?;
            metadata.len().hash(&mut hasher);
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos());
            modified.hash(&mut hasher);
        }
        entries.hash(&mut hasher);
        Some(Self { digest: hasher.finish(), entries })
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
