#![expect(
    unused_results,
    reason = "WalkBuilder configuration uses fluent setters only for their mutation side effects."
)]

//! Shared directory walker helpers built on the `ignore` crate.
//!
//! All file traversal in vtcode should go through these builders so that
//! `.gitignore`, `.ignore`, `.git/exclude`, and the centralized exclusion
//! constants are applied consistently.

use ignore::{DirEntry, WalkBuilder};
use std::path::Path;

use crate::exclusions::{DEFAULT_EXCLUDED_DIRS, VTCODE_IGNORE_FILE};

/// Build a [`WalkBuilder`] with sensible defaults.
///
/// - Respects `.gitignore`, `.ignore`, `.git/exclude`, and parent ignore files
/// - Does not follow symlinks
/// - Walks sequentially via [`WalkBuilder::build`]; call
///   [`WalkBuilder::build_parallel`] for the threaded walk (see
///   [`default_parallel_threads`])
///
/// Callers that need to prune additional directories should use
/// [`filter_entry`](WalkBuilder::filter_entry) with [`is_excluded_dir`].
pub fn build_default_walker(root: &Path) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    apply_defaults(&mut builder);
    builder
}

/// Build a [`WalkBuilder`] with the same defaults as [`build_default_walker`]
/// plus `threads(1)`.
///
/// `threads(1)` only constrains `build_parallel()`: the sequential `build()`
/// never spawns the `ignore` thread pool (verified against the `ignore 0.4.34`
/// source, where only `build_parallel` reads the setting), so this helper is
/// equivalent to [`build_default_walker`] for `.build()` callers. Prefer it
/// only when the walker may go parallel.
pub fn build_walker_single_threaded(root: &Path) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder.threads(1);
    apply_defaults(&mut builder);
    builder
}

/// Thread count for parallel walks and parallel scans over walked trees.
///
/// Capped below the `ignore` crate's own default (12) because searches nest:
/// parallel tool batches can run several searches at once, and each one
/// spawning a full core-count pool oversubscribes the machine.
#[must_use]
pub fn default_parallel_threads() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .min(8)
}

/// Apply standard walker defaults to an existing [`WalkBuilder`].
///
/// Sets gitignore support, hidden file visibility, and symlink policy.
/// Callers that need additional customization (e.g., parallel walkers,
/// symlink following) can call this then override specific settings.
pub fn apply_defaults(builder: &mut WalkBuilder) {
    // Respect all standard ignore-file mechanisms.
    builder.git_ignore(true);
    builder.git_global(true);
    builder.git_exclude(true);
    builder.ignore(true);
    builder.parents(true);

    // `.vtcodegitignore` mirrors `.gitignore` but is scoped to VT Code's own
    // file operations. It has higher precedence than the standard ignore files
    // (including its `!` re-include rules), so a user can whitelist a path that
    // `.gitignore` prunes.
    builder.add_custom_ignore_filename(VTCODE_IGNORE_FILE);

    // Do not follow symlinks by default.
    builder.follow_links(false);

    // Do not skip hidden files by default.  The `ignore` crate skips them
    // by default, but the previous traversal code did not.  Callers that
    // want to hide dotfiles should filter them explicitly.
    builder.hidden(false);
}

/// Whether a `read_dir` entry is a directory, without paying for a `stat`.
///
/// `readdir` already reports each entry's own type, so `Path::is_dir` re-asks
/// the kernel for a fact in hand (measured ~2 µs/entry vs ~14 ns). A symlink's
/// own type says nothing about its target, and callers have always judged the
/// target, so symlinks fall back to the resolving call.
pub fn entry_is_dir(entry: &std::fs::DirEntry) -> bool {
    match entry.file_type() {
        Ok(file_type) if !file_type.is_symlink() => file_type.is_dir(),
        _ => entry.path().is_dir(),
    }
}

/// Whether a `read_dir` entry is a regular file, without paying for a `stat`.
///
/// Same reasoning and symlink rule as [`entry_is_dir`].
pub fn entry_is_file(entry: &std::fs::DirEntry) -> bool {
    match entry.file_type() {
        Ok(file_type) if !file_type.is_symlink() => file_type.is_file(),
        _ => entry.path().is_file(),
    }
}

