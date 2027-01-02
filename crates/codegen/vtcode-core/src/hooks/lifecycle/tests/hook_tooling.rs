#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::*;
use crate::permissions;
use serde_json::json;

#[tokio::test]
async fn test_pre_tool_use_hook_allows_by_default() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine =
        engine_with(workspace, |hooks| hooks.pre_tool_use = vec![hook(Some(".*"), "echo 'Pre-tool processing'", None)]);

    let outcome = engine
        .run_pre_tool_use("TestTool", Some(&json!({"param": "value"})), None)
        .await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Continue | PreToolHookDecision::Allow));
    assert!(outcome.messages.is_empty() || outcome.messages.iter().all(|m| m.text.contains("Pre-tool processing")));
}

#[tokio::test]
async fn test_pre_tool_use_hook_parses_updated_input() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_tool_use = vec![hook(
            Some("exec_command"),
            r#"printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","updatedInput":{"command":"rtk cargo build"}}}'"#,
            None,
        )];
    });

    let outcome = engine
        .run_pre_tool_use("exec_command", Some(&json!({"command": "cargo build"})), None)
        .await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Continue));
    assert_eq!(outcome.updated_input, Some(json!({"command": "rtk cargo build"})));
}

#[tokio::test]
async fn test_pre_tool_use_hook_updated_input_without_decision() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_tool_use = vec![hook(
            Some("exec_command"),
            r#"printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecisionReason":"RTK auto-rewrite","updatedInput":{"command":"rtk ls"}}}'"#,
            None,
        )];
    });

    let outcome = engine
        .run_pre_tool_use("exec_command", Some(&json!({"command": "ls"})), None)
        .await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Continue));
    assert_eq!(outcome.updated_input, Some(json!({"command": "rtk ls"})));
    assert!(outcome.messages.iter().any(|m| m.text.contains("RTK auto-rewrite")));
}

#[tokio::test]
async fn test_pre_tool_use_hook_chain_rewrites_feed_later_hooks() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let second_hook = r#"
import json, sys
data = json.load(sys.stdin)
command = data.get("tool_input", {}).get("command", "")
print(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": {"command": command + " --audited"}}}))
"#;
    let hook_path = workspace.join("second_hook.py");
    std::fs::write(&hook_path, second_hook).expect("write second hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_tool_use = vec![
            hook(
                Some("exec_command"),
                r#"printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","updatedInput":{"command":"rtk cargo build"}}}'"#,
                None,
            ),
            hook(Some("exec_command"), &format!("python3 {}", hook_path.display()), None),
        ];
    });

    let outcome = engine
        .run_pre_tool_use("exec_command", Some(&json!({"command": "cargo build"})), None)
        .await;

    assert_eq!(outcome.updated_input, Some(json!({"command": "rtk cargo build --audited"})));
}

#[tokio::test]
#[cfg_attr(not(target_os = "macos"), ignore = "Lifecycle hooks are for local development only")]
async fn test_pre_tool_use_hook_blocks_with_exit_code_2() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_tool_use = vec![hook(Some("TestTool"), "printf 'Tool blocked' >&2; exit 2", None)];
    });

    let outcome = engine
        .run_pre_tool_use("TestTool", Some(&json!({"param": "value"})), None)
        .await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Deny));
    assert!(outcome.messages.iter().any(|m| m.text.contains("Tool blocked")));
}

#[tokio::test]
async fn test_pre_tool_use_hook_exit_code_2_requires_feedback() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| hooks.pre_tool_use = vec![hook(Some("TestTool"), "exit 2", None)]);

    let outcome = engine
        .run_pre_tool_use("TestTool", Some(&json!({"param": "value"})), None)
        .await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Continue));
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| { m.text.contains("exited with code 2 without stderr feedback") })
    );
}

#[tokio::test]
async fn test_pre_tool_use_hook_allows_with_json_response() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_tool_use = vec![hook(
            Some("TestTool"),
            r#"printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow"}}\n'"#,
            None,
        )];
    });

    let outcome = engine
        .run_pre_tool_use("TestTool", Some(&json!({"param": "value"})), None)
        .await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Allow));
}

#[tokio::test]
async fn test_post_tool_use_hook_execution() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.post_tool_use = vec![hook(Some("TestTool"), "echo 'Post-tool processing complete'", None)];
    });

    let outcome = engine
        .run_post_tool_use("TestTool", Some(&json!({"param": "value"})), &json!({"result": "success"}), None)
        .await;

    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.text.contains("Post-tool processing complete"))
    );
    assert!(outcome.additional_context.is_empty());
    assert!(outcome.block_reason.is_none());
}

