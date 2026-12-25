use super::*;
use crate::tool_policy::{ToolConstraints, ToolPolicyConfig};
use indexmap::IndexMap;
use serde_json::json;

async fn gateway_with_constraints(tool_name: &str, constraints: ToolConstraints) -> ToolPolicyGateway {
    let temp = tempfile::tempdir().expect("temp workspace");
    let config_path = temp.path().join("tool-policy.json");
    let config = ToolPolicyConfig {
        constraints: IndexMap::from([(tool_name.to_string(), constraints)]),
        ..ToolPolicyConfig::default()
    };
    std::fs::write(&config_path, serde_json::to_vec_pretty(&config).expect("policy config json"))
        .expect("policy config file");
    let manager = ToolPolicyManager::new_with_config_path(config_path)
        .await
        .expect("policy manager");
    ToolPolicyGateway::with_policy_manager(manager)
}

#[test]
fn network_tools_are_not_auto_approved_by_risk() {
    // Web fetches must require HITL approval and never be auto-promoted to
    // Allow by the low-risk auto-approval heuristic.
    assert!(!ToolPolicyGateway::should_auto_approve_by_risk(tools::WEB_FETCH));
    // The read-only code search tool stays auto-approved for low friction.
    assert!(ToolPolicyGateway::should_auto_approve_by_risk(tools::CODE_SEARCH));
}

#[test]
fn skill_loading_is_not_auto_approved_by_risk() {
    assert!(!ToolPolicyGateway::should_auto_approve_by_risk(tools::LOAD_SKILL));
}

#[test]
fn mcp_connect_and_disconnect_are_not_auto_approved_by_risk() {
    // `mcp` itself is a low-risk discovery tool (Allow by default), but its
    // connect/disconnect actions open/tear down a network connection and
    // must stay HITL-gated via the action-qualified policy keys, never
    // auto-promoted to Allow by the low-risk auto-approval heuristic.
    assert!(!ToolPolicyGateway::should_auto_approve_by_risk("mcp:connect"));
    assert!(!ToolPolicyGateway::should_auto_approve_by_risk("mcp:disconnect"));
    // The bare mcp tool (discovery actions) stays auto-approved for low
    // friction.
    assert!(ToolPolicyGateway::should_auto_approve_by_risk(tools::MCP));
}

#[tokio::test]
async fn apply_policy_constraints_caps_code_search_results() {
    let gateway = gateway_with_constraints(
        tools::CODE_SEARCH,
        ToolConstraints {
            max_results_per_call: Some(15),
            ..ToolConstraints::default()
        },
    )
    .await;

    let constrained = gateway
        .apply_policy_constraints(
            tools::CODE_SEARCH,
            &json!({
                "query": "ToolRegistry",
                "path": ".",
                "max_results": 50
            }),
        )
        .await
        .expect("constrained args");

    assert_eq!(constrained["max_results"], json!(15));
    assert!(constrained.get("_policy_note").is_none());
}

#[tokio::test]
async fn omitted_code_search_limit_uses_public_default_bounded_by_valid_policy_cap() {
    for (configured_cap, expected_limit) in [(15, 15), (50, 20), (0, 20), (101, 20)] {
        let gateway = gateway_with_constraints(
            tools::CODE_SEARCH,
            ToolConstraints {
                max_results_per_call: Some(configured_cap),
                ..ToolConstraints::default()
            },
        )
        .await;

        let constrained = gateway
            .apply_policy_constraints(tools::CODE_SEARCH, &json!({"query": "ToolRegistry", "path": "."}))
            .await
            .expect("valid omitted max_results must remain valid under policy");

        assert_eq!(constrained["max_results"], json!(expected_limit), "configured cap {configured_cap}");
    }
}

#[tokio::test]
async fn explicit_code_search_limit_retains_valid_cap_clamping() {
    let gateway = gateway_with_constraints(
        tools::CODE_SEARCH,
        ToolConstraints {
            max_results_per_call: Some(50),
            ..ToolConstraints::default()
        },
    )
    .await;
    let constrained = gateway
        .apply_policy_constraints(tools::CODE_SEARCH, &json!({"query": "ToolRegistry", "max_results": 80}))
        .await
        .expect("constrained args");
    assert_eq!(constrained["max_results"], json!(50));
}

fn full_auto_session_config() -> SessionToolsConfig {
    SessionToolsConfig::full_public(
        crate::tools::handlers::SessionSurface::Interactive,
        crate::config::types::CapabilityLevel::CodeSearch,
        crate::config::ToolDocumentationMode::Full,
        crate::tools::handlers::ToolModelCapabilities::default(),
    )
}

async fn gateway_with_full_auto_allowlist(allowed: &[String]) -> ToolPolicyGateway {
    let gateway = ToolPolicyGateway::without_persistence();
    gateway
        .enable_full_auto_permission(allowed, &[], full_auto_session_config())
        .await;
    gateway
}

#[tokio::test]
async fn workflow_coordination_tools_stay_allowed_outside_the_full_auto_allow_list() {
    let gateway = gateway_with_full_auto_allowlist(&[tools::EXEC_COMMAND.to_string()]).await;

    for tool in [
        tools::TASK_TRACKER,
        tools::START_PLANNING,
        tools::REQUEST_USER_INPUT,
        tools::AGENT,
    ] {
        assert!(gateway.is_allowed_in_full_auto(tool).await, "{tool} must bypass the allow-list");
        assert!(!gateway.is_denied_in_full_auto(tool).await, "{tool} must not read as denied");
    }
}

