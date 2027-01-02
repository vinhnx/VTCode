use super::*;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio;

use crate::config::{HookCommandConfig, HookGroupConfig, HooksConfig, LifecycleHooksConfig};
use crate::primary_agent::{ActivePrimaryAgent, build_primary_agent_hook_config};

fn create_test_workspace() -> TempDir {
    TempDir::new().expect("Failed to create temp directory")
}

fn hook(matcher: Option<&str>, command: &str, timeout_seconds: Option<u64>) -> HookGroupConfig {
    HookGroupConfig {
        matcher: matcher.map(str::to_owned),
        hooks: vec![HookCommandConfig {
            kind: Default::default(),
            command: command.to_owned(),
            timeout_seconds,
        }],
    }
}

fn engine_for(workspace: &Path, config: &HooksConfig, trigger: SessionStartTrigger) -> Option<LifecycleHookEngine> {
    LifecycleHookEngine::new_with_session_gated(workspace.to_path_buf(), config, trigger, "session-123", false)
        .expect("Failed to create hook engine")
}

fn engine_with(workspace: &Path, configure: impl FnOnce(&mut LifecycleHooksConfig)) -> LifecycleHookEngine {
    let mut config = HooksConfig::default();
    configure(&mut config.lifecycle);
    engine_for(workspace, &config, SessionStartTrigger::Startup).expect("hook engine")
}

fn subagent(transcript_path: Option<PathBuf>) -> SubagentHookContext {
    SubagentHookContext {
        parent_session_id: "parent-session".into(),
        child_thread_id: "child-thread".into(),
        agent_name: "worker".into(),
        display_label: "@worker".into(),
        background: true,
        status: "running",
        transcript_path,
    }
}

#[test]
fn an_empty_hook_config_needs_no_engine() {
    let temp_dir = create_test_workspace();
    assert!(engine_for(temp_dir.path(), &HooksConfig::default(), SessionStartTrigger::Startup).is_none());
}

#[tokio::test]
#[cfg_attr(not(target_os = "macos"), ignore = "Lifecycle hooks are for local development only")]
async fn test_session_start_hook_execution() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    // Create a simple hook that outputs JSON
    let engine = engine_with(workspace, |hooks| {
        hooks.session_start = vec![hook(
            None,
            "printf '{\"additional_context\": \"Session started successfully\"}'",
            None,
        )];
    });

    let outcome = engine.run_session_start().await;

    assert_eq!(outcome.additional_context.len(), 1);
    assert_eq!(outcome.additional_context[0], "Session started successfully");
    assert!(outcome.messages.is_empty());
}

#[tokio::test]
#[cfg_attr(not(target_os = "macos"), ignore = "Lifecycle hooks are for local development only")]
async fn test_session_start_hook_with_plain_text_output() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    // Create a hook that outputs plain text
    let engine =
        engine_with(workspace, |hooks| hooks.session_start = vec![hook(None, "printf 'Plain text context'", None)]);

    let outcome = engine.run_session_start().await;

    assert_eq!(outcome.additional_context.len(), 1);
    assert_eq!(outcome.additional_context[0], "Plain text context");
    assert!(outcome.messages.is_empty());
}

#[tokio::test]
async fn test_session_start_new_session_source_is_distinct_from_startup() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let mut config = HooksConfig::default();
    config.lifecycle.session_start = vec![hook(Some("new_session"), "echo 'Fresh session hook fired'", None)];
    let run = async |trigger| {
        engine_for(workspace, &config, trigger)
            .expect("engine")
            .run_session_start()
            .await
    };

    let startup_outcome = run(SessionStartTrigger::Startup).await;

    assert!(startup_outcome.messages.is_empty());
    assert!(startup_outcome.additional_context.is_empty());

    let new_session_outcome = run(SessionStartTrigger::NewSession).await;

    assert!(new_session_outcome.messages.is_empty());
    assert_eq!(new_session_outcome.additional_context.len(), 1);
    assert_eq!(new_session_outcome.additional_context[0], "Fresh session hook fired");
}