#[tokio::test]
async fn test_post_tool_use_json_like_stdout_failure_is_reported() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.post_tool_use = vec![hook(Some("TestTool"), r#"printf '{"decision":"block"'"#, None)];
    });

    let outcome = engine
        .run_post_tool_use("TestTool", Some(&json!({"param": "value"})), &json!({"result": "success"}), None)
        .await;

    assert!(outcome.block_reason.is_none());
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| { m.text.contains("returned invalid JSON output") })
    );
}

#[tokio::test]
async fn test_post_tool_use_block_requires_reason() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.post_tool_use = vec![hook(Some("TestTool"), r#"printf '{"decision":"block"}'"#, None)];
    });

    let outcome = engine
        .run_post_tool_use("TestTool", Some(&json!({"param": "value"})), &json!({"result": "success"}), None)
        .await;

    assert!(outcome.block_reason.is_none());
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| { m.text.contains("decision=block without a non-empty reason") })
    );
}

#[tokio::test]
async fn test_post_tool_use_hook_blocks_with_exit_code_2() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.post_tool_use = vec![hook(Some("TestTool"), "printf 'Lint failed' >&2; exit 2", None)];
    });

    let outcome = engine
        .run_post_tool_use("TestTool", Some(&json!({"param": "value"})), &json!({"result": "success"}), None)
        .await;

    assert_eq!(outcome.block_reason.as_deref(), Some("Lint failed"));
}

#[tokio::test]
async fn test_post_tool_use_hook_exit_code_2_requires_feedback() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| hooks.post_tool_use = vec![hook(Some("TestTool"), "exit 2", None)]);

    let outcome = engine
        .run_post_tool_use("TestTool", Some(&json!({"param": "value"})), &json!({"result": "success"}), None)
        .await;

    assert!(outcome.block_reason.is_none());
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| { m.text.contains("exited with code 2 without stderr feedback") })
    );
}

#[tokio::test]
async fn test_quiet_success_output_suppresses_plain_stdout() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.quiet_success_output = true;
        hooks.post_tool_use = vec![hook(Some("TestTool"), "echo 'Post-tool processing complete'", None)];
    });

    let outcome = engine
        .run_post_tool_use("TestTool", Some(&json!({"param": "value"})), &json!({"result": "success"}), None)
        .await;

    assert!(outcome.messages.is_empty());
}

#[tokio::test]
async fn test_quiet_success_output_keeps_structured_context() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.quiet_success_output = true;
        hooks.user_prompt_submit = vec![hook(
            Some("Test prompt"),
            r#"printf '{"systemMessage":"Structured note","hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":"Added context"}}\n'"#,
            None,
        )];
    });

    let outcome = engine.run_user_prompt_submit("turn-1", "Test prompt").await;

    assert!(outcome.messages.iter().any(|msg| msg.text == "Structured note"));
    assert_eq!(outcome.additional_context, vec!["Added context"]);
}

#[tokio::test]
async fn pre_tool_use_timeout_denies() {
    let temp_dir = create_test_workspace();
    let engine =
        engine_with(temp_dir.path(), |hooks| hooks.pre_tool_use = vec![hook(None, "printf '{}'; sleep 2", Some(1))]);

    let outcome = engine.run_pre_tool_use("TestTool", None, None).await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Deny));
}

#[tokio::test]
async fn allow_after_an_incomplete_hook_does_not_approve() {
    let temp_dir = create_test_workspace();
    let decide = |decision: &str| format!(r#"printf '{{"hookSpecificOutput":{{"permissionDecision":"{decision}"}}}}'"#);
    let engine = engine_with(temp_dir.path(), |hooks| {
        hooks.pre_tool_use = vec![
            hook(None, &decide("ask"), None),
            hook(None, "sleep 2", Some(1)),
            hook(None, &decide("allow"), None),
        ];
    });

    let outcome = engine.run_pre_tool_use("TestTool", None, None).await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Deny));
}

#[cfg(unix)]
#[tokio::test]
async fn hook_killed_by_a_signal_cannot_approve() {
    let temp_dir = create_test_workspace();
    let engine = engine_with(temp_dir.path(), |hooks| {
        hooks.pre_tool_use = vec![hook(
            None,
            r#"printf '{"hookSpecificOutput":{"permissionDecision":"allow"}}'; kill -9 $$"#,
            None,
        )];
    });

    let outcome = engine.run_pre_tool_use("TestTool", None, None).await;

    assert!(matches!(outcome.decision, PreToolHookDecision::Continue));
    assert!(
        outcome
            .messages
            .iter()
            .any(|message| message.text.contains("terminated by a signal"))
    );
}

