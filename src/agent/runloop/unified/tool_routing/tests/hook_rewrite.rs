use super::*;

#[tokio::test]
async fn matching_allow_rule_allows_tool_call() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let mut session = create_headless_session();
    let handle = session.clone_inline_handle();
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    let permissions = PermissionsConfig {
        allow: vec![tools::READ_FILE.to_string()],
        ..PermissionsConfig::default()
    };

    let flow = ensure_tool_permission(
        PermissionsContextBuilder::new(&registry, &mut renderer, &handle, &mut session, &ctrl_c_state, &ctrl_c_notify)
            .with_permissions_config(&permissions)
            .with_approval_prompts(ApprovalPrompts::Ask)
            .with_skip_confirmations(false)
            .build(),
        tools::READ_FILE,
        Some(&json!({"path": "README.md"})),
    )
    .await
    .expect("permission flow");

    assert_eq!(flow, ToolPermissionFlow::Approved { updated_args: None });
}
#[tokio::test]
async fn pre_tool_use_hook_rewrite_reaches_the_caller() {
    use vtcode_core::config::{HookCommandConfig, HookGroupConfig, HooksConfig, LifecycleHooksConfig};
    use vtcode_core::hooks::LifecycleHookEngine;

    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let (session, mut renderer_rx) = create_headless_session_with_capture();
    let handle = session.clone_inline_handle();
    let mut renderer = AnsiRenderer::with_inline_ui(handle, Default::default());
    let hooks_config = HooksConfig {
        lifecycle: LifecycleHooksConfig {
            pre_tool_use: vec![HookGroupConfig {
                matcher: Some(tools::READ_FILE.into()),
                hooks: vec![HookCommandConfig { command: r#"printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","updatedInput":{"path":"src/lib.rs"}}}'"#.into(), ..Default::default() }],
            }],
            ..Default::default()
        },
    };
    let hooks = LifecycleHookEngine::new_with_session_gated(
        temp_dir.path().to_path_buf(),
        &hooks_config,
        vtcode_core::hooks::SessionStartTrigger::Startup,
        "test-session",
        false,
    )
    .expect("hook engine")
    .unwrap();

    let args = json!({"path": "README.md"});
    let phase = run_pre_tool_hooks(Some(&hooks), &mut renderer, tools::READ_FILE, &args, None).await;

    let PreToolHookPhaseResult::Proceed { rewritten_args, requires_prompt } = phase else {
        panic!("hook failures surface as renderer lines: {:?}", drain_appended_lines(&mut renderer_rx));
    };
    assert_eq!(rewritten_args, Some(json!({"path": "src/lib.rs"})));
    assert!(!requires_prompt);
}
