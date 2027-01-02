//! Bridge module integrating vtcode-indexer::file_search with grep_file.rs
//!
//! This module provides a clean interface to use the file-search module
//! for file discovery operations, replacing direct search subprocesses
//! calls for file enumeration.
//!
//! It handles:
//! - Converting between vtcode-core and vtcode-indexer::file_search APIs
//! - Integrating file search results with existing grep workflows

use anyhow::Result;
use std::num::NonZero;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use vtcode_indexer::file_search::{MatchType, run_bounded_no_follow};

pub use vtcode_indexer::file_search::MatchType as FileMatchType;

/// Configuration for file search operations
#[derive(Debug, Clone)]
pub struct FileSearchConfig {
    /// Search pattern (fuzzy)
    pub pattern: String,
    /// Root directory to search
    pub search_dir: PathBuf,
    /// Patterns to exclude (glob-style)
    pub exclude_patterns: Vec<String>,
    /// Maximum number of results
    pub max_results: usize,

    /// Whether to respect .gitignore files
    pub respect_gitignore: bool,
    /// Whether to compute character indices for highlighting
    pub compute_indices: bool,
}

impl FileSearchConfig {
    /// Create a new file search configuration
    pub fn new(pattern: String, search_dir: PathBuf) -> Self {
        Self {
            pattern,
            search_dir,
            exclude_patterns: vec![],
            max_results: 100,
            respect_gitignore: true,
            compute_indices: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoundedPathSearch {
    pub paths: Vec<PathBuf>,
    pub truncated: bool,
}

/// Retrieve bounded fuzzy path candidates without exposing scores or following
/// symbolic links.
pub(crate) fn search_paths_bounded_no_follow(
    pattern: &str,
    search_dir: PathBuf,
    candidate_cap: usize,
) -> Result<BoundedPathSearch> {
    let limit = NonZero::new(candidate_cap).unwrap_or(NonZero::<usize>::MIN);
    let results = run_bounded_no_follow(vtcode_indexer::file_search::FileSearchConfig {
        pattern_text: pattern.to_string(),
        limit,
        search_directory: search_dir,
        exclude: Vec::new(),
        threads: NonZero::<usize>::MIN,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        compute_indices: false,
        respect_gitignore: true,
    })?;
    let truncated = results.total_match_count > candidate_cap;
    let paths = results
        .matches
        .into_iter()
        .filter(|candidate| candidate.match_type == MatchType::File)
        .map(|candidate| PathBuf::from(candidate.path))
        .collect();

    Ok(BoundedPathSearch { paths, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn bounded_path_search_does_not_follow_directory_symlinks() {
        use std::fs;
        use std::os::unix::fs::symlink;
        use tempfile::TempDir;

        let workspace = TempDir::new().expect("workspace");
        let outside = TempDir::new().expect("outside directory");
        fs::write(workspace.path().join("WidgetLocal.rs"), "").expect("local file");
        fs::write(outside.path().join("WidgetOutside.rs"), "").expect("outside file");
        symlink(outside.path(), workspace.path().join("linked")).expect("directory symlink fixture");

        let outcome =
            search_paths_bounded_no_follow("Widget", workspace.path().to_path_buf(), 20).expect("bounded path search");

        assert!(outcome.paths.contains(&PathBuf::from("WidgetLocal.rs")));
        assert!(outcome.paths.iter().all(|path| !path.ends_with("WidgetOutside.rs")));
    }

    #[test]
    fn bounded_path_search_stops_at_candidate_cap() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        for index in 0..5 {
            std::fs::write(workspace.path().join(format!("Widget{index}.rs")), "").expect("fixture file");
        }

        let outcome =
            search_paths_bounded_no_follow("Widget", workspace.path().to_path_buf(), 2).expect("bounded path search");

        assert_eq!(outcome.paths.len(), 2);
        assert!(outcome.truncated);
    }

    #[test]
    fn bounded_path_search_does_not_spend_file_capacity_on_directories() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let nested = workspace.path().join("WidgetParent").join("WidgetChild");
        std::fs::create_dir_all(&nested).expect("matching directories");
        std::fs::write(nested.join("TargetWidget.rs"), "").expect("matching file");

        let outcome =
            search_paths_bounded_no_follow("Widget", workspace.path().to_path_buf(), 1).expect("bounded path search");

        assert_eq!(outcome.paths.len(), 1);
        assert!(outcome.paths[0].ends_with("TargetWidget.rs"));
    }
}
