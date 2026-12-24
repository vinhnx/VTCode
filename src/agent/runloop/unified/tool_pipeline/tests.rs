use super::execution::execute_tool_with_timeout;
use super::execution_helpers::process_llm_tool_output;
use super::timeout::create_timeout_error;
use super::*;
use crate::agent::runloop::unified::state::CtrlCState;

use serde_json::json;
use std::sync::Arc;
use tokio::sync::Notify;
use vtcode_core::config::PermissionsConfig;
use vtcode_core::config::constants::tools;
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_core::tools::registry::ToolTimeoutCategory;
use vtcode_tui_runtime::ui::inline_theme_from_core_styles;
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
use vtcode_ui::tui::app::{InlineHandle, InlineSession, SessionOptions, spawn_session_with_options};

/// Helper function to create test registry with common setup
async fn create_test_registry(workspace: &std::path::Path) -> ToolRegistry {
    ToolRegistry::new(workspace.to_path_buf()).await
}

/// Helper function to create test renderer with default config
fn create_test_renderer(handle: &InlineHandle) -> AnsiRenderer {
    AnsiRenderer::with_inline_ui(handle.clone(), Default::default())
}

fn create_headless_session() -> InlineSession {
    let (command_tx, _command_rx) = tokio::sync::mpsc::unbounded_channel();
    let (_event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
    InlineSession {
        handle: InlineHandle::new_for_tests(command_tx),
        events: event_rx,
        worker: None,
    }
}

#[test]
fn session_waits_stream_output_without_claiming_a_command_header() {
    let wait = json!({"session_id": "run-1", "action": "wait", "wait_timeout_seconds": 3});
    assert!(streams_pty_output(tools::WRITE_STDIN, &wait));
    assert!(!renders_pty_command_header(tools::WRITE_STDIN, &wait));

    let poll = json!({"session_id": "run-1", "action": "poll"});
    assert!(streams_pty_output(tools::UNIFIED_EXEC, &poll));
    assert!(!renders_pty_command_header(tools::UNIFIED_EXEC, &poll));

    // Asymmetric: a launch owns the header and streams too; a read-only tool
    // neither streams nor owns a header.
    let run = json!({"session_id": "run-1", "action": "run", "command": "cargo check --locked"});
    assert!(streams_pty_output(tools::UNIFIED_EXEC, &run));
    assert!(renders_pty_command_header(tools::UNIFIED_EXEC, &run));
    assert!(!streams_pty_output(tools::READ_FILE, &json!({"path": "a.rs"})));
    assert!(!renders_pty_command_header(tools::READ_FILE, &json!({"path": "a.rs"})));
}

fn build_harness_state() -> crate::agent::runloop::unified::run_loop_context::HarnessTurnState {
    crate::agent::runloop::unified::run_loop_context::HarnessTurnState::new(
        crate::agent::runloop::unified::run_loop_context::TurnRunId("test-run".to_string()),
        crate::agent::runloop::unified::run_loop_context::TurnId("test-turn".to_string()),
        60,
        0,
    )
}

/// Helper function to create common test context components
struct TestContext {
    registry: ToolRegistry,
    renderer: AnsiRenderer,
    session: InlineSession,
    handle: InlineHandle,
    approval_recorder: vtcode_core::tools::ApprovalRecorder,
    permissions_state: Arc<tokio::sync::RwLock<PermissionsConfig>>,
    workspace: std::path::PathBuf,
}

impl TestContext {
    async fn new() -> Self {
        let tmp = tempfile::TempDir::new().unwrap();
        // Canonicalize so the workspace, registry, and file fixtures share one
        // prefix; on macOS TempDir returns a /var/folders alias of
        // /private/var/folders and mixed prefixes trip workspace containment.
        let workspace = vtcode_commons::canonicalize(tmp.path()).unwrap();

        let registry = create_test_registry(&workspace).await;
        let active_styles = theme::active_styles();
        let theme_spec = inline_theme_from_core_styles(&active_styles);
        let mut session = match spawn_session_with_options(
            theme_spec,
            SessionOptions {
                inline_rows: 10,
                workspace_root: Some(workspace.clone()),
                ..SessionOptions::default()
            },
        ) {
            Ok(session) => session,
            Err(err) if err.to_string().contains("stdin is not a terminal") => create_headless_session(),
            Err(err) => panic!("failed to spawn test session: {err:#}"),
        };
        // Skip confirmations for tests to ensure non-interactive success
        session.set_skip_confirmations(true);
        let handle = session.clone_inline_handle();
        let renderer = create_test_renderer(&handle);
        let approval_recorder = vtcode_core::tools::ApprovalRecorder::new(workspace.clone());
        let permissions_state = Arc::new(tokio::sync::RwLock::new(PermissionsConfig::default()));

        Self {
            registry,
            renderer,
            session,
            handle,
            approval_recorder,
            permissions_state,
            workspace,
        }
    }
}

mod run_tool_call;

#[test]
fn cancellation_tokens_share_caller_handles() {
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let tokens = CancellationTokens::new(&state, &notify);

    assert!(Arc::ptr_eq(&tokens.state, &state));
    assert!(Arc::ptr_eq(&tokens.notify, &notify));
    assert!(!tokens.state.is_cancel_requested());

    state.request_local_cancel();
    assert!(tokens.state.is_cancel_requested());
}

#[tokio::test]
async fn execute_tool_with_timeout_honors_cancel_requested_before_start() {
    let registry = ToolRegistry::new(std::env::current_dir().unwrap()).await;
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    ctrl_c_state.request_local_cancel();

    let result =
        execute_tool_with_timeout(&registry, "test_tool", json!({}), &ctrl_c_state, &ctrl_c_notify, None, 0).await;

    assert!(matches!(result, ToolExecutionStatus::Cancelled), "got {result:?}");
}

#[tokio::test]
async fn test_execute_tool_with_timeout() {
    // Setup test dependencies
    let registry = ToolRegistry::new(std::env::current_dir().unwrap()).await;
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());

    // Test a simple tool execution with unknown tool
    let result =
        execute_tool_with_timeout(&registry, "test_tool", json!({}), &ctrl_c_state, &ctrl_c_notify, None, 0).await;

    // Verify the result - unknown tool should return error or failure
    match result {
        ToolExecutionStatus::Failure { .. } => {
            // Expected for unknown tool
        }
        ToolExecutionStatus::Success { ref output, .. } => {
            // Tool returns success with error in output for unknown tools
            if output.get("error").is_some() {
                // This is acceptable - tool returned an error object
            } else {
                panic!("Expected tool to return error object for unknown tool");
            }
        }
        other => panic!("Unexpected result type: {other:?}"),
    }
}