/// Returns `true` if `entry` is a directory whose name appears in
/// [`DEFAULT_EXCLUDED_DIRS`].
///
/// Intended for use inside [`WalkBuilder::filter_entry`] closures:
///
/// ```ignore
/// builder.filter_entry(|entry| !vtcode_commons::walk::is_excluded_dir(entry));
/// ```
pub fn is_excluded_dir(entry: &DirEntry) -> bool {
    if !entry.file_type().is_some_and(|ft| ft.is_dir()) {
        return false;
    }

    entry
        .file_name()
        .to_str()
        .is_some_and(|name| DEFAULT_EXCLUDED_DIRS.contains(&name))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    fn collected_paths(root: &Path) -> Vec<String> {
        let walker = build_default_walker(root).build();
        let mut paths = walker
            .filter_map(Result::ok)
            .filter(|entry| entry.path() != root)
            .map(|entry| {
                entry
                    .path()
                    .strip_prefix(root)
                    .unwrap_or_else(|_| entry.path())
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        paths.sort();
        paths
    }

    #[test]
    fn entry_type_helpers_match_the_resolving_answer() {
        let temp = tempdir().expect("tempdir");
        let root = temp.path();
        fs::create_dir(root.join("dir")).expect("mkdir");
        fs::write(root.join("file.txt"), "x").expect("write file");

        for entry in fs::read_dir(root).expect("read_dir").flatten() {
            let path = entry.path();
            // The cheap dirent-based answer must agree with the stat-based one.
            assert_eq!(entry_is_dir(&entry), path.is_dir(), "dir mismatch for {}", path.display());
            assert_eq!(entry_is_file(&entry), path.is_file(), "file mismatch for {}", path.display());
        }
    }

    #[cfg(unix)]
    #[test]
    fn entry_type_helpers_resolve_symlink_targets() {
        use std::os::unix::fs::symlink;

        let temp = tempdir().expect("tempdir");
        let root = temp.path();
        fs::create_dir(root.join("real-dir")).expect("mkdir");
        fs::write(root.join("real-file.txt"), "x").expect("write file");
        symlink(root.join("real-dir"), root.join("link-dir")).expect("dir symlink");
        symlink(root.join("real-file.txt"), root.join("link-file")).expect("file symlink");

        for entry in fs::read_dir(root).expect("read_dir").flatten() {
            let path = entry.path();
            // A symlink's own type is never a dir/file; the target decides, and
            // these helpers must keep matching the previous behavior.
            assert_eq!(entry_is_dir(&entry), path.is_dir(), "dir mismatch for {}", path.display());
            assert_eq!(entry_is_file(&entry), path.is_file(), "file mismatch for {}", path.display());
        }
    }

    #[test]
    fn default_walker_respects_vtcodegitignore() {
        let temp = tempdir().expect("tempdir");
        let root = temp.path();
        fs::write(root.join(".vtcodegitignore"), "ignored_dir/\nignored_file.txt\n").expect("write ignore file");
        fs::create_dir(root.join("ignored_dir")).expect("mkdir ignored_dir");
        fs::write(root.join("ignored_dir/secret.rs"), "x").expect("write secret");
        fs::write(root.join("ignored_file.txt"), "x").expect("write ignored file");
        fs::write(root.join("kept.rs"), "x").expect("write kept file");

        let paths = collected_paths(root);

        assert!(paths.contains(&"kept.rs".to_owned()), "kept file should remain: {paths:?}");
        assert!(!paths.iter().any(|p| p.contains("ignored_file.txt")), "ignored file leaked: {paths:?}");
        assert!(!paths.iter().any(|p| p.contains("ignored_dir")), "ignored dir leaked: {paths:?}");
    }

    #[test]
    fn default_walker_vtcodegitignore_negation_reincludes() {
        let temp = tempdir().expect("tempdir");
        let root = temp.path();
        // Exclude every log, then re-include one. The custom-ignore file's
        // negation must win over its own earlier pattern (mirrors the repo's
        // `!README.md` style allow-list).
        fs::write(root.join(".vtcodegitignore"), "*.log\n!important.log\n").expect("write ignore file");
        fs::write(root.join("important.log"), "x").expect("write important log");
        fs::write(root.join("noise.log"), "x").expect("write noise log");
        fs::write(root.join("kept.rs"), "x").expect("write kept file");

        let paths = collected_paths(root);

        assert!(paths.contains(&"important.log".to_owned()), "negated file should be re-included: {paths:?}");
        assert!(!paths.iter().any(|p| p.ends_with("noise.log")), "non-negated file leaked: {paths:?}");
        assert!(paths.contains(&"kept.rs".to_owned()), "unrelated file should remain: {paths:?}");
    }
}