#[tokio::test]
async fn test_session_end_hook_execution() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    // Create a hook for session end that outputs a message
    let engine = engine_with(workspace, |hooks| hooks.session_end = vec![hook(None, "echo 'Cleanup complete'", None)]);

    let messages = engine.run_session_end("turn-1", SessionEndReason::Completed).await;

    // Should have one info message with the output
    assert_eq!(messages.len(), 1);
    assert!(messages[0].text.contains("Cleanup complete"));
}

#[tokio::test]
async fn test_notification_hook_execution_uses_notification_type_matcher() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.notification = vec![hook(Some("permission_prompt"), "echo 'Notification hook fired'", None)];
    });

    let messages = engine
        .run_notification(
            NotificationHookType::PermissionPrompt,
            "VT Code approval required",
            "Review the permission prompt.",
        )
        .await;

    assert_eq!(messages.len(), 1);
    assert!(messages[0].text.contains("Notification hook fired"));
}

#[tokio::test]
async fn test_pre_compact_hook_execution_uses_trigger_matcher() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_compact = vec![hook(Some("auto"), "echo 'Compaction hook fired'", None)];
    });

    let outcome = engine
        .run_pre_compact(
            crate::exec::events::CompactionTrigger::Auto,
            crate::exec::events::CompactionMode::Local,
            12,
            5,
        )
        .await;

    assert_eq!(outcome.len(), 1);
    assert!(outcome[0].text.contains("Compaction hook fired"));
}

#[tokio::test]
async fn payloads_carry_the_event_fields() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();
    let save = vec![hook(None, "cat > \"$VT_HOOK_EVENT.json\"", None)];
    let engine = engine_with(workspace, |hooks| {
        hooks.subagent_start = save.clone();
        hooks.user_prompt_submit = save.clone();
        hooks.session_end = save;
    });
    let transcript = workspace.join("subagents/agent-1.jsonl");

    engine.run_subagent_start(&subagent(Some(transcript.clone()))).await;
    engine.run_user_prompt_submit("turn-42", "Test prompt").await;
    engine.run_session_end("turn-99", SessionEndReason::Completed).await;

    let payload = |event: &str| -> Value {
        let mut payload = serde_json::from_str::<Value>(
            &std::fs::read_to_string(workspace.join(format!("{event}.json"))).expect("payload file"),
        )
        .expect("payload JSON");
        let fields = payload.as_object_mut().expect("payload object");
        assert_eq!(fields.remove("hook_event_name"), Some(json!(event)));
        assert_eq!(fields.remove("session_id"), Some(json!("session-123")));
        assert_eq!(fields.remove("cwd"), Some(json!(workspace)));
        payload
    };
    assert_eq!(
        payload("SubagentStart"),
        json!({
            "parent_session_id": "parent-session",
            "child_thread_id": "child-thread",
            "agent_name": "worker",
            "display_label": "@worker",
            "background": true,
            "status": "running",
            "transcript_path": transcript,
        })
    );
    assert_eq!(
        payload("UserPromptSubmit"),
        json!({ "turn_id": "turn-42", "prompt": "Test prompt", "transcript_path": null })
    );
    assert_eq!(
        payload("SessionEnd"),
        json!({ "turn_id": "turn-99", "reason": "completed", "transcript_path": null })
    );
}

#[tokio::test]
async fn test_subagent_start_hook_execution_uses_agent_name_matcher() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.subagent_start = vec![hook(Some("worker"), "echo 'Subagent start matched'", None)];
    });

    let messages = engine.run_subagent_start(&subagent(None)).await;

    assert_eq!(messages.len(), 1);
    assert!(messages[0].text.contains("Subagent start matched"));
}

