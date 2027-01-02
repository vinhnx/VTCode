#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use assert_fs::TempDir;
use serde_json::json;
use std::sync::Arc;
use vtcode_core::tools::file_ops::FileOpsTool;
use vtcode_core::tools::grep_file::GrepSearchManager;
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_core::tools::traits::Tool;

#[tokio::test]
async fn write_file_never_creates_a_file_outside_the_workspace() {
    let parent = TempDir::new().expect("temp parent");
    let workspace = parent.path().join("workspace");
    std::fs::create_dir(&workspace).expect("workspace");
    let registry = ToolRegistry::new(workspace).await;
    registry.allow_all_tools().await.expect("allow tools");

    let outcome = registry
        .write_file(json!({"path": "../outside.txt", "content": "blocked"}))
        .await;

    assert!(!parent.path().join("outside.txt").exists(), "escaped path was written: {outcome:?}");
}

#[tokio::test]
async fn list_files_all_modes_reject_workspace_escape_paths() {
    let workspace = TempDir::new().expect("temp workspace");
    let grep_manager = Arc::new(GrepSearchManager::default());
    let file_tool = FileOpsTool::new(workspace.path().to_path_buf(), grep_manager);
    let outside = workspace.path().parent().expect("temp dir parent").join("vtcode-list-outside");

    for path in [
        "../vtcode-list-outside",
        outside.to_str().expect("absolute outside path"),
    ] {
        for (mode, extra) in [
            ("list", json!({})),
            ("recursive", json!({})),
            ("find_name", json!({"name_pattern": "Cargo.toml"})),
            ("find_content", json!({"content_pattern": "secret"})),
            ("largest", json!({})),
            ("tree", json!({})),
        ] {
            let mut args = json!({"path": path, "mode": mode});
            args.as_object_mut()
                .expect("list arguments object")
                .extend(extra.as_object().expect("mode arguments object").clone());
            let error = file_tool
                .execute(args)
                .await
                .expect_err("list_files should reject paths outside the workspace")
                .to_string();
            assert!(error.contains("outside the workspace"), "mode={mode}, error={error}");
        }
    }
}
