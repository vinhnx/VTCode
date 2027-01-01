//! Workspace listings: one gitignore-aware walk feeding the file tree and the
//! composer's file mentions.
//!
//! The walk uses the shared exclusion list, so the desktop agrees with the CLI
//! about which files a workspace contains.

use std::fs::FileType;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vtcode_commons::path_search::rank_paths;

use super::FileEntry;

/// Hard ceiling on snapshot rows. The walk collects the whole pruned tree,
/// sorts it, then keeps this prefix, so the surviving set is deterministic
/// for listings under the hard stop. Hitting the ceiling sets
/// [`WorkspaceSnapshot::truncated`] instead of silently dropping rows.
pub(crate) const SNAPSHOT_MAX_ENTRIES: usize = 5_000;
/// Nesting bound: entries with `depth < SNAPSHOT_MAX_DEPTH` are kept, so a
/// 12-component path is the deepest visible row.
pub(crate) const SNAPSHOT_MAX_DEPTH: usize = 12;
/// Backstop against pathological trees. Collection stops here even before
/// sorting; realistic workspaces never approach it.
const SNAPSHOT_HARD_STOP: usize = 100_000;
/// Files offered to `@` mentions. Larger than the tree's row ceiling because
/// nothing tells the reader that a mention list was cut, yet small enough to
/// rank on every keystroke.
const MENTION_MAX_FILES: usize = 20_000;

/// One workspace listing: sorted entries plus whether the walk hit a bound.
///
/// Contract: `entries` is sorted by (parent, directories-first, name); every
/// entry satisfies `depth < SNAPSHOT_MAX_DEPTH`; `truncated` is set exactly
/// when rows were dropped to a bound.
#[derive(Debug)]
pub(crate) struct WorkspaceSnapshot {
    pub(crate) entries: Vec<FileEntry>,
    pub(crate) truncated: bool,
}

/// Parent directory of a snapshot path (`None` for workspace roots), the
/// primary sort key so each tree level stays grouped and ordered.
fn parent_key(rel_path: &str) -> Option<&str> {
    rel_path.rsplit_once('/').map(|(dir, _)| dir)
}

/// List workspace entries in one gitignore-aware walk.
///
/// Respects `.gitignore`/`.ignore`/`.git/exclude` even outside git checkouts,
/// plus the shared exclusion
/// list, skips hidden entries unless `show_hidden`, prunes past [`SNAPSHOT_MAX_DEPTH`], and caps
/// the sorted listing at [`SNAPSHOT_MAX_ENTRIES`]. Walk errors (unreadable
/// directories, non-UTF-8 names) skip their entry; a missing root scans as
/// empty. Returns `None` only when `is_cancelled` trips, in which case no
/// partial listing is published.
///
/// Call from a background task: the walk touches the filesystem.
pub(crate) fn scan_snapshot(
    root: &Path,
    show_hidden: bool,
    is_cancelled: impl Fn() -> bool,
) -> Option<WorkspaceSnapshot> {
    let WorkspaceSnapshot { mut entries, mut truncated } =
        walk_workspace(root, SNAPSHOT_MAX_DEPTH, show_hidden, is_cancelled, |_| true)?;
    entries.sort_by(|a, b| {
        parent_key(&a.rel_path)
            .cmp(&parent_key(&b.rel_path))
            .then(b.is_dir.cmp(&a.is_dir))
            .then(a.rel_path.cmp(&b.rel_path))
    });
    if entries.len() > SNAPSHOT_MAX_ENTRIES {
        entries.truncate(SNAPSHOT_MAX_ENTRIES);
        truncated = true;
    }
    debug_assert!(entries.len() <= SNAPSHOT_MAX_ENTRIES);
    Some(WorkspaceSnapshot { entries, truncated })
}

/// Files for `@` mentions, from the same walk as the tree. The ones nearest
/// the root come first, so they lead an unfiltered list and survive the bound.
///
/// Call from a background task: the walk touches the filesystem.
pub(crate) fn scan_mention_files(root: &Path) -> Vec<String> {
    let Some(WorkspaceSnapshot { mut entries, .. }) =
        walk_workspace(root, usize::MAX, false, || false, |kind| kind.is_file())
    else {
        return Vec::new();
    };
    entries.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.rel_path.cmp(&b.rel_path)));
    entries.truncate(MENTION_MAX_FILES);
    entries.into_iter().map(|entry| entry.rel_path).collect()
}

