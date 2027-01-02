use super::{FileSearchConfig, run, run_bounded_no_follow, run_bounded_no_follow_with_visit};
use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

fn uncached_search_config(
    workspace: &std::path::Path,
    pattern: &str,
    limit: usize,
    cancel_flag: Arc<AtomicBool>,
) -> FileSearchConfig {
    FileSearchConfig {
        pattern_text: pattern.to_string(),
        limit: NonZero::new(limit).expect("non-zero limit"),
        search_directory: workspace.to_path_buf(),
        exclude: Vec::new(),
        threads: NonZero::new(4).expect("non-zero threads"),
        cancel_flag,
        compute_indices: false,
        respect_gitignore: false,
    }
}

#[test]
fn uncached_parallel_search_aggregates_worker_paths_and_counts() {
    let workspace = TempDir::new().expect("workspace");
    for index in 0..64 {
        std::fs::create_dir(workspace.path().join(format!("widget_dir_{index:03}"))).expect("fixture directory");
        std::fs::write(workspace.path().join(format!("widget_file_{index:03}.rs")), "fn widget() {}\n")
            .expect("fixture source");
    }

    let results = run(uncached_search_config(workspace.path(), "widget", 32, Arc::new(AtomicBool::new(false))))
        .expect("uncached parallel search");

    assert_eq!(results.total_match_count, 128);
    assert_eq!(results.matches.len(), 32);
    let unique_paths = results
        .matches
        .iter()
        .map(|candidate| candidate.path.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(unique_paths.len(), results.matches.len());
    assert!(results.matches.iter().all(|candidate| candidate.path.contains("widget")));
}

#[test]
fn uncached_parallel_search_honors_cancellation() {
    let workspace = TempDir::new().expect("workspace");
    for index in 0..32 {
        std::fs::write(workspace.path().join(format!("widget_{index:03}.rs")), "fn widget() {}\n")
            .expect("fixture source");
    }
    let cancel_flag = Arc::new(AtomicBool::new(true));

    let results =
        run(uncached_search_config(workspace.path(), "widget", 16, cancel_flag)).expect("cancelled uncached search");

    assert!(results.matches.is_empty());
    assert_eq!(results.total_match_count, 0);
}

#[test]
fn uncached_equal_score_results_are_lexically_ordered_and_repeatable() {
    let workspace = TempDir::new().expect("workspace");
    for name in ["a_x.rs", "b_x.rs", "c_x.rs", "d_x.rs", "e_x.rs"] {
        std::fs::write(workspace.path().join(name), "fn x() {}\n").expect("fixture source");
    }

    let search = || {
        run(uncached_search_config(workspace.path(), "x", 3, Arc::new(AtomicBool::new(false))))
            .expect("uncached equal-score search")
            .matches
            .into_iter()
            .map(|candidate| (candidate.score, candidate.path))
            .collect::<Vec<_>>()
    };

    let expected = search();
    for _ in 0..20 {
        assert_eq!(search(), expected);
    }
    assert!(
        expected
            .windows(2)
            .all(|window| { window[0].0 > window[1].0 || (window[0].0 == window[1].0 && window[0].1 <= window[1].1) })
    );
}

fn bounded_paths(workspace: &std::path::Path) -> Vec<String> {
    run_bounded_no_follow(FileSearchConfig {
        pattern_text: "widget".to_string(),
        limit: NonZero::new(2).expect("non-zero limit"),
        search_directory: workspace.to_path_buf(),
        exclude: Vec::new(),
        threads: NonZero::new(4).expect("non-zero threads"),
        cancel_flag: Arc::new(AtomicBool::new(false)),
        compute_indices: false,
        respect_gitignore: true,
    })
    .expect("bounded path search")
    .matches
    .into_iter()
    .map(|candidate| candidate.path)
    .collect()
}

#[test]
fn bounded_path_selection_is_stable_across_repeated_walks() {
    let workspace = TempDir::new().expect("workspace");
    for directory in ["z", "a", "m", "b", "y"] {
        let directory = workspace.path().join(directory);
        std::fs::create_dir(&directory).expect("fixture directory");
        std::fs::write(directory.join("widget.rs"), "fn widget() {}\n").expect("fixture source");
    }

    let expected = bounded_paths(workspace.path());
    assert_eq!(expected.len(), 2);
    for _ in 0..20 {
        assert_eq!(bounded_paths(workspace.path()), expected);
    }
}

#[test]
fn bounded_path_selection_is_the_sorted_prefix_and_stops_early() {
    let workspace = TempDir::new().expect("workspace");
    for directory in ["z", "a", "m", "b", "y"] {
        let directory = workspace.path().join(directory);
        std::fs::create_dir(&directory).expect("fixture directory");
        std::fs::write(directory.join("widget.rs"), "fn widget() {}\n").expect("fixture source");
    }
    let mut visited = Vec::new();

    let results = run_bounded_no_follow_with_visit(
        FileSearchConfig {
            pattern_text: "widget".to_string(),
            limit: NonZero::new(2).expect("non-zero limit"),
            search_directory: workspace.path().to_path_buf(),
            exclude: Vec::new(),
            threads: NonZero::new(4).expect("non-zero threads"),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            compute_indices: false,
            respect_gitignore: true,
        },
        |path| visited.push(path.to_path_buf()),
    )
    .expect("bounded path search");
    let mut paths = results.matches.into_iter().map(|candidate| candidate.path).collect::<Vec<_>>();
    paths.sort();

    assert_eq!(paths, vec!["a/widget.rs", "b/widget.rs"]);
    assert!(visited.len() < 11, "the bounded route must stop before traversing the complete fixture tree");
    assert_eq!(results.total_match_count, 3);
}