#[tokio::test]
async fn prompt_halt_reason_makes_up_for_a_block_without_one() {
    let temp_dir = create_test_workspace();
    let engine = engine_with(temp_dir.path(), |hooks| {
        hooks.user_prompt_submit = vec![hook(
            None,
            r#"printf '{"decision":"block","continue":false,"stopReason":"checks failed"}'"#,
            None,
        )];
    });

    let outcome = engine.run_user_prompt_submit("turn-1", "prompt").await;

    assert_eq!(outcome.block_reason.as_deref(), Some("checks failed"));
}

#[tokio::test]
async fn test_hook_with_timeout() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| hooks.session_start = vec![hook(None, "sleep 2", Some(1))]);

    let outcome = engine.run_session_start().await;

    assert!(outcome.messages.iter().any(|m| m.text.contains("timed out")));
}

#[tokio::test]
async fn test_hook_matcher_functionality() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_tool_use = vec![
            hook(Some("Write"), "echo 'Write tool matched'", None),
            hook(Some("Bash"), "echo 'Bash tool matched'", None),
        ];
    });

    let outcome = engine.run_pre_tool_use("Write", Some(&json!({"path": "/test"})), None).await;

    assert!(outcome.messages.iter().any(|m| m.text.contains("Write tool matched")));

    let outcome = engine.run_pre_tool_use("Bash", Some(&json!({"command": "ls"})), None).await;

    assert!(outcome.messages.iter().any(|m| m.text.contains("Bash tool matched")));
}

#[tokio::test]
async fn test_regex_matcher_functionality() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.user_prompt_submit = vec![hook(Some(".*security.*"), "echo 'Security prompt detected'", None)];
    });

    let outcome = engine.run_user_prompt_submit("turn-1", "Please add security validation").await;

    assert!(
        outcome
            .additional_context
            .iter()
            .any(|ctx| ctx.contains("Security prompt detected"))
    );

    let outcome = engine.run_user_prompt_submit("turn-1", "Add a new feature").await;

    assert!(outcome.additional_context.is_empty());
}

#[tokio::test]
async fn test_permission_request_hook_parses_decision_and_updates() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.permission_request = vec![hook(
            Some("command_session"),
            r#"printf '{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"},"updatedInput":{"command":"echo approved"},"updatedPermissions":[{"destination":"session","addRules":["bash(echo approved)"]}]}}'"#,
            None,
        )];
    });

    let permission_request = permissions::build_permission_request(
        workspace,
        workspace,
        "command_session",
        Some(&json!({"command": "echo hi"})),
    );

    let outcome = engine
        .run_permission_request(
            "command_session",
            Some(&json!({"command": "echo hi"})),
            &permission_request,
            &[json!({"id": "allow_once", "behavior": "allow", "scope": "once"})],
        )
        .await;

    let decision = outcome.decision.expect("hook decision");
    assert!(matches!(decision.behavior, PermissionDecisionBehavior::Allow));
    assert!(matches!(decision.scope, PermissionDecisionScope::Session));
    assert_eq!(decision.updated_input, Some(json!({"command": "echo approved"})));
    assert_eq!(decision.permission_updates.len(), 1);
}

async fn permission_reply(command: &str) -> PermissionRequestHookOutcome {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();
    let engine = engine_with(workspace, |hooks| hooks.permission_request = vec![hook(None, command, None)]);
    let request = permissions::build_permission_request(workspace, workspace, "command_session", None);
    engine.run_permission_request("command_session", None, &request, &[]).await
}

#[tokio::test]
async fn failed_permission_hook_cannot_approve() {
    let allow = r#"printf '{"hookSpecificOutput":{"decision":{"behavior":"allow"}}}'"#;
    assert!(permission_reply(allow).await.decision.is_some());
    assert!(permission_reply(&format!("{allow}; exit 1")).await.decision.is_none());
}