/// The walk behind every listing, in no particular order. `keep` picks the
/// entries to collect; folders are entered either way, down to `max_depth`.
fn walk_workspace(
    root: &Path,
    max_depth: usize,
    show_hidden: bool,
    is_cancelled: impl Fn() -> bool,
    keep: impl Fn(FileType) -> bool,
) -> Option<WorkspaceSnapshot> {
    let mut walker = vtcode_commons::walk::build_walker_single_threaded(root);
    // Search works outside git repos: `.gitignore` and global rules apply to
    // plain folders too, matching CLI file search.
    let _git = walker.require_git(false);
    let too_deep = Arc::new(AtomicBool::new(false));
    let pruned = Arc::clone(&too_deep);
    let _prune = walker.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        if vtcode_commons::walk::is_excluded_dir(entry) {
            return false;
        }
        let Some(name) = entry.file_name().to_str() else {
            return false;
        };
        let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
        // Files that usually hold secrets stay out either way.
        if (!show_hidden && name.starts_with('.')) || (!is_dir && vtcode_commons::exclusions::is_sensitive_file(name)) {
            return false;
        }
        // Last, so that only a row the listing would have shown counts.
        if entry.depth() > max_depth {
            pruned.store(true, Ordering::Relaxed);
            return false;
        }
        true
    });

    let mut entries = Vec::new();
    let mut truncated = false;
    for result in walker.build() {
        if is_cancelled() {
            return None;
        }
        if entries.len() >= SNAPSHOT_HARD_STOP {
            truncated = true;
            break;
        }
        let Ok(entry) = result else {
            continue;
        };
        if entry.depth() == 0 {
            continue;
        }
        if entry.file_name().to_str().is_none() || !entry.file_type().is_some_and(&keep) {
            continue;
        }
        let Some(rel) = entry.path().strip_prefix(root).ok().map(|path| path.display().to_string()) else {
            continue;
        };
        entries.push(FileEntry {
            rel_path: rel,
            // The walker counts the root as depth 0; snapshot rows count the
            // root's children as depth 0.
            depth: entry.depth().saturating_sub(1),
            is_dir: entry.file_type().is_some_and(|kind| kind.is_dir()),
        });
    }
    truncated |= too_deep.load(Ordering::Relaxed);
    Some(WorkspaceSnapshot { entries, truncated })
}

/// Cap on ranked hits handed to the tree. Hits are best-first, so typing
/// more narrows instead of paging.
pub(crate) const SEARCH_MAX_HITS: usize = 200;

/// Best `limit` snapshot rows for `query`, ranked like the CLI file palette. A
/// blank query yields none: browse mode owns it.
pub(crate) fn fuzzy_search<'a>(entries: &'a [FileEntry], query: &str, limit: usize) -> Vec<&'a FileEntry> {
    let mut hits = rank_paths(entries, query, |entry| (entry.rel_path.as_str(), entry.is_dir));
    hits.truncate(limit);
    hits
}