#[tokio::test]
async fn test_ask_questions_alias_is_rejected() {
    let tmp = tempfile::TempDir::new().unwrap();
    let registry = ToolRegistry::new(tmp.path().to_path_buf()).await;
    let tool = registry.get_tool(tools::ASK_QUESTIONS);
    assert!(tool.is_none());
}

#[tokio::test]
async fn test_ask_user_question_alias_is_rejected() {
    let tmp = tempfile::TempDir::new().unwrap();
    let registry = ToolRegistry::new(tmp.path().to_path_buf()).await;
    let tool = registry.get_tool(tools::ASK_USER_QUESTION);
    assert!(tool.is_none());
}

#[test]
fn test_process_tool_output() {
    // Test successful output
    let output = json!({
        "exit_code": 0,
        "stdout": "test output",
        "modified_files": ["file1.txt", "file2.txt"],
        "has_more": false
    });

    let status = process_llm_tool_output(output);
    if let ToolExecutionStatus::Success {
        output: _, stdout, modified_files, command_success, ..
    } = status
    {
        assert_eq!(stdout, Some("test output".to_string()));
        assert_eq!(modified_files, vec!["file1.txt", "file2.txt"]);
        assert!(command_success);
    } else {
        panic!("Expected Success variant");
    }
}

#[test]
fn test_process_apply_patch_output_collects_internal_modified_files() {
    let output = json!({
        "success": true,
        "applied": [{"path": "src/widget.rs", "operation": "update"}],
        "modified_files": ["/workspace/src/widget.rs"]
    });

    match process_llm_tool_output(output) {
        ToolExecutionStatus::Success { modified_files, command_success, .. } => {
            assert_eq!(modified_files, vec!["/workspace/src/widget.rs"]);
            assert!(command_success);
        }
        other => panic!("expected apply_patch success, got: {other:?}"),
    }
}

#[test]
fn test_process_tool_output_loop_detection() {
    // Test loop detection output - should return Failure with clear message
    let output = json!({
        "error": {
            "tool_name": "read_file",
            "error_type": "PolicyViolation",
            "message": "Tool 'read_file' blocked after 5 identical invocations in recent history (limit: 5)",
            "is_recoverable": false,
            "recovery_suggestions": [],
            "original_error": null
        },
        "loop_detected": true,
        "repeat_count": 5,
        "tool": "read_file"
    });

    let status = process_llm_tool_output(output);
    // loop_detected is now treated as Success (not Failure) so it does not
    // increment the consecutive_blocked_tool_calls fuse.
    if let ToolExecutionStatus::Success { output, .. } = status {
        assert_eq!(
            output.get("loop_detected").and_then(|v| v.as_bool()),
            Some(true),
            "loop_detected flag must be preserved in the output"
        );
        assert_eq!(output.get("repeat_count").and_then(|v| v.as_u64()), Some(5));
        assert_eq!(output.get("tool").and_then(|v| v.as_str()), Some("read_file"));
    } else {
        panic!("Expected Success variant for loop detection (to avoid blocked-streak increment), got: {status:?}");
    }
}

