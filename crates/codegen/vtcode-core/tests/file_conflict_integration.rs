#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use anyhow::Result;
use serde_json::json;
use tempfile::TempDir;
use vtcode_core::config::constants::tools;
use vtcode_core::tools::edited_file_monitor::FILE_CONFLICT_OVERRIDE_ARG;
use vtcode_core::tools::registry::ToolRegistry;

async fn create_registry(workspace: &TempDir) -> Result<ToolRegistry> {
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    registry.allow_all_tools().await?;
    Ok(registry)
}

#[tokio::test]
async fn write_file_returns_conflict_when_disk_changed_since_read() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = create_registry(&workspace).await?;
    let path = workspace.path().join("sample.txt");
    std::fs::write(&path, "before\n")?;

    let _initial_read = registry.read_file(json!({ "path": "sample.txt" })).await?;
    std::fs::write(&path, "external\n")?;

    let result = registry
        .write_file(json!({
            "path": "sample.txt",
            "content": "agent\n",
            "mode": "overwrite"
        }))
        .await?;

    assert_eq!(result["conflict_detected"], json!(true));
    assert_eq!(result["conflict_path"], json!("sample.txt"));
    assert_eq!(result["disk_content"], json!("external\n"));
    assert_eq!(result["intended_content"], json!("agent\n"));
    assert_eq!(std::fs::read_to_string(&path)?, "external\n");
    Ok(())
}

#[tokio::test]
async fn edit_file_returns_conflict_with_intended_content() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = create_registry(&workspace).await?;
    let path = workspace.path().join("sample.txt");
    std::fs::write(&path, "before\n")?;

    let _initial_read = registry.read_file(json!({ "path": "sample.txt" })).await?;
    std::fs::write(&path, "external\n")?;

    let result = registry
        .edit_file(json!({
            "path": "sample.txt",
            "old_str": "before",
            "new_str": "agent"
        }))
        .await?;

    assert_eq!(result["conflict_detected"], json!(true));
    assert_eq!(result["conflict_path"], json!("sample.txt"));
    assert_eq!(result["disk_content"], json!("external\n"));
    assert_eq!(result["intended_content"], json!("agent\n"));
    assert_eq!(std::fs::read_to_string(&path)?, "external\n");
    Ok(())
}

#[tokio::test]
async fn apply_patch_returns_conflict_without_partial_write() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = create_registry(&workspace).await?;
    let path = workspace.path().join("sample.txt");
    std::fs::write(&path, "before\n")?;

    let _initial_read = registry.read_file(json!({ "path": "sample.txt" })).await?;
    std::fs::write(&path, "external\n")?;

    let patch = "\
*** Begin Patch
*** Update File: sample.txt
@@
-before
+agent
*** End Patch
";

    let result = registry
        .execute_tool(
            tools::APPLY_PATCH,
            json!({
                "patch": patch,
            }),
        )
        .await?;

    assert_eq!(result["conflict_detected"], json!(true));
    assert_eq!(result["conflict_path"], json!("sample.txt"));
    assert_eq!(result["disk_content"], json!("external\n"));
    assert_eq!(result["intended_content"], json!("agent\n"));
    assert_eq!(std::fs::read_to_string(&path)?, "external\n");
    Ok(())
}

#[tokio::test]
async fn apply_patch_applies_against_disk_when_anchors_still_match() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = create_registry(&workspace).await?;
    let path = workspace.path().join("sample.txt");
    std::fs::write(&path, "alpha\nbeta\ngamma\n")?;

    let _initial_read = registry.read_file(json!({ "path": "sample.txt" })).await?;
    // External writer (e.g. a second session) changes a disjoint region
    // below the patch anchors; the patch context still matches disk.
    std::fs::write(&path, "alpha\nbeta\nGAMMA\n")?;

    let patch = "\
*** Begin Patch
*** Update File: sample.txt
@@
 alpha
-beta
+BETA
*** End Patch
";
    let result = registry
        .execute_tool(
            tools::APPLY_PATCH,
            json!({
                "patch": patch,
            }),
        )
        .await?;

    assert_eq!(
        result["conflict_detected"],
        serde_json::Value::Null,
        "disjoint external change must not raise a file conflict: {result}"
    );
    assert_eq!(std::fs::read_to_string(&path)?, "alpha\nBETA\nGAMMA\n");
    Ok(())
}

