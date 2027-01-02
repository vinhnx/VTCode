use super::*;

/// Ask permission for a web fetch with a simulated safety-gateway flag and a
/// policy that rejects prompts. Approval therefore means a saved domain grant
/// satisfied the gate, while denial means a prompt would have been shown.
async fn check_web_fetch_permission(
    registry: &ToolRegistry,
    url: &str,
    cache: Option<&Arc<RwLock<ToolPermissionCache>>>,
) -> ToolPermissionFlow {
    let mut session = create_headless_session();
    let handle = session.clone_inline_handle();
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    let permissions = PermissionsConfig::default();
    let mut builder =
        PermissionsContextBuilder::new(registry, &mut renderer, &handle, &mut session, &ctrl_c_state, &ctrl_c_notify)
            .with_permissions_config(&permissions)
            .with_approval_prompts(ApprovalPrompts::Refuse)
            .with_safety_approval_justification(Some("Tool: web_fetch\nRisk level: Medium".to_string()));
    if let Some(cache) = cache {
        builder = builder.with_tool_permission_cache(cache);
    }

    ensure_tool_permission(builder.build(), tools::WEB_FETCH, Some(&json!({ "url": url })))
        .await
        .expect("permission flow")
}

#[tokio::test]
async fn persisted_parent_domain_approval_covers_sibling_subdomain_under_safety_flag() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    registry
        .persist_approval_cache_key("web_fetch:example.com")
        .await
        .expect("persist parent-domain approval");

    assert_eq!(
        check_web_fetch_permission(&registry, "https://docs.example.com/page", None).await,
        ToolPermissionFlow::Approved { updated_args: None }
    );
}

#[tokio::test]
async fn persisted_exact_host_approval_covers_that_host_under_safety_flag() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    registry
        .persist_approval_cache_key("web_fetch:docs.example.com")
        .await
        .expect("persist exact-host approval");

    assert_eq!(
        check_web_fetch_permission(&registry, "https://docs.example.com/page", None).await,
        ToolPermissionFlow::Approved { updated_args: None }
    );
    // An exact-host grant must not widen to siblings.
    assert_eq!(
        check_web_fetch_permission(&registry, "https://api.example.com/page", None).await,
        ToolPermissionFlow::Denied
    );
}

#[tokio::test]
async fn unapproved_domain_still_prompts_under_safety_flag() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;

    assert_eq!(
        check_web_fetch_permission(&registry, "https://docs.example.com/page", None).await,
        ToolPermissionFlow::Denied
    );
}

#[tokio::test]
async fn session_cached_parent_domain_approval_covers_sibling_under_safety_flag() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let cache = Arc::new(RwLock::new(ToolPermissionCache::new()));
    cache
        .write()
        .await
        .cache_grant_tool("web_fetch:example.com", PermissionGrant::Session);

    assert_eq!(
        check_web_fetch_permission(&registry, "https://docs.example.com/page", Some(&cache)).await,
        ToolPermissionFlow::Approved { updated_args: None }
    );
}