#[tokio::test]
async fn test_subagent_stop_hook_execution_uses_agent_name_matcher() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.subagent_stop = vec![hook(Some("worker"), "echo 'Subagent stop matched'", None)];
    });

    let messages = engine.run_subagent_stop(&subagent(None)).await;

    assert_eq!(messages.len(), 1);
    assert!(messages[0].text.contains("Subagent stop matched"));
}

#[tokio::test]
async fn test_pre_tool_use_hook_receives_tool_call_id_in_payload() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.pre_tool_use = vec![hook(
            Some("read_file"),
            "python3 -c 'import json,sys; print(json.load(sys.stdin).get(\"tool_call_id\"))'",
            None,
        )];
    });

    let outcome = engine
        .run_pre_tool_use("read_file", Some(&json!({"path": "src/main.rs"})), Some("tool_call_7"))
        .await;

    assert!(outcome.messages.iter().any(|msg| msg.text == "tool_call_7"));
}

#[tokio::test]
async fn test_post_tool_use_hook_receives_tool_call_id_in_payload() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.post_tool_use = vec![hook(
            Some("read_file"),
            "python3 -c 'import json,sys; print(json.load(sys.stdin).get(\"tool_call_id\"))'",
            None,
        )];
    });

    let outcome = engine
        .run_post_tool_use(
            "read_file",
            Some(&json!({"path": "src/main.rs"})),
            &json!({"content": "fn main() {}"}),
            Some("tool_call_7"),
        )
        .await;

    assert!(outcome.messages.iter().any(|msg| msg.text == "tool_call_7"));
}

/// Drift guard for the hook enums whose `as_str()` feeds both the hook
/// payload wire format and the thread-completion record.
///
/// `SessionEndReason` exposes the same canonical value through two hand-written
/// paths: `as_str()` (the hook payload's `reason`) and `thread_completion_status()`
/// (the runtime completion status). A variant added to one match but not the
/// other, or a renamed literal, would silently desynchronize the hook payload
/// from the runtime record. Assert every variant explicitly so the compiler
/// forces both matches to stay complete.
#[test]
fn session_end_reason_strings_match_thread_completion_status() {
    let cases = [
        (SessionEndReason::Completed, "completed"),
        (SessionEndReason::Exit, "exit"),
        (SessionEndReason::Cancelled, "cancelled"),
        (SessionEndReason::Error, "error"),
        (SessionEndReason::NewSession, "new_session"),
    ];
    for (reason, expected) in cases {
        assert_eq!(reason.as_str(), expected, "as_str mismatch for {reason:?}");
        let (status, _subtype) = reason.thread_completion_status(false);
        assert_eq!(status, expected, "thread_completion_status drift for {reason:?}");
    }

    // The budget-limit override is the one intentional divergence; keep it
    // explicit so it is not mistaken for drift.
    let (status, _) = SessionEndReason::Completed.thread_completion_status(true);
    assert_eq!(status, "budget_limit_reached");
}

#[test]
fn hook_enum_as_str_values_are_stable() {
    let start_triggers = [
        (SessionStartTrigger::Startup, "startup"),
        (SessionStartTrigger::Resume, "resume"),
        (SessionStartTrigger::NewSession, "new_session"),
        (SessionStartTrigger::Compact, "compact"),
    ];
    for (trigger, expected) in start_triggers {
        assert_eq!(trigger.as_str(), expected, "start trigger drift for {trigger:?}");
    }

    let notifications = [
        (NotificationHookType::PermissionPrompt, "permission_prompt"),
        (NotificationHookType::IdlePrompt, "idle_prompt"),
    ];
    for (notification, expected) in notifications {
        assert_eq!(notification.as_str(), expected, "notification type drift for {notification:?}");
    }
}

