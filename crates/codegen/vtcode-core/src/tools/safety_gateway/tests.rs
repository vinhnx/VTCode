use std::path::PathBuf;

use super::file_targets::patch_file_access_targets;
use super::*;
use crate::config::constants::tools;
use crate::dotfile_protection::AccessType;
use vtcode_config::core::DotfileProtectionConfig;

async fn check(gateway: &SafetyGateway, tool_name: &str, args: Value) -> SafetyDecision {
    gateway
        .check_and_record("test-session", tool_name, &args, ToolInvocationId::new())
        .await
}

fn limited_window(decision: &SafetyDecision) -> Option<RateWindow> {
    match decision {
        SafetyDecision::Deny(SafetyDenial::RateLimited(exceeded)) => Some(exceeded.window),
        _ => None,
    }
}

#[test]
fn test_patch_file_access_targets_preserve_patch_order() {
    let targets = patch_file_access_targets(&serde_json::json!({
        "input": "*** Begin Patch\n*** Update File: src/main.rs\n@@\n-old\n+new\n*** Update File: .gitignore\n@@\n-old\n+new\n*** End Patch\n"
    }));

    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].path, PathBuf::from("src/main.rs"));
    assert_eq!(targets[0].access_type, AccessType::Modify);
    assert_eq!(targets[1].path, PathBuf::from(".gitignore"));
    assert_eq!(targets[1].access_type, AccessType::Modify);
}

#[test]
fn unified_file_targets_mirror_legacy_file_helpers() {
    let write = file_access_targets(tools::UNIFIED_FILE, &serde_json::json!({"action": "write", "path": "a.txt"}));
    assert_eq!(write.len(), 1);
    assert_eq!(write[0].path, PathBuf::from("a.txt"));
    assert_eq!(write[0].access_type, AccessType::Write);

    let moved = file_access_targets(
        tools::UNIFIED_FILE,
        &serde_json::json!({"action": "move", "path": "a.txt", "destination": "b.txt"}),
    );
    assert_eq!(moved.len(), 2);
    assert_eq!(moved[0].access_type, AccessType::Modify);
    assert_eq!(moved[1].access_type, AccessType::Write);

    let unknown = file_access_targets(tools::UNIFIED_FILE, &serde_json::json!({"action": "read", "path": "a.txt"}));
    assert!(unknown.is_empty());
}

#[test]
fn proposed_changes_preview_bounds_old_and_new_str() {
    // Short replacements render exactly as before (no truncation
    // marker); long ones stay bounded with a marker; a multi-byte
    // char on the 500-byte boundary must not panic.
    let short = proposed_changes_preview(&serde_json::json!({"old_str": "a", "new_str": "b"}));
    assert_eq!(short, "Replace:\n  'a'\nWith:\n  'b'");

    let long_old = "a".repeat(600);
    let bounded = proposed_changes_preview(&serde_json::json!({"old_str": long_old, "new_str": ""}));
    assert!(bounded.contains("..."));
    assert!(bounded.len() < 600, "preview must stay bounded: {}", bounded.len());

    let boundary_old = format!("{}{}", "a".repeat(499), "日".repeat(10));
    let boundary = proposed_changes_preview(&serde_json::json!({"old_str": boundary_old, "new_str": "b"}));
    assert!(boundary.contains("..."));
    assert!(boundary.ends_with("With:\n  'b'"));
}

#[test]
fn proposed_changes_preview_never_splits_utf8_boundary() {
    // 500-byte cut lands mid-`日` (3 bytes): the old `&text[..500]`
    // panicked; the canonical prefix rounds down to the boundary.
    let content = format!("{}{}", "a".repeat(499), "日".repeat(10));
    let preview = proposed_changes_preview(&serde_json::json!({"content": content}));
    assert!(preview.contains("Content ("));
    assert!(preview.ends_with("..."));
    assert!(preview.len() < content.len() + 64);
}

#[tokio::test]
async fn reads_are_allowed_and_deletes_need_approval() {
    let gateway = SafetyGateway::default();
    let args = serde_json::json!({"path": "/tmp/test"});
    assert_eq!(check(&gateway, tools::READ_FILE, args.clone()).await, SafetyDecision::Allow);
    assert!(matches!(check(&gateway, tools::DELETE_FILE, args).await, SafetyDecision::NeedsApproval(_)));
}

#[tokio::test]
async fn approval_text_carries_the_command() {
    let gateway = SafetyGateway::default();
    let decision = check(&gateway, tools::EXEC_COMMAND, serde_json::json!({"command": "rm -rf build"})).await;
    let SafetyDecision::NeedsApproval(justification) = decision else {
        panic!("approval expected, got {decision:?}");
    };
    assert!(justification.contains("Command: rm -rf build"), "{justification}");
}

