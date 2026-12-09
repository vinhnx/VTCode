#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use vtcode_core::tools::registry::ToolRegistry;

#[tokio::test]
async fn test_get_errors_tool_registered_for_back_compat() {
    // A registry persists its tool policy under its workspace, so the test
    // owns a scratch workspace instead of writing into the source tree.
    let workspace = tempfile::tempdir().expect("scratch workspace");
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let has = registry.has_tool("get_errors").await;
    assert!(has, "get_errors tool should remain registered for compatibility");
}