#[test]
fn test_create_timeout_error() {
    let status = create_timeout_error("test_tool", ToolTimeoutCategory::Default, Some(Duration::from_secs(42)));
    if let ToolExecutionStatus::Timeout { error } = status {
        assert!(error.message.contains("test_tool"));
        assert!(error.message.contains("timeout ceiling"));
        assert!(error.message.contains("42"));
    } else {
        panic!("Expected Timeout variant");
    }
}

#[test]
fn is_exec_session_call_covers_session_tools_only() {
    let session_args = json!({ "session_id": "run-abc", "chars": "y\n" });
    for tool in EXEC_SESSION_FOLLOWUP_TOOLS {
        assert!(is_exec_session_call(tool, &session_args), "{tool} should be a session call");
    }

    let poll = json!({ "session_id": "run-abc", "action": "poll" });
    assert!(is_exec_session_call(tools::UNIFIED_EXEC, &poll));

    // Command launches are not session follow-ups: they preview the command.
    let run = json!({ "action": "run", "cmd": "cargo check" });
    assert!(!is_exec_session_call(tools::UNIFIED_EXEC, &run));
    assert!(!is_exec_session_call(tools::EXEC_COMMAND, &json!({ "cmd": "ls" })));
    assert!(!is_exec_session_call(tools::READ_FILE, &json!({ "path": "AGENTS.md" })));
}

#[test]
fn is_exec_session_call_treats_actionless_unified_exec_as_followup() {
    // An uninferable action (`command_session_action` returns `None`) is not
    // `run`, so it lands on the follow-up side. Such a call fails execution
    // before rendering and collapses to no detail rows either way, so this only
    // pins a degenerate input.
    assert!(is_exec_session_call(tools::UNIFIED_EXEC, &json!({})));
    // A command field infers `run`, which is the launch path.
    assert!(!is_exec_session_call(tools::UNIFIED_EXEC, &json!({ "cmd": "cargo check" })));
    // An explicit `run` action is a launch even with a session id present.
    assert!(!is_exec_session_call(
        tools::UNIFIED_EXEC,
        &json!({ "action": "run", "cmd": "cargo check", "session_id": "run-abc" })
    ));
}

#[test]
fn command_launch_names_cover_canonical_and_legacy_launchers_only() {
    for launcher in [tools::EXEC_COMMAND, tools::UNIFIED_EXEC, tools::LEGACY_COMMAND_SESSION] {
        assert!(is_command_launch_tool_name(launcher), "{launcher} launches a command");
    }
    // Near misses: follow-ups address a running session, the legacy dispatcher
    // spelling is recognized only by policy-denial guidance, PTY helpers are a
    // separate family, and matching is exact (no case folding or trimming).
    for other in [
        tools::WRITE_STDIN,
        tools::LEGACY_UNIFIED_EXEC,
        tools::RUN_PTY_CMD,
        "Exec_Command",
        " exec_command",
        "",
    ] {
        assert!(!is_command_launch_tool_name(other), "{other:?} is not a launcher");
    }
}

/// Counts its calls and finishes only after the test has sent stray wakes.
struct SlowCounter(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl vtcode_core::tools::traits::Tool for SlowCounter {
    async fn execute(&self, _args: Value) -> anyhow::Result<Value> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok(json!({"ok": true}))
    }

    fn name(&self) -> &str {
        "slow_counter"
    }

    fn description(&self) -> &str {
        "Counts calls"
    }
}

#[tokio::test]
async fn an_unanswered_quit_does_not_run_the_tool_twice() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let dir = tempfile::tempdir().unwrap();
    let registry = create_test_registry(dir.path()).await;
    registry
        .register_tool(vtcode_core::tools::registry::ToolRegistration::from_tool_instance(
            "slow_counter",
            vtcode_core::config::types::CapabilityLevel::CodeSearch,
            SlowCounter(calls.clone()),
        ))
        .await
        .unwrap();
    registry.allow_all_tools().await.unwrap();
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let press_quit = async {
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(30)).await;
            let _ = state.request_quit_intent();
            notify.notify_one();
        }
    };
    let (result, ()) = tokio::join!(
        execute_tool_with_timeout(&registry, "slow_counter", json!({}), &state, &notify, None, 0),
        press_quit,
    );
    assert!(matches!(result, ToolExecutionStatus::Success { .. }), "got {result:?}");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}