#[test]
fn command_text_covers_every_command_shape() {
    let command = |tool, args| command_text_for_tool(tool, &args);
    let indexed = serde_json::json!({"command.0": "rm", "command.1": "-rf", "command.2": "/"});
    assert_eq!(command(tools::UNIFIED_EXEC, indexed).as_deref(), Some("rm -rf /"));
    assert_eq!(command("shell", serde_json::json!({"command": "rm -rf /"})).as_deref(), Some("rm -rf /"));
    let input = serde_json::json!({"action": "continue", "session_id": "run-123", "input": "rm -rf /\n"});
    assert_eq!(command(tools::UNIFIED_EXEC, input.clone()).as_deref(), Some("rm -rf /\n"));
    assert_eq!(command(tools::SEND_PTY_INPUT, input).as_deref(), Some("rm -rf /\n"));
    assert_eq!(command(tools::READ_FILE, serde_json::json!({"command": "rm"})), None);
}

#[tokio::test]
async fn a_full_second_window_denies_with_a_retry_delay() {
    let gateway = SafetyGateway::default();
    gateway.set_rate_limits(2, None);
    for _ in 0..2 {
        assert_eq!(check(&gateway, tools::READ_FILE, Value::Null).await, SafetyDecision::Allow);
    }
    let SafetyDecision::Deny(SafetyDenial::RateLimited(exceeded)) =
        check(&gateway, tools::READ_FILE, Value::Null).await
    else {
        panic!("third call must be rate limited");
    };
    assert_eq!((exceeded.current, exceeded.max, exceeded.window), (2, 2, RateWindow::Second));
    assert!(exceeded.pacing_delay().is_some());
    assert_eq!(exceeded.to_string(), "Rate limit exceeded: 2 calls in 1s (max: 2)");
}

#[tokio::test]
async fn unpaced_local_reads_leave_burst_slots_to_other_calls() {
    let gateway = SafetyGateway::default();
    gateway.set_rate_limits(1, Some(5));
    gateway.set_local_read_pacing(false);
    let window = async |tool| limited_window(&check(&gateway, tool, serde_json::json!({})).await);

    for tool in [tools::READ_FILE, tools::LIST_FILES, tools::CODE_SEARCH] {
        assert_eq!(window(tool).await, None, "{tool}");
    }
    // The reads took no slot, so the first other call still gets the only one.
    assert_eq!(window(tools::WEB_FETCH).await, None);
    for tool in [
        tools::WEB_FETCH,
        tools::EXEC_COMMAND,
        tools::WRITE_FILE,
        "mcp::demo::read_file",
    ] {
        assert_eq!(window(tool).await, Some(RateWindow::Second), "{tool}");
    }
    // Reads keep running past a full burst window but not past the minute quota.
    assert_eq!(window(tools::READ_FILE).await, None);
    assert_eq!(window(tools::READ_FILE).await, Some(RateWindow::Minute));
}

#[tokio::test]
async fn patching_a_dotfile_requires_approval_for_both_patch_fields() {
    let config = DotfileProtectionConfig { audit_logging_enabled: false, ..Default::default() };
    let guardian = DotfileGuardian::new(config).await.expect("guardian");
    for field in ["input", "patch"] {
        let patch = "*** Begin Patch\n*** Update File: .gitignore\n@@\n-old\n+new\n*** End Patch\n";
        let args = serde_json::json!({ field: patch });
        let prompt = dotfile_approval_prompt(&guardian, "test-session", tools::APPLY_PATCH, &args)
            .await
            .expect("decision");
        assert!(prompt.is_some_and(|prompt| prompt.contains(".gitignore")), "{field}");
    }
}

#[tokio::test]
async fn unenforced_limits_admit_any_number_of_calls() {
    let gateway = SafetyGateway::default();
    gateway.set_rate_limits(1, Some(1));
    gateway.set_rate_limit_enforcement(false);
    for _ in 0..200 {
        assert_eq!(check(&gateway, tools::READ_FILE, Value::Null).await, SafetyDecision::Allow);
    }
    gateway.set_rate_limit_enforcement(true);
    assert_eq!(limited_window(&check(&gateway, tools::READ_FILE, Value::Null).await), Some(RateWindow::Second));
    gateway.start_turn();
    assert_eq!(check(&gateway, tools::READ_FILE, Value::Null).await, SafetyDecision::Allow);
}