#[tokio::test]
#[cfg_attr(not(target_os = "macos"), ignore = "Lifecycle hooks are for local development only")]
async fn test_user_prompt_submit_hook_allows_prompt_by_default() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    // Create a config with user prompt hooks
    let engine = engine_with(workspace, |hooks| {
        hooks.user_prompt_submit = vec![hook(None, "printf 'Processing prompt...'", None)];
    });

    let outcome = engine.run_user_prompt_submit("turn-1", "Test prompt").await;

    // Should allow the prompt by default
    assert!(outcome.block_reason.is_none());
    assert_eq!(outcome.additional_context.len(), 1);
    assert_eq!(outcome.additional_context[0], "Processing prompt...");
}

#[tokio::test]
async fn test_user_prompt_submit_hook_blocks_prompt_with_exit_code_2() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    // Create a hook that returns exit code 2 to block the prompt
    let engine = engine_with(workspace, |hooks| {
        hooks.user_prompt_submit = vec![hook(None, "echo 'Prompt blocked' >&2; exit 2", None)];
    });

    let outcome = engine.run_user_prompt_submit("turn-1", "Test prompt").await;

    // Should block the prompt
    assert!(outcome.block_reason.is_some());
    assert!(outcome.block_reason.unwrap().contains("Prompt blocked"));
}

#[tokio::test]
async fn test_user_prompt_submit_hook_blocks_prompt_preserves_stdout_context() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.user_prompt_submit = vec![hook(
            None,
            "printf 'Retry with a narrower scope.'; echo 'Prompt blocked' >&2; exit 2",
            None,
        )];
    });

    let outcome = engine.run_user_prompt_submit("turn-1", "Test prompt").await;

    assert_eq!(outcome.block_reason.as_deref(), Some("Prompt blocked"));
    assert_eq!(outcome.additional_context, vec!["Retry with a narrower scope."]);
}

#[tokio::test]
async fn test_session_start_json_like_stdout_failure_does_not_become_context() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.session_start = vec![hook(None, r#"printf '{"additional_context":"missing brace"'"#, None)];
    });

    let outcome = engine.run_session_start().await;

    assert!(outcome.additional_context.is_empty());
    assert!(
        outcome
            .messages
            .iter()
            .any(|message| { message.text.contains("returned invalid JSON output") })
    );
}

#[tokio::test]
async fn test_session_start_structured_message_and_context_are_both_applied() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.session_start = vec![hook(
            None,
            r#"printf '{"systemMessage":"Session banner","hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":["Context one","Context two"]}}'"#,
            None,
        )];
    });

    let outcome = engine.run_session_start().await;

    assert!(outcome.messages.iter().any(|message| message.text == "Session banner"));
    assert_eq!(outcome.additional_context, vec!["Context one", "Context two"]);
}

#[tokio::test]
async fn test_user_prompt_submit_block_requires_stderr_feedback() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| hooks.user_prompt_submit = vec![hook(None, "exit 2", None)]);

    let outcome = engine.run_user_prompt_submit("turn-1", "Test prompt").await;

    assert!(outcome.block_reason.is_none());
    assert!(
        outcome
            .messages
            .iter()
            .any(|message| { message.text.contains("exited with code 2 without stderr feedback") })
    );
}

#[tokio::test]
async fn test_user_prompt_submit_json_block_requires_reason() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let engine = engine_with(workspace, |hooks| {
        hooks.user_prompt_submit = vec![hook(None, r#"printf '{"decision":"block"}'"#, None)];
    });

    let outcome = engine.run_user_prompt_submit("turn-1", "Test prompt").await;

    assert!(outcome.block_reason.is_none());
    assert!(
        outcome
            .messages
            .iter()
            .any(|message| { message.text.contains("decision=block without a non-empty reason") })
    );
}

#[tokio::test]
async fn primary_agent_hooks_dispatch_after_global_hooks() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();

    let mut global = HooksConfig::default();
    global.lifecycle.user_prompt_submit = vec![hook(None, "printf 'global\\n' >> hook-order.txt", None)];

    let mut primary = HooksConfig::default();
    primary.lifecycle.user_prompt_submit = vec![hook(None, "printf 'primary\\n' >> hook-order.txt", None)];

    let mut spec = vtcode_config::builtin_primary_build_agent();
    spec.hooks = Some(primary);
    let active = ActivePrimaryAgent::from_spec(&spec);
    let config = build_primary_agent_hook_config(&global, &active);
    let engine = engine_for(workspace, &config, SessionStartTrigger::Startup).expect("hook engine");

    engine.run_user_prompt_submit("turn-1", "Test prompt").await;

    let order = std::fs::read_to_string(workspace.join("hook-order.txt")).expect("hook order should be recorded");
    assert_eq!(order, "global\nprimary\n");
}