#[tokio::test]
async fn non_workflow_tools_stay_gated_by_the_full_auto_allow_list() {
    let gateway = gateway_with_full_auto_allowlist(&[tools::EXEC_COMMAND.to_string()]).await;

    assert!(gateway.is_allowed_in_full_auto(tools::EXEC_COMMAND).await);
    assert!(!gateway.is_allowed_in_full_auto(tools::CODE_SEARCH).await);
    assert!(gateway.is_denied_in_full_auto(tools::CODE_SEARCH).await);
}

#[tokio::test]
async fn evaluate_tool_policy_does_not_deny_workflow_tools_outside_the_allow_list() {
    let gateway = gateway_with_full_auto_allowlist(&[tools::EXEC_COMMAND.to_string()]).await;

    let decision = gateway
        .evaluate_tool_policy(tools::TASK_TRACKER, false, ToolPolicy::Prompt)
        .await
        .expect("policy evaluation");
    assert!(
        !matches!(decision, ToolPermissionDecision::Deny),
        "task_tracker must survive an allow-list that omits it"
    );

    let decision = gateway
        .evaluate_tool_policy(tools::CODE_SEARCH, false, ToolPolicy::Prompt)
        .await
        .expect("policy evaluation");
    assert!(
        matches!(decision, ToolPermissionDecision::Deny),
        "non-workflow tools must stay denied outside the allow-list"
    );
}

async fn headless_gateway_with_policy_file() -> (tempfile::TempDir, ToolPolicyGateway) {
    let temp = tempfile::tempdir().expect("temp workspace");
    let config_path = temp.path().join("tool-policy.json");
    std::fs::write(&config_path, serde_json::to_vec_pretty(&ToolPolicyConfig::default()).expect("policy config json"))
        .expect("policy config file");
    let manager = ToolPolicyManager::new_with_config_path(config_path)
        .await
        .expect("policy manager");
    (temp, ToolPolicyGateway::with_policy_manager(manager))
}

#[tokio::test]
async fn full_auto_executes_workflow_tools_without_a_permission_handler() {
    // Headless exec has no permission handler, so a Prompt-default tool is
    // denied. `agent` has no persisted policy entry, which made delegation
    // fail in `vtcode exec` even though the allow-list exempts it.
    let (_temp, gateway) = headless_gateway_with_policy_file().await;
    gateway
        .enable_full_auto_permission(&[tools::EXEC_COMMAND.to_string()], &[], full_auto_session_config())
        .await;

    let decision = gateway.should_execute_tool(tools::AGENT).await.expect("agent decision");
    assert!(decision.is_allowed(), "full-auto must run the exempt agent tool");

    let decision = gateway.should_execute_tool(tools::WEB_FETCH).await.expect("web_fetch decision");
    assert!(!decision.is_allowed(), "non-workflow Prompt tools stay denied without a handler");

    gateway
        .set_tool_policy(tools::AGENT, ToolPolicy::Deny)
        .await
        .expect("deny agent");
    let decision = gateway.should_execute_tool(tools::AGENT).await.expect("agent decision");
    assert!(!decision.is_allowed(), "an explicit Deny still wins in full-auto");
}

#[tokio::test]
async fn workflow_tools_keep_their_prompt_outside_full_auto() {
    // Interactive sessions keep the spawn approval: without a full-auto
    // allow-list the Prompt default still routes to the permission handler.
    let (_temp, gateway) = headless_gateway_with_policy_file().await;

    let decision = gateway.should_execute_tool(tools::AGENT).await.expect("agent decision");
    assert!(!decision.is_allowed(), "no handler and no full-auto means no silent spawn");
}

#[tokio::test]
async fn replacing_policy_manager_revokes_first_paint_approvals() {
    let temp = tempfile::tempdir().expect("temp workspace");
    let config_path = temp.path().join("tool-policy.json");
    std::fs::write(&config_path, serde_json::to_vec_pretty(&ToolPolicyConfig::default()).expect("policy config json"))
        .expect("policy config file");
    let manager = ToolPolicyManager::new_with_config_path(config_path)
        .await
        .expect("policy manager");
    let gateway = ToolPolicyGateway::without_persistence();
    gateway.preapprove(tools::WEB_FETCH).await;

    gateway.set_policy_manager(manager).await;

    assert!(!gateway.take_preapproved(tools::WEB_FETCH).await);
}

#[tokio::test]
async fn batch_policy_update_revokes_approvals_for_every_restricted_tool() {
    let (_temp, gateway) = headless_gateway_with_policy_file().await;
    for tool in [tools::WEB_FETCH, tools::EXEC_COMMAND, tools::READ_FILE] {
        gateway.preapprove(tool).await;
    }

    gateway
        .set_tool_policies(&[
            (tools::WEB_FETCH.to_owned(), ToolPolicy::Prompt),
            (tools::READ_FILE.to_owned(), ToolPolicy::Allow),
            (tools::EXEC_COMMAND.to_owned(), ToolPolicy::Deny),
        ])
        .await
        .expect("batch update");

    assert!(!gateway.take_preapproved(tools::WEB_FETCH).await);
    assert!(!gateway.take_preapproved(tools::EXEC_COMMAND).await);
    assert!(gateway.take_preapproved(tools::READ_FILE).await, "Allow must not revoke a pending approval");
}