/// Files matching `query`, ranked like the CLI file palette. A blank query
/// keeps every path in its given order.
pub(crate) fn rank_files<'a>(paths: &'a [String], query: &str) -> Vec<&'a str> {
    let paths = paths.iter().map(String::as_str);
    if query.trim().is_empty() {
        return paths.collect();
    }
    rank_paths(paths, query, |path| (*path, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_workspace() -> tempfile::TempDir {
        tempfile::TempDir::new().expect("temp dir")
    }

    fn snapshot_paths(snapshot: &WorkspaceSnapshot) -> Vec<&str> {
        snapshot.entries.iter().map(|entry| entry.rel_path.as_str()).collect()
    }

    #[test]
    fn hidden_entries_are_opt_in_and_secrets_stay_out() {
        let workspace = temp_workspace();
        let root = workspace.path();
        fs::create_dir_all(root.join(".github")).unwrap();
        for name in [".github/ci.yml", ".editorconfig", ".env", "a.rs"] {
            fs::write(root.join(name), "").unwrap();
        }
        let listed = |hidden| {
            let snapshot = scan_snapshot(root, hidden, || false).expect("scan succeeds");
            snapshot.entries.into_iter().map(|entry| entry.rel_path).collect::<Vec<_>>()
        };
        assert_eq!(listed(false), ["a.rs"]);
        assert_eq!(listed(true), [".github", ".editorconfig", "a.rs", ".github/ci.yml"]);
        assert_eq!(scan_mention_files(root), ["a.rs"], "mentions never change");
    }

    #[test]
    fn snapshot_respects_gitignore_and_skips_hidden_and_excluded_dirs() {
        let workspace = temp_workspace();
        let root = workspace.path();
        fs::write(root.join(".gitignore"), "ignored/\n*.log\n").expect("write gitignore");
        for dir in [
            "src",
            "ignored",
            "ignored-keep",
            ".hidden-dir",
            "target/debug",
            "build/output",
            ".venv/lib",
            "node_modules/pkg",
            ".git/objects",
        ] {
            fs::create_dir_all(root.join(dir)).expect("create dir");
        }
        fs::write(root.join("src/main.rs"), b"fn main() {}").expect("write");
        fs::write(root.join("ignored/nested.rs"), b"").expect("write");
        fs::write(root.join("ignored-keep/other.rs"), b"").expect("write");
        fs::write(root.join("debug.log"), b"").expect("write");
        fs::write(root.join(".hidden-file"), b"").expect("write");

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        let paths = snapshot_paths(&snapshot);
        assert!(paths.contains(&"src"));
        assert!(paths.contains(&"src/main.rs"));
        assert!(
            paths.contains(&"ignored-keep/other.rs"),
            "gitignore matches the exact directory, not its name prefix"
        );
        assert!(!paths.iter().any(|path| path.starts_with("ignored/")), "ignored/ is pruned");
        assert!(!paths.contains(&"debug.log"), "ignored patterns prune files too");
        assert!(!paths.iter().any(|path| path.starts_with("target")));
        assert!(
            !paths
                .iter()
                .any(|path| path.starts_with("node_modules") || path.starts_with(".git"))
        );
        assert!(paths.contains(&"build/output"), "only the shared exclusion list applies, as in the CLI");
        assert!(!paths.contains(&".hidden-file"), "hidden files are skipped");
        assert!(
            !paths.iter().any(|path| path.starts_with(".hidden-dir")),
            "hidden directories are pruned, not just unlisted"
        );
        assert!(!paths.contains(&".gitignore"), "the dot rule covers .gitignore itself");
        assert!(!snapshot.truncated);
        let src = snapshot
            .entries
            .iter()
            .find(|entry| entry.rel_path == "src")
            .expect("src entry");
        assert!(src.is_dir);
        assert_eq!(src.depth, 0);
    }

    #[test]
    fn snapshot_respects_gitignore_without_a_git_checkout() {
        let workspace = temp_workspace();
        let root = workspace.path();
        // No `.git` directory on purpose: ignore rules must apply to plain
        // folders too, matching CLI search semantics.
        fs::write(root.join(".gitignore"), "ignored/\n").expect("write gitignore");
        fs::create_dir_all(root.join("ignored")).expect("create dir");
        fs::create_dir_all(root.join("src")).expect("create dir");
        fs::write(root.join("ignored/nested.rs"), b"").expect("write");
        fs::write(root.join("src/main.rs"), b"").expect("write");

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        let paths = snapshot_paths(&snapshot);
        assert!(paths.contains(&"src/main.rs"));
        assert!(!paths.iter().any(|path| path.starts_with("ignored/")), "gitignore applies outside git checkouts");
    }

    #[test]
    fn snapshot_numbers_depth_from_the_workspace_root() {
        let workspace = temp_workspace();
        let root = workspace.path();
        fs::create_dir_all(root.join("src/nested")).expect("create dirs");
        fs::write(root.join("src/nested/mod.rs"), b"").expect("write");

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        let depth_of = |path: &str| {
            snapshot
                .entries
                .iter()
                .find(|entry| entry.rel_path == path)
                .map(|entry| entry.depth)
        };
        assert_eq!(depth_of("src"), Some(0));
        assert_eq!(depth_of("src/nested"), Some(1));
        assert_eq!(depth_of("src/nested/mod.rs"), Some(2));
    }

    #[test]
    fn snapshot_keeps_directories_before_files_and_sorts_names() {
        let workspace = temp_workspace();
        let root = workspace.path();
        for name in ["z-dir", "a-dir"] {
            fs::create_dir(root.join(name)).expect("create directory");
        }
        for name in ["z.txt", "a.txt"] {
            fs::write(root.join(name), b"x").expect("write file");
        }

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        assert_eq!(snapshot_paths(&snapshot), ["a-dir", "z-dir", "a.txt", "z.txt"]);
    }

    #[test]
    fn snapshot_sorts_each_nesting_level() {
        let workspace = temp_workspace();
        let root = workspace.path();
        fs::create_dir_all(root.join("b-dir/c-sub")).expect("create dirs");
        fs::write(root.join("b-dir/z-child.txt"), b"x").expect("write");
        fs::write(root.join("b-dir/a-child.txt"), b"x").expect("write");
        fs::write(root.join("a-file.txt"), b"x").expect("write");

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        assert_eq!(
            snapshot_paths(&snapshot),
            [
                "b-dir",
                "a-file.txt",
                "b-dir/c-sub",
                "b-dir/a-child.txt",
                "b-dir/z-child.txt"
            ],
        );
    }

    #[test]
    fn snapshot_caps_entries_and_reports_truncation() {
        let workspace = temp_workspace();
        let root = workspace.path();
        for index in 0..(SNAPSHOT_MAX_ENTRIES + 50) {
            fs::write(root.join(format!("file-{index:05}.txt")), b"x").expect("write");
        }

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        assert_eq!(snapshot.entries.len(), SNAPSHOT_MAX_ENTRIES, "entry count is capped");
        assert!(snapshot.truncated, "dropping rows sets the truncation flag");
        assert_eq!(snapshot.entries.first().map(|entry| entry.rel_path.as_str()), Some("file-00000.txt"));
        assert_eq!(
            snapshot.entries.last().map(|entry| entry.rel_path.as_str()),
            Some("file-04999.txt"),
            "the sorted prefix remains stable when the directory is wider than the row limit"
        );
    }

    #[test]
    fn mention_files_are_regular_files_nearest_the_root_first() {
        let workspace = temp_workspace();
        let root = workspace.path();
        for dir in ["a/b", "z", "credentials", ".hidden"] {
            fs::create_dir_all(root.join(dir)).expect("create dir");
        }
        for file in [
            "a/b/deep.rs",
            "a/near.rs",
            "z/near.rs",
            "top.rs",
            "credentials/notes.md",
            "credentials.json",
            "a/ID_RSA",
            ".hidden/x",
        ] {
            fs::write(root.join(file), b"").expect("write");
        }
        std::os::unix::fs::symlink(root.join("a"), root.join("link")).expect("symlink");
        assert_eq!(
            scan_mention_files(root),
            [
                "top.rs",
                "a/near.rs",
                "credentials/notes.md",
                "z/near.rs",
                "a/b/deep.rs"
            ],
            "secret files stay out, as in the CLI picker; a folder may share their name"
        );
    }

    #[test]
    fn mention_files_reach_past_the_tree_bounds() {
        let workspace = temp_workspace();
        let root = workspace.path();
        fs::create_dir_all(root.join("crates")).expect("create dir");
        fs::create_dir_all(root.join("src")).expect("create dir");
        for index in 0..=SNAPSHOT_MAX_ENTRIES {
            fs::write(root.join(format!("crates/{index:05}.rs")), b"").expect("write");
        }
        fs::write(root.join("src/main.rs"), b"").expect("write");
        let deep = "a/b/c/d/e/f/g/h/i/j/k/l/m/Deep.java";
        fs::create_dir_all(root.join(deep).parent().expect("parent")).expect("create deep dirs");
        fs::write(root.join(deep), b"").expect("write");
        let files = scan_mention_files(root);
        for path in ["src/main.rs", deep] {
            assert!(files.iter().any(|file| file == path), "{path}");
        }
    }

    #[test]
    fn ranked_files_keep_their_order_for_a_blank_query_and_drop_misses() {
        let paths = ["z.rs", "src/main_test.rs", "src/main.rs"].map(String::from);
        assert_eq!(rank_files(&paths, " "), ["z.rs", "src/main_test.rs", "src/main.rs"]);
        assert_eq!(rank_files(&paths, "MAIN.rs"), ["src/main.rs", "src/main_test.rs"]);
        assert!(rank_files(&paths, "no-such-file").is_empty());
    }

    #[test]
    fn small_snapshot_reports_no_truncation() {
        let workspace = temp_workspace();
        let root = workspace.path();
        fs::write(root.join("only.txt"), b"x").expect("write");

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        assert_eq!(snapshot.entries.len(), 1);
        assert!(!snapshot.truncated);
    }

    #[test]
    fn snapshot_enforces_depth_bound_on_both_sides() {
        let workspace = temp_workspace();
        let root = workspace.path();
        // 12 components: depth 11, the deepest visible row.
        let visible_directory = "a/b/c/d/e/f/g/h/i/j/k/l";
        let beyond_bound = "a/b/c/d/e/f/g/h/i/j/k/l/m";
        fs::create_dir_all(root.join(beyond_bound)).expect("create deep dirs");
        fs::write(root.join(beyond_bound).join("buried.txt"), b"x").expect("write");

        let snapshot = scan_snapshot(root, false, || false).expect("scan succeeds");
        let paths = snapshot_paths(&snapshot);
        assert!(paths.contains(&visible_directory), "directory at the depth boundary is visible");
        assert!(!paths.contains(&beyond_bound), "directories beyond the depth bound are omitted");
        assert!(!paths.contains(&"a/b/c/d/e/f/g/h/i/j/k/l/m/buried.txt"), "files beyond the depth bound are omitted");
        assert!(snapshot.truncated, "the omission is reported");

        fs::remove_dir_all(root.join(beyond_bound)).expect("remove deep dir");
        fs::create_dir(root.join("a/b/c/d/e/f/g/h/i/j/k/l/.hidden")).expect("create hidden dir");
        assert!(
            !scan_snapshot(root, false, || false).expect("scan succeeds").truncated,
            "hidden rows were never listed"
        );
    }

    #[test]
    fn missing_root_scans_as_empty_not_cancelled() {
        let workspace = temp_workspace();
        let snapshot = scan_snapshot(&workspace.path().join("no-such-dir"), false, || false).expect("scan succeeds");
        assert!(snapshot.entries.is_empty());
        assert!(!snapshot.truncated, "None is reserved for cancellation");
    }

    #[test]
    fn cancelled_snapshot_discards_partial_results() {
        let workspace = temp_workspace();
        for index in 0..100 {
            fs::write(workspace.path().join(format!("file-{index:03}.txt")), b"x").expect("write file");
        }

        let checks = std::cell::Cell::new(0);
        let snapshot = scan_snapshot(workspace.path(), false, || {
            let checked = checks.get();
            checks.set(checked + 1);
            checked >= 5
        });

        assert!(snapshot.is_none(), "cancelled scans must not publish a partial file tree");
        assert!(checks.get() < 10, "the scanner should stop checking entries promptly");
    }

    #[test]
    fn precancelled_snapshot_returns_none() {
        let workspace = temp_workspace();
        fs::write(workspace.path().join("file.txt"), b"x").expect("write file");
        assert!(scan_snapshot(workspace.path(), false, || true).is_none());
    }

    fn search_entry(rel_path: &str, is_dir: bool) -> FileEntry {
        FileEntry {
            rel_path: rel_path.to_string(),
            depth: rel_path.matches('/').count(),
            is_dir,
        }
    }

    fn hit_paths<'a>(hits: &[&'a FileEntry]) -> Vec<&'a str> {
        hits.iter().map(|hit| hit.rel_path.as_str()).collect()
    }

    fn ranking_corpus() -> Vec<FileEntry> {
        [
            "src/domain/main_handler.rs",
            "src/utils/helpers.rs",
            "tests/main_test.rs",
            "main.rs",
            "src/main.rs",
        ]
        .into_iter()
        .map(|path| search_entry(path, false))
        .collect()
    }

    #[test]
    fn search_ranks_exact_filename_first() {
        let entries = ranking_corpus();
        let hits = fuzzy_search(&entries, "main.rs", SEARCH_MAX_HITS);
        assert_eq!(hit_paths(&hits)[..2], ["main.rs", "src/main.rs"]);
        assert!(!hit_paths(&hits).contains(&"src/utils/helpers.rs"), "paths missing the query are excluded");
    }

    #[test]
    fn search_ranks_filename_prefix_above_substring_matches() {
        let entries = ranking_corpus();
        let hits = fuzzy_search(&entries, "main", SEARCH_MAX_HITS);
        assert_eq!(hit_paths(&hits).first(), Some(&"main.rs"));
        assert!(hits.len() >= 4, "every path containing the query is found");
    }

    #[test]
    fn search_lists_directories_before_higher_scoring_files() {
        let entries = vec![search_entry("docs.md", false), search_entry("a/b/docs", true)];
        let hits = fuzzy_search(&entries, "docs", SEARCH_MAX_HITS);
        assert_eq!(hit_paths(&hits), ["a/b/docs", "docs.md"]);
    }

    #[test]
    fn search_treats_blank_query_and_zero_limit_as_browse() {
        let entries = ranking_corpus();
        assert!(fuzzy_search(&entries, "", SEARCH_MAX_HITS).is_empty());
        assert!(fuzzy_search(&entries, "   ", SEARCH_MAX_HITS).is_empty());
        assert!(fuzzy_search(&entries, "main", 0).is_empty());
    }

    #[test]
    fn search_is_case_insensitive_and_reports_no_match() {
        let entries = ranking_corpus();
        let hits = fuzzy_search(&entries, "MAIN", SEARCH_MAX_HITS);
        assert_eq!(hit_paths(&hits).first(), Some(&"main.rs"));
        assert!(fuzzy_search(&entries, "zzz-no-such-file", SEARCH_MAX_HITS).is_empty());
    }

    #[test]
    fn search_respects_limit_best_first() {
        let entries = ranking_corpus();
        let hits = fuzzy_search(&entries, "main.rs", 1);
        assert_eq!(hit_paths(&hits), ["main.rs"]);
    }
}
