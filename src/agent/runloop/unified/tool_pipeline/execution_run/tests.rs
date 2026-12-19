use super::{
    cache_invalidation_paths, excludes_wait_from_turn_clock, exec_settlement_mode_for_tool_call,
    resolve_harness_item_identity,
};
use serde_json::json;
use vtcode_commons::canonicalize;
use vtcode_core::tools::registry::{ExecSettlementMode, ToolErrorType, ToolExecutionError};
use vtcode_core::{config::constants::tools, tools::ToolInvocationId};

#[test]
fn cache_invalidation_paths_resolve_relative_edits_against_workspace() {
    let workspace = tempfile::TempDir::new().expect("workspace");
    let source = workspace.path().join("src");
    std::fs::create_dir(&source).expect("source directory");
    let changed = source.join("widget.rs");
    std::fs::write(&changed, "struct Widget;\n").expect("fixture source");

    let paths = cache_invalidation_paths(workspace.path(), &["src/widget.rs".to_string()]);

    assert_eq!(paths, vec![canonicalize(changed).expect("canonical source").to_string_lossy()]);
}

#[test]
fn settles_prevalidated_noninteractive_run() {
    assert_eq!(
        exec_settlement_mode_for_tool_call(
            true,
            tools::UNIFIED_EXEC,
            &json!({"action": "run", "command": "cargo check"})
        ),
        ExecSettlementMode::SettleNonInteractive
    );
}

#[test]
fn skips_interactive_or_non_prevalidated_exec_calls() {
    assert_eq!(
        exec_settlement_mode_for_tool_call(
            false,
            tools::UNIFIED_EXEC,
            &json!({"action": "run", "command": "cargo check"})
        ),
        ExecSettlementMode::Manual
    );
    assert_eq!(
        exec_settlement_mode_for_tool_call(
            true,
            tools::UNIFIED_EXEC,
            &json!({"action": "run", "command": "cargo check", "tty": true})
        ),
        ExecSettlementMode::Manual
    );
    assert_eq!(
        exec_settlement_mode_for_tool_call(
            true,
            tools::UNIFIED_EXEC,
            &json!({"action": "continue", "session_id": "run-1", "input": "y"})
        ),
        ExecSettlementMode::Manual
    );
}

#[test]
fn excludes_user_interview_and_command_wait_from_turn_clock() {
    assert!(excludes_wait_from_turn_clock(tools::REQUEST_USER_INPUT, &json!({})));
    assert!(excludes_wait_from_turn_clock(
        tools::UNIFIED_EXEC,
        &json!({"action": "wait", "session_id": "run-1"})
    ));
    assert!(!excludes_wait_from_turn_clock(
        tools::UNIFIED_EXEC,
        &json!({"action": "run", "command": "cargo check"})
    ));
    // A run that explicitly yields past the quick-command window is the
    // same blocking wait as a follow-up `wait`, entered on the first call:
    // excluded turn time must not depend on which call started the wait.
    assert!(excludes_wait_from_turn_clock(
        tools::UNIFIED_EXEC,
        &json!({"action": "run", "command": "cargo check", "yield_time_ms": 120_000})
    ));
    assert!(excludes_wait_from_turn_clock(
        tools::EXEC_COMMAND,
        &json!({"cmd": "cargo check", "yield_time_ms": 120_000})
    ));
    // At or under the quick-command window the run stays charged, as does
    // a background launch whose initial window is capped short.
    assert!(!excludes_wait_from_turn_clock(
        tools::EXEC_COMMAND,
        &json!({"cmd": "cargo check", "yield_time_ms": 10_000})
    ));
    assert!(!excludes_wait_from_turn_clock(
        tools::EXEC_COMMAND,
        &json!({"cmd": "cargo check", "yield_time_ms": 120_000, "background": true})
    ));
}

#[test]
fn resolve_harness_item_identity_suffixes_non_uuid_ids() {
    let (invocation_id, harness_id) = resolve_harness_item_identity("tool_call_0");

    assert!(harness_id.starts_with("tool_call_0:"));
    assert!(harness_id.ends_with(invocation_id.short().as_str()));
}

#[test]
fn resolve_harness_item_identity_preserves_uuid_ids() {
    let invocation_id = ToolInvocationId::new();
    let raw_id = invocation_id.to_string();

    let (resolved, harness_id) = resolve_harness_item_identity(&raw_id);

    assert_eq!(resolved, invocation_id);
    assert_eq!(harness_id, raw_id);
}

#[test]
fn terminal_tool_errors_keep_call_id_for_harness_diagnostics() {
    let status = super::annotate_tool_status_with_call_id(
        super::ToolExecutionStatus::Failure {
            error: ToolExecutionError::new("web_fetch", ToolErrorType::PolicyViolation, "denied by policy"),
        },
        "toolu_call_1",
    );

    let error = status.error().expect("failure status should carry an error");
    assert_eq!(
        error
            .debug_context
            .as_ref()
            .and_then(|context| context.invocation_id.as_deref()),
        Some("toolu_call_1")
    );
    assert_eq!(error.to_json_value()["error"]["debug_context"]["invocation_id"], "toolu_call_1");
}