#[tokio::test]
async fn apply_patch_move_applies_against_disk_when_anchors_still_match() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = create_registry(&workspace).await?;
    let path = workspace.path().join("sample.txt");
    std::fs::write(&path, "alpha\nbeta\ngamma\n")?;

    let _initial_read = registry.read_file(json!({ "path": "sample.txt" })).await?;
    std::fs::write(&path, "alpha\nbeta\nGAMMA\n")?;

    let patch = "\
*** Begin Patch
*** Update File: sample.txt
*** Move to: moved.txt
@@
 alpha
-beta
+BETA
*** End Patch
";
    let result = registry
        .execute_tool(
            tools::APPLY_PATCH,
            json!({
                "patch": patch,
            }),
        )
        .await?;

    assert_eq!(
        result["conflict_detected"],
        serde_json::Value::Null,
        "move with disk-matching anchors must not raise a file conflict: {result}"
    );
    assert!(!path.exists());
    assert_eq!(std::fs::read_to_string(workspace.path().join("moved.txt"))?, "alpha\nBETA\nGAMMA\n");
    Ok(())
}

#[tokio::test]
async fn apply_patch_conflicting_later_operation_writes_nothing_and_retry_applies() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = create_registry(&workspace).await?;
    let a_path = workspace.path().join("a.txt");
    let b_path = workspace.path().join("b.txt");
    std::fs::write(&a_path, "alpha\nbeta\ngamma\n")?;
    std::fs::write(&b_path, "one\ntwo\n")?;

    let _read_a = registry.read_file(json!({ "path": "a.txt" })).await?;
    let _read_b = registry.read_file(json!({ "path": "b.txt" })).await?;
    // A: disjoint external change below the anchors (disk-anchored apply
    // would accept it). B: external change *on* the anchor (true conflict).
    std::fs::write(&a_path, "alpha\nbeta\nGAMMA\n")?;
    std::fs::write(&b_path, "one\nTWO\n")?;

    let combined = "\
*** Begin Patch
*** Update File: a.txt
@@
 alpha
-beta
+BETA
*** Update File: b.txt
@@
 one
-two
+2
*** End Patch
";
    let result = registry
        .execute_tool(
            tools::APPLY_PATCH,
            json!({
                "patch": combined,
            }),
        )
        .await?;
    assert_eq!(result["conflict_detected"], json!(true), "{result}");
    assert_eq!(result["conflict_path"], json!("b.txt"));
    assert_eq!(std::fs::read_to_string(&a_path)?, "alpha\nbeta\nGAMMA\n", "failed patch must not write a.txt");

    // Restore B to its tracked baseline so only A's staleness remains; the
    // A-only retry must then apply against disk (accepting A's external
    // GAMMA change) with both files ending in their expected states.
    std::fs::write(&b_path, "one\ntwo\n")?;
    let a_only = "\
*** Begin Patch
*** Update File: a.txt
@@
 alpha
-beta
+BETA
*** End Patch
";
    let retry = registry
        .execute_tool(
            tools::APPLY_PATCH,
            json!({
                "patch": a_only,
            }),
        )
        .await?;
    assert_eq!(
        retry["conflict_detected"],
        serde_json::Value::Null,
        "a.txt-only retry must apply against disk once b.txt is restored: {retry}"
    );
    assert_eq!(std::fs::read_to_string(&a_path)?, "alpha\nBETA\nGAMMA\n");
    Ok(())
}

#[tokio::test]
async fn override_snapshot_requires_latest_disk_state() -> Result<()> {
    let workspace = TempDir::new()?;
    let registry = create_registry(&workspace).await?;
    let path = workspace.path().join("sample.txt");
    std::fs::write(&path, "before\n")?;

    let _initial_read = registry.read_file(json!({ "path": "sample.txt" })).await?;
    std::fs::write(&path, "external one\n")?;

    let initial_conflict = registry
        .write_file(json!({
            "path": "sample.txt",
            "content": "agent\n",
            "mode": "overwrite"
        }))
        .await?;

    std::fs::write(&path, "external two\n")?;

    let mut override_args = json!({
        "path": "sample.txt",
        "content": "agent\n",
        "mode": "overwrite"
    });
    override_args[FILE_CONFLICT_OVERRIDE_ARG] = initial_conflict["disk_snapshot"].clone();

    let retried = registry.write_file(override_args).await?;

    assert_eq!(retried["conflict_detected"], json!(true));
    assert_eq!(retried["disk_content"], json!("external two\n"));
    assert_eq!(std::fs::read_to_string(&path)?, "external two\n");
    Ok(())
}
