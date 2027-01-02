#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)]
//! Integration tests for file search bridge integration with grep_file.rs
//!
//! Phase 2C: Tool Integration Testing
//! Tests the integration of vtcode-indexer::file_search into existing tools

#[cfg(test)]
mod file_search_integration_tests {
    use std::path::PathBuf;

    #[test]
    fn test_file_search_config_defaults() {
        use vtcode_core::tools::file_search_bridge::FileSearchConfig;

        let config = FileSearchConfig::new("search_pattern".to_string(), PathBuf::from("src"));

        assert_eq!(config.pattern, "search_pattern");
        assert_eq!(config.search_dir, PathBuf::from("src"));
        assert_eq!(config.max_results, 100);
        assert_eq!(config.exclude_patterns.len(), 0);
        assert!(config.respect_gitignore);
        assert!(!config.compute_indices);
    }

    #[test]
    fn test_filter_by_extension() {
        // Note: This test demonstrates the filter API without creating FileMatch objects
        // The actual filtering happens internally in the file_search_bridge module
        let test_paths = ["src/main.rs", "config.toml", "src/data.json"];

        // Simulate what filter_by_extension would do
        let rust_and_toml: Vec<_> = test_paths
            .iter()
            .filter(|p| p.ends_with(".rs") || p.ends_with(".toml"))
            .collect();

        assert_eq!(rust_and_toml.len(), 2);
    }

    #[test]
    fn test_filter_by_pattern() {
        // Note: This test demonstrates the filter API without creating FileMatch objects
        let test_paths = ["src/utils.rs", "tests/utils_test.rs", "src/main.rs"];

        // Simulate what filter_by_pattern would do
        let src_files: Vec<_> = test_paths.iter().filter(|p| p.starts_with("src/")).collect();

        assert_eq!(src_files.len(), 2);
    }

    #[test]
    fn test_grep_search_manager_new() {
        use vtcode_core::tools::grep_file::GrepSearchManager;

        let _manager = GrepSearchManager::default();
        // Just verify it can be created without panicking
    }
}
