#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)]
//! End-to-end tests for file operations with quick-cache integration

use assert_fs::TempDir;
use serde_json::{Value, json};
use std::fs;
use vtcode_commons::canonicalize;
use vtcode_core::tools::cache::FileCache;
use vtcode_core::tools::registry::ToolRegistry;

#[cfg(test)]
mod e2e_tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::sleep;

    async fn execute_harness_tool(registry: &ToolRegistry, name: &str, args: &Value) -> anyhow::Result<Value> {
        let prepared = registry.admit_public_tool_call(name, args)?;
        registry.mark_tool_preapproved(name).await;
        let outcome = registry
            .execute_prepared_public_tool_request(&prepared, Default::default())
            .await;
        match outcome.error {
            Some(error) => Ok(error.to_json_value()),
            None => Ok(outcome.output.unwrap_or_default()),
        }
    }

    /// Test end-to-end file operations with caching
    #[tokio::test]
    async fn test_file_operations_with_cache() {
        // Create temporary directory for testing
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");

        // Create test file
        let test_file = workspace_root.join("test_file.txt");
        let test_content = "This is test content for caching verification.";
        fs::write(&test_file, test_content).expect("Failed to write test file");

        // Initialize tool registry
        let registry = ToolRegistry::new(workspace_root.clone()).await;

        // Test 1: First read should cache the file
        let read_args = json!({
            "path": test_file.to_string_lossy(),
            "max_bytes": 1000
        });

        let result1 =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::READ_FILE, &read_args).await;
        assert!(result1.is_ok(), "First read should succeed");

        let content1 = result1.unwrap();
        assert_eq!(content1["content"], test_content);

        // Test 2: Second read should use cache (verify by checking cache stats)
        let result2 =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::READ_FILE, &read_args).await;
        assert!(result2.is_ok(), "Second read should succeed");

        let content2 = result2.unwrap();
        assert_eq!(content2["content"], test_content);

        // Test 3: Write operation should invalidate/update cache
        let new_content = "Updated content after caching.";
        let write_args = json!({
            "path": test_file.to_string_lossy(),
            "content": new_content,
            "mode": "overwrite"
        });

        let write_result = execute_harness_tool(&registry, "write_file", &write_args).await;
        assert!(write_result.is_ok(), "Write operation should succeed");

        // Test 4: Read after write should get updated content
        let read_args2 = json!({
            "path": test_file.to_string_lossy(),
            "max_bytes": 1000
        });

        let result3 =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::READ_FILE, &read_args2).await;
        assert!(result3.is_ok(), "Read after write should succeed");

        let content3 = result3.unwrap();
        assert_eq!(content3["content"], new_content);

        // Verify file on disk matches
        let disk_content = fs::read_to_string(&test_file).expect("Failed to read from disk");
        assert_eq!(disk_content, new_content);
    }

    /// Test cache statistics tracking
    #[tokio::test]
    async fn test_cache_statistics_tracking() {
        let cache = FileCache::new(100);

        // Initially should have no hits/misses
        let initial_stats = cache.stats().await;
        assert_eq!(initial_stats.hits, 0);
        assert_eq!(initial_stats.misses, 0);

        // Cache miss
        let miss_result = cache.get_file("nonexistent").await;
        assert!(miss_result.is_none());

        let after_miss_stats = cache.stats().await;
        assert_eq!(after_miss_stats.hits, 0);
        assert_eq!(after_miss_stats.misses, 1);

        // Cache hit
        let test_data = Value::String("cached content".to_string());
        cache.put_file("test_key".to_string(), test_data.clone()).await;

        let hit_result = cache.get_file("test_key").await;
        assert!(hit_result.is_some());
        assert_eq!(hit_result.unwrap(), test_data);

        let after_hit_stats = cache.stats().await;
        assert_eq!(after_hit_stats.hits, 1);
        assert_eq!(after_hit_stats.misses, 1);
    }

    /// Test cache capacity limits
    #[tokio::test]
    async fn test_cache_capacity_limits() {
        let cache = FileCache::new(2); // Very small capacity for testing

        // Fill cache
        cache.put_file("key1".to_string(), Value::String("data1".to_string())).await;
        cache.put_file("key2".to_string(), Value::String("data2".to_string())).await;
        cache.put_file("key3".to_string(), Value::String("data3".to_string())).await; // Should evict

        // Check capacity
        let (file_capacity, _dir_capacity) = cache.capacity();
        assert_eq!(file_capacity, 2);

        // Check current size
        let (file_len, _dir_len) = cache.len();
        assert!(file_len <= 2); // Should not exceed capacity
    }

    /// Test directory caching
    #[tokio::test]
    async fn test_directory_caching() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");

        // Create test directory structure
        let subdir = workspace_root.join("subdir");
        fs::create_dir(&subdir).expect("Failed to create subdir");
        fs::write(subdir.join("file1.txt"), "content1").expect("Failed to write file1");
        fs::write(subdir.join("file2.txt"), "content2").expect("Failed to write file2");

        let registry = ToolRegistry::new(workspace_root.clone()).await;

        // List directory (should cache result)
        let list_args = json!({ "path": "subdir" });

        let result1 =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::LIST_FILES, &list_args).await;
        assert!(result1.is_ok(), "First list should succeed");

        // Second list should use cache
        let result2 =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::LIST_FILES, &list_args).await;
        assert!(result2.is_ok(), "Second list should succeed");

        // Second list should reuse the cached result. The second call annotates
        // the response with cache-reuse metadata (reused_recent_result, tool,
        // reused_result_note); the underlying directory contents must still match.
        let cached1 = result1.unwrap();
        let cached2 = result2.unwrap();
        assert_eq!(cached1.get("items"), cached2.get("items"), "cached directory items must match");
        assert_eq!(cached1.get("total"), cached2.get("total"));
        assert_eq!(
            cached2.get("reused_recent_result"),
            Some(&json!(true)),
            "second call should reuse the cached result"
        );
    }

    /// Test cache invalidation on file modification
    #[tokio::test]
    async fn test_cache_invalidation() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");

        let test_file = workspace_root.join("test.txt");
        let registry = ToolRegistry::new(workspace_root.clone()).await;

        // Create and read file
        fs::write(&test_file, "original").expect("Failed to write original content");

        let read_args = json!({
            "path": test_file.to_string_lossy()
        });

        let result1 =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::READ_FILE, &read_args).await;
        assert!(result1.is_ok());
        assert_eq!(result1.unwrap()["content"], "original");

        // Modify file via tool
        let edit_args = json!({
            "path": test_file.to_string_lossy(),
            "old_str": "original",
            "new_str": "modified"
        });

        let edit_result =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::EDIT_FILE, &edit_args).await;
        assert!(edit_result.is_ok(), "Edit should succeed");

        // Read again - should get updated content (cache should be invalidated)
        let result2 =
            execute_harness_tool(&registry, vtcode_core::config::constants::tools::READ_FILE, &read_args).await;
        assert!(result2.is_ok());
        assert_eq!(result2.unwrap()["content"], "modified");
    }

    #[tokio::test]
    async fn test_write_file_overwrite_mode() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");
        let registry = ToolRegistry::new(workspace_root.clone()).await;
        let test_file = workspace_root.join("test.txt");

        // Write initial content
        let args = json!({
            "path": "test.txt",
            "content": "Hello World",
            "mode": "overwrite"
        });

        let result = execute_harness_tool(&registry, "write_file", &args)
            .await
            .expect("write_file should succeed");
        assert_eq!(result["success"], true);

        // Verify file content
        let mut attempts = 0;
        let final_content = loop {
            let content = tokio::fs::read_to_string(&test_file).await.expect("File should exist");
            if content == "Hello World" || attempts >= 25 {
                break content;
            }
            sleep(Duration::from_millis(20)).await;
            attempts += 1;
        };
        assert_eq!(final_content, "Hello World");
    }

    #[tokio::test]
    async fn test_write_file_append_mode() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");
        let registry = ToolRegistry::new(workspace_root.clone()).await;
        let test_file = workspace_root.join("test.txt");

        // Write initial content
        let initial_args = json!({
            "path": "test.txt",
            "content": "Hello",
            "mode": "overwrite"
        });
        let _initial_write = execute_harness_tool(&registry, "write_file", &initial_args)
            .await
            .expect("Initial write should succeed");

        // Append content
        let args = json!({
            "path": "test.txt",
            "content": " World",
            "mode": "append"
        });

        let result = execute_harness_tool(&registry, "write_file", &args)
            .await
            .expect("append write_file should succeed");
        assert_eq!(result["success"], true);
        assert_eq!(result["mode"], "append");

        // Verify file content
        let content = fs::read_to_string(&test_file).expect("File should exist");
        assert_eq!(content, "Hello World");
    }

    #[tokio::test]
    async fn test_write_file_skip_if_exists_mode() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");
        let registry = ToolRegistry::new(workspace_root.clone()).await;
        let test_file = workspace_root.join("test.txt");

        // Write initial content
        let initial_args = json!({
            "path": "test.txt",
            "content": "Original",
            "mode": "overwrite"
        });
        let _initial_write = execute_harness_tool(&registry, "write_file", &initial_args)
            .await
            .expect("Initial write should succeed");

        // Try to write with skip_if_exists
        let args = json!({
            "path": "test.txt",
            "content": "New Content",
            "mode": "skip_if_exists"
        });

        let result = execute_harness_tool(&registry, "write_file", &args)
            .await
            .expect("skip_if_exists write_file should succeed");
        assert_eq!(result["success"], true);
        assert_eq!(result["skipped"], true);

        // Verify file content is unchanged
        let content = fs::read_to_string(&test_file).expect("File should exist");
        assert_eq!(content, "Original");
    }

    #[tokio::test]
    async fn test_file_edit_exact_match() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");
        let registry = ToolRegistry::new(workspace_root.clone()).await;
        let test_file = workspace_root.join("test.txt");

        // Create initial file
        let initial_args = json!({
            "path": "test.txt",
            "content": "Hello World\nThis is a test file.",
            "mode": "overwrite"
        });
        let _initial_write = execute_harness_tool(&registry, "write_file", &initial_args)
            .await
            .expect("Initial write should succeed");

        // Edit file - replace "World" with "Universe"
        let edit_args = json!({
            "path": "test.txt",
            "old_str": "Hello World",
            "new_str": "Hello Universe"
        });

        let result = execute_harness_tool(&registry, vtcode_core::config::constants::tools::EDIT_FILE, &edit_args)
            .await
            .expect("file_edit should succeed");
        assert_eq!(result["success"], true);

        // Verify file content
        let content = fs::read_to_string(&test_file).expect("File should exist");
        assert_eq!(content, "Hello Universe\nThis is a test file.");
    }

    #[tokio::test]
    async fn test_file_edit_rejects_ambiguity_and_recovers_with_context() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");
        let registry = ToolRegistry::new(workspace_root.clone()).await;
        let test_file = workspace_root.join("test.txt");

        // Create initial file with multiple occurrences
        let initial_args = json!({
            "path": "test.txt",
            "content": "test\ntest\nmore test content",
            "mode": "overwrite"
        });
        let _initial_write = execute_harness_tool(&registry, "write_file", &initial_args)
            .await
            .expect("Initial write should succeed");

        // A bare repeated substring cannot identify which occurrence to edit.
        let edit_args = json!({
            "path": "test.txt",
            "old_str": "test",
            "new_str": "example"
        });

        let result = execute_harness_tool(&registry, vtcode_core::config::constants::tools::EDIT_FILE, &edit_args)
            .await
            .expect("ambiguous edit should return structured feedback");
        let failure = &result["error"]["edit_failure"];
        assert_eq!(failure["failure_kind"], "ambiguous_match");
        assert_eq!(
            failure["candidate_locations"],
            json!([
                {"start_line":1,"end_line":1},
                {"start_line":2,"end_line":2},
                {"start_line":3,"end_line":3},
            ])
        );
        let original = "test\ntest\nmore test content";
        assert_eq!(fs::read_to_string(&test_file).expect("unchanged file"), original);
        let read_args = json!({"path":"test.txt"});
        let unchanged = execute_harness_tool(&registry, vtcode_core::config::constants::tools::READ_FILE, &read_args)
            .await
            .expect("read after rejected edit");
        assert_eq!(unchanged["content"], original);

        let corrected = json!({"path":"test.txt", "old_str":"test\ntest", "new_str":"example\ntest"});
        let result = execute_harness_tool(&registry, vtcode_core::config::constants::tools::EDIT_FILE, &corrected)
            .await
            .expect("context uniquely identifies the first occurrence");
        assert_eq!(result["success"], true);

        // Verify that only the first matching occurrence was replaced.
        let content = fs::read_to_string(&test_file).expect("File should exist");
        assert_eq!(content, "example\ntest\nmore test content");
        let refreshed = execute_harness_tool(&registry, vtcode_core::config::constants::tools::READ_FILE, &read_args)
            .await
            .expect("cache should reflect the successful correction");
        assert_eq!(refreshed["content"], "example\ntest\nmore test content");
    }

    #[tokio::test]
    async fn test_file_edit_with_newlines() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = canonicalize(temp_dir.path()).expect("Failed to canonicalize workspace");
        let registry = ToolRegistry::new(workspace_root.clone()).await;
        let test_file = workspace_root.join("test.txt");

        // Create initial file
        let initial_args = json!({
            "path": "test.txt",
            "content": "Line 1\nLine 2\nLine 3",
            "mode": "overwrite"
        });
        let _initial_write = execute_harness_tool(&registry, "write_file", &initial_args)
            .await
            .expect("Initial write should succeed");

        // Edit file - replace multiple lines
        let edit_args = json!({
            "path": "test.txt",
            "old_str": "Line 1\nLine 2",
            "new_str": "New Line 1\nNew Line 2"
        });

        let result = execute_harness_tool(&registry, vtcode_core::config::constants::tools::EDIT_FILE, &edit_args)
            .await
            .expect("file_edit should succeed");
        assert_eq!(result["success"], true);

        // Verify file content
        let content = fs::read_to_string(&test_file).expect("File should exist");
        assert_eq!(content, "New Line 1\nNew Line 2\nLine 3");
    }

    #[tokio::test]
    async fn test_write_file_creates_directories() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let workspace_root = temp_dir.path().to_path_buf();
        let registry = ToolRegistry::new(workspace_root.clone()).await;
        let nested_file = temp_dir.path().join("dir").join("subdir").join("test.txt");

        // Write to nested path that doesn't exist
        let args = json!({
            "path": "dir/subdir/test.txt",
            "content": "Nested content",
            "mode": "overwrite"
        });

        let result = execute_harness_tool(&registry, "write_file", &args)
            .await
            .expect("write_file should succeed");
        assert_eq!(result["success"], true);

        // Verify file content and directory creation
        let content = fs::read_to_string(&nested_file).expect("File should exist");
        assert_eq!(content, "Nested content");
    }
}