/// Poll (bounded) for `pid` to disappear. SIGKILL delivery races teardown under
/// parallel-suite load, so death assertions must poll rather than single-shot.
#[cfg(unix)]
async fn pid_exited(pid: i32) -> bool {
    for _ in 0..100 {
        if nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

#[cfg(unix)]
#[tokio::test]
async fn session_end_timeout_kills_hook_process_group() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();
    let group_file = workspace.join("hook_group");
    let grandchild_file = workspace.join("grandchild_pid");
    // The hook backgrounds a long sleep (the grandchild), records its pid and
    // the hook shell's own pid/pgid, then waits so the per-command timeout fires.
    let command = format!(
        "sleep 117 & echo $! > '{}'; pgid=$(ps -o pgid= -p $$ | tr -d ' '); echo \"$$ $pgid\" > '{}'; wait",
        grandchild_file.display(),
        group_file.display()
    );
    let engine = engine_with(workspace, |hooks| hooks.session_end = vec![hook(None, &command, Some(2))]);

    // Bounded: without group cleanup, the orphaned grandchild holds the output
    // pipes open and the drain below the per-command timeout never completes.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        engine.run_session_end("turn-1", SessionEndReason::Completed),
    )
    .await
    .expect("session-end run must finish despite the hung hook");

    // Setup proof: the hook ran in its own process group.
    let group = std::fs::read_to_string(&group_file).expect("hook must record its pid/pgid");
    let mut parts = group.split_whitespace();
    let pid: i32 = parts.next().expect("pid").parse().expect("pid int");
    let pgid: i32 = parts.next().expect("pgid").parse().expect("pgid int");
    assert_eq!(pgid, pid, "hook must run in its own process group");

    // Kill proof: the grandchild is gone.
    let grandchild: i32 = std::fs::read_to_string(&grandchild_file)
        .expect("hook must record grandchild pid")
        .trim()
        .parse()
        .expect("grandchild pid int");
    assert!(pid_exited(grandchild).await, "timed-out hook must not leave its grandchild running");
}

#[cfg(unix)]
#[tokio::test]
async fn session_end_abort_kills_hook_process_group() {
    let temp_dir = create_test_workspace();
    let workspace = temp_dir.path();
    let grandchild_file = workspace.join("grandchild_pid");
    let command = format!("sleep 118 & echo $! > '{}'; wait", grandchild_file.display());
    let engine = engine_with(workspace, |hooks| hooks.session_end = vec![hook(None, &command, Some(60))]);

    let handle = tokio::spawn(async move { engine.run_session_end("turn-1", SessionEndReason::Completed).await });
    // Wait for the hook to spawn its grandchild before aborting, so the abort
    // provably races a live descendant rather than a not-yet-spawned hook.
    let mut spawned = false;
    for _ in 0..100 {
        if grandchild_file.exists() {
            spawned = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(spawned, "hook must spawn its grandchild before abort");
    handle.abort();
    let join_result = handle.await;
    assert!(join_result.is_err() && join_result.unwrap_err().is_cancelled(), "run must end via abort");

    let grandchild: i32 = std::fs::read_to_string(&grandchild_file)
        .expect("hook must record grandchild pid")
        .trim()
        .parse()
        .expect("grandchild pid int");
    assert!(pid_exited(grandchild).await, "aborted hook must not leave its grandchild running");
}

mod hook_tooling;
mod workspace_hook_approval;