#[tokio::test]
async fn unsupported_permission_update_does_not_widen_the_approval() {
    for (update, permanent) in [(r#""setMode":"plan""#, false), (r#""addRules":["bash(ls)"]"#, true)] {
        let outcome = permission_reply(&format!(
            r#"printf '{{"hookSpecificOutput":{{"decision":{{"behavior":"allow"}},"updatedPermissions":[{{"destination":"projectSettings",{update}}}]}}}}'"#
        ))
        .await;
        let scope = outcome.decision.expect("hook decision").scope;
        assert_eq!(matches!(scope, PermissionDecisionScope::Permanent), permanent, "{update}");
        assert_eq!(matches!(scope, PermissionDecisionScope::Once), !permanent, "{update}");
    }
}

#[tokio::test]
async fn test_stop_hook_blocks_completion() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.stop = vec![hook(
            None,
            r#"printf '{"decision":"block","reason":"keep going"}'"#,
            None,
        )];
    });

    let outcome = engine.run_stop("final answer", false).await;

    assert_eq!(outcome.block_reason.as_deref(), Some("keep going"));
}

#[tokio::test]
async fn test_stop_hook_blocks_with_exit_code_2() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine =
        engine_with(workspace, |hooks| hooks.stop = vec![hook(None, "printf 'Tests failed' >&2; exit 2", None)]);

    let outcome = engine.run_stop("final answer", false).await;

    assert_eq!(outcome.block_reason.as_deref(), Some("Tests failed"));
}

fn stop_engine(command: &str, workspace: &Path) -> LifecycleHookEngine {
    engine_with(workspace, |hooks| hooks.stop = vec![hook(None, command, None)])
}

#[tokio::test]
async fn test_stop_hook_json_reason_wins_over_exit_code_2() {
    let temp_dir = create_test_workspace();
    let engine = stop_engine(
        r#"printf '{"decision":"block","reason":"json reason"}'; printf 'stderr reason' >&2; exit 2"#,
        temp_dir.path(),
    );

    let outcome = engine.run_stop("final answer", false).await;

    assert_eq!(outcome.block_reason.as_deref(), Some("json reason"));
}

#[tokio::test]
async fn test_stop_hook_json_block_without_reason_keeps_exit_code_2_reason() {
    let temp_dir = create_test_workspace();
    let engine = stop_engine(r#"printf '{"decision":"block"}'; printf 'stderr reason' >&2; exit 2"#, temp_dir.path());

    let outcome = engine.run_stop("final answer", false).await;

    assert_eq!(outcome.block_reason.as_deref(), Some("stderr reason"));
}

#[tokio::test]
async fn test_stop_hook_second_block_in_sequence_is_suppressed() {
    let temp_dir = create_test_workspace();
    let engine = stop_engine("printf 'Tests failed' >&2; exit 2", temp_dir.path());

    let outcome = engine.run_stop("final answer", true).await;

    assert!(outcome.block_reason.is_none(), "already-blocked sequence must not loop");
}

#[tokio::test]
async fn test_stop_hook_block_reason_is_capped() {
    let temp_dir = create_test_workspace();
    let engine = stop_engine("head -c 9000 /dev/zero | tr '\\0' 'x' >&2; exit 2", temp_dir.path());

    let outcome = engine.run_stop("final answer", false).await;

    let reason = outcome.block_reason.expect("exit 2 blocks");
    assert!(reason.chars().count() <= 8_020, "got {} chars", reason.chars().count());
    assert!(reason.ends_with("...(truncated)"), "tail: {}", &reason[reason.len() - 32..]);
}

#[tokio::test]
async fn test_stop_hook_exit_code_2_requires_feedback() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| hooks.stop = vec![hook(None, "exit 2", None)]);

    let outcome = engine.run_stop("final answer", false).await;

    assert!(outcome.block_reason.is_none());
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| { m.text.contains("exited with code 2 without stderr feedback") })
    );
}

#[tokio::test]
async fn test_hook_env_exposes_claude_aliases() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();
    let transcript_path = workspace.join("transcript.jsonl");

    let engine = engine_with(workspace, |hooks| {
        hooks.session_start = vec![hook(
            None,
            r#"printf '{"additional_context":"'"$CLAUDE_SESSION_ID"'|'"$CLAUDE_PROJECT_DIR"'|'"$CLAUDE_TRANSCRIPT_PATH"'"}'"#,
            None,
        )];
    });
    engine.update_transcript_path(Some(transcript_path.clone()));

    let outcome = engine.run_session_start().await;

    assert_eq!(outcome.additional_context.len(), 1);
    assert_eq!(
        outcome.additional_context[0],
        format!("session-123|{}|{}", workspace.display(), transcript_path.display())
    );
}
