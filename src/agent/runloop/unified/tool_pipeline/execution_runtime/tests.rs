use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;
use vtcode_core::config::constants::tools;
use vtcode_core::tools::registry::{ExecSettlementMode, ToolRegistry};
use vtcode_core::tools::result_cache::ToolResultCache;
use vtcode_ui::tui::app::{InlineCommand, InlineHandle};

use super::{
    ProgressCallbackGuard, StreamingOutputCoalescer, TOOL_EXECUTION_METADATA_FIELD, compact_command_header,
    execute_prevalidated_read_only_with_cache, extract_pty_stream_command, pty_stream_owner, set_tool_execution_status,
    should_cache_success_output, should_show_loading_ui_for_tool_call,
};
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::state::CtrlCState;
use tempfile::TempDir;

#[test]
fn compact_command_header_follows_tool_display_mode() {
    use vtcode_core::config::ToolDisplayMode;
    use vtcode_core::config::loader::VTCodeConfig;

    // No config matches the renderer default (compact).
    assert!(compact_command_header(None));

    let mut config = VTCodeConfig::default();
    config.ui.tool_display_mode = ToolDisplayMode::Compact;
    assert!(compact_command_header(Some(&config)));
    config.ui.tool_display_mode = ToolDisplayMode::Expanded;
    assert!(!compact_command_header(Some(&config)));
    // Unknown modes normalize to expanded on the renderer.
    config.ui.tool_display_mode = ToolDisplayMode::Unknown;
    assert!(!compact_command_header(Some(&config)));
}

#[test]
fn extracts_command_for_run_pty_cmd() {
    let args = json!({ "command": "cargo check -p vtcode-core" });
    assert_eq!(
        extract_pty_stream_command(tools::RUN_PTY_CMD, &args),
        Some("cargo check -p vtcode-core".to_string())
    );
}

#[test]
fn pty_stream_owner_accepts_compact_session_id() {
    assert_eq!(
        pty_stream_owner(tools::WRITE_STDIN, &json!({"action": "wait", "s": "run-1"})),
        Some("run-1".to_string())
    );
    assert_eq!(
        pty_stream_owner(tools::UNIFIED_EXEC, &json!({"action": "poll", "session_id": " run-2 "})),
        Some("run-2".to_string())
    );
    assert_eq!(pty_stream_owner(tools::RUN_PTY_CMD, &json!({"command": "cargo check"})), None);
}

#[test]
fn extracts_command_for_command_session_run_action() {
    let args = json!({
        "action": "run",
        "command": ["cargo", "check", "-p", "vtcode-core"]
    });
    assert_eq!(
        extract_pty_stream_command(tools::UNIFIED_EXEC, &args),
        Some("cargo check -p vtcode-core".to_string())
    );
}

#[test]
fn falls_back_to_raw_on_unbalanced_quotes() {
    // `shell_words::split` fails on `python3 -c "`; display still shows
    // the raw string instead of dropping the header entirely.
    let args = json!({ "command": "python3 -c \"" });
    assert_eq!(extract_pty_stream_command(tools::RUN_PTY_CMD, &args), Some("python3 -c \"".to_string()));
}

#[test]
fn ignores_non_run_command_session_actions() {
    let args = json!({
        "action": "poll",
        "session_id": "run-123"
    });
    assert_eq!(extract_pty_stream_command(tools::UNIFIED_EXEC, &args), None);
}

#[test]
fn appends_args_suffix_for_run_pty_cmd() {
    let args = json!({
        "command": "cargo",
        "args": ["check", "-p", "vtcode-core"]
    });
    assert_eq!(
        extract_pty_stream_command(tools::RUN_PTY_CMD, &args),
        Some("cargo check -p vtcode-core".to_string())
    );
}

#[tokio::test]
async fn progress_callback_guard_restores_previous_on_drop() {
    let temp_dir = TempDir::new().expect("create temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;

    let first_hits = Arc::new(AtomicUsize::new(0));
    let first_hits_clone = Arc::clone(&first_hits);
    registry.set_progress_callback(Arc::new(move |_, _| {
        let _ = first_hits_clone.fetch_add(1, Ordering::SeqCst);
    }));

    let second_hits = Arc::new(AtomicUsize::new(0));
    let second_hits_clone = Arc::clone(&second_hits);

    {
        let _guard = ProgressCallbackGuard::replace(
            &registry,
            Arc::new(move |_, _| {
                let _ = second_hits_clone.fetch_add(1, Ordering::SeqCst);
            }),
        );

        if let Some(current) = registry.progress_callback() {
            current("run_pty_cmd", "chunk");
        }
        assert_eq!(second_hits.load(Ordering::SeqCst), 1);
    }

    if let Some(current) = registry.progress_callback() {
        current("run_pty_cmd", "chunk");
    }
    assert_eq!(first_hits.load(Ordering::SeqCst), 1);
}

#[test]
fn caches_completed_command_outputs_only() {
    let completed = json!({
        "output": "diff --git a b",
        "exit_code": 0,
        "is_exited": true
    });
    let partial = json!({
        "output": "partial",
        "is_exited": false,
        "process_id": "run-123",
        "next_continue_args": {
            "session_id": "run-123"
        }
    });
    let chunked = json!({
        "content": "partial",
        "next_read_args": {
            "path": ".vtcode/context/tool_outputs/out.txt",
            "offset": 41,
            "limit": 40
        }
    });

    assert!(should_cache_success_output(tools::RUN_PTY_CMD, &completed, true));
    assert!(!should_cache_success_output(tools::RUN_PTY_CMD, &partial, true));
    assert!(!should_cache_success_output(tools::READ_FILE, &chunked, true));
}

#[test]
fn caches_non_command_success_outputs() {
    let output = json!({"results": []});

    assert!(should_cache_success_output("read_file", &output, true));
}

#[tokio::test]
async fn prevalidated_read_only_execution_populates_shared_cache() {
    let temp_dir = TempDir::new().expect("create temp dir");
    let file_path = temp_dir.path().join("fixture.txt");
    std::fs::write(&file_path, "before\n").expect("write initial fixture");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let cache = Arc::new(tokio::sync::RwLock::new(ToolResultCache::new(8)));
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(tokio::sync::Notify::new());
    let args = json!({"path": "fixture.txt", "line_start": 1, "line_end": 1});

    let first = execute_prevalidated_read_only_with_cache(
        &registry,
        &cache,
        tools::READ_FILE,
        &args,
        &ctrl_c_state,
        &ctrl_c_notify,
        None,
        0,
        ExecSettlementMode::Manual,
        false,
        None,
    )
    .await;
    let first_output = match first {
        super::ToolExecutionStatus::Success { output, .. } => output,
        other => panic!("expected first read to succeed, got {other:?}"),
    };
    assert_eq!(cache.read().await.stats().current_size, 1);

    std::fs::write(&file_path, "after\n").expect("write updated fixture");
    let second = execute_prevalidated_read_only_with_cache(
        &registry,
        &cache,
        tools::READ_FILE,
        &args,
        &ctrl_c_state,
        &ctrl_c_notify,
        None,
        0,
        ExecSettlementMode::Manual,
        false,
        None,
    )
    .await;
    let second_output = match second {
        super::ToolExecutionStatus::Success { output, .. } => output,
        other => panic!("expected cached read to succeed, got {other:?}"),
    };

    let mut first_cached_shape = first_output;
    first_cached_shape
        .as_object_mut()
        .expect("read output object")
        .remove(TOOL_EXECUTION_METADATA_FIELD);
    assert_eq!(second_output, first_cached_shape);
    assert_eq!(cache.read().await.stats().hits, 1);
}

#[tokio::test]
async fn required_git_inspection_bypasses_the_shared_pipeline_cache() {
    let dir = TempDir::new().unwrap();
    for argv in [vec!["init", "--quiet"], vec!["add", "fixture.txt"]] {
        std::fs::write(dir.path().join("fixture.txt"), "before\n").unwrap();
        assert!(
            std::process::Command::new("git")
                .args(argv)
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        );
    }
    let registry = ToolRegistry::new(dir.path().to_path_buf()).await;
    registry.allow_all_tools().await.unwrap();
    let cache = Arc::new(tokio::sync::RwLock::new(ToolResultCache::new(8)));
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let notify = Arc::new(tokio::sync::Notify::new());
    let command = "git diff -- fixture.txt";
    let args = json!({"cmd":command});
    let first = execute_prevalidated_read_only_with_cache(
        &registry,
        &cache,
        tools::EXEC_COMMAND,
        &args,
        &ctrl_c_state,
        &notify,
        None,
        0,
        ExecSettlementMode::Manual,
        false,
        None,
    )
    .await;
    assert!(matches!(first, super::ToolExecutionStatus::Success { command_success: true, .. }));
    assert_eq!(cache.read().await.stats().current_size, 1);
    std::fs::write(dir.path().join("fixture.txt"), "after\n").unwrap();
    registry
        .execute_tool(
            tools::TASK_TRACKER,
            json!({"action":"create", "items":[{
                "description":"Review fixture", "verify":[command]
            }]}),
        )
        .await
        .unwrap();
    registry.restore_completion_verification_debt();
    let second = execute_prevalidated_read_only_with_cache(
        &registry,
        &cache,
        tools::EXEC_COMMAND,
        &args,
        &ctrl_c_state,
        &notify,
        None,
        0,
        ExecSettlementMode::Manual,
        false,
        None,
    )
    .await;
    let super::ToolExecutionStatus::Success { output, .. } = second else {
        panic!("{second:?}")
    };
    assert!(output.to_string().contains("+after"), "{output}");
    assert_eq!(cache.read().await.stats().hits, 0);
    assert!(registry.completion_verifier_passed(command));
}

#[test]
fn suppresses_loading_ui_for_spool_file_reads() {
    let read_args = json!({
        "path": ".vtcode/context/tool_outputs/command_session_123.txt",
        "offset": 41,
        "limit": 40
    });
    let unified_args = json!({
        "action": "read",
        "path": ".vtcode/context/tool_outputs/command_session_123.txt",
        "offset": 41,
        "limit": 40
    });

    assert!(!should_show_loading_ui_for_tool_call(tools::READ_FILE, &read_args));
    assert!(!should_show_loading_ui_for_tool_call(tools::UNIFIED_FILE, &unified_args));
}

#[test]
fn keeps_loading_ui_for_regular_file_reads() {
    let read_args = json!({
        "path": "src/main.rs",
        "offset": 1,
        "limit": 100
    });
    let unified_read_args = json!({
        "action": "read",
        "path": "src/main.rs",
        "offset": 1,
        "limit": 100
    });
    let unified_write_args = json!({
        "action": "write",
        "path": ".vtcode/context/tool_outputs/command_session_123.txt",
        "content": "replacement"
    });

    assert!(should_show_loading_ui_for_tool_call(tools::READ_FILE, &read_args));
    assert!(should_show_loading_ui_for_tool_call(tools::UNIFIED_FILE, &unified_read_args));
    assert!(should_show_loading_ui_for_tool_call(tools::UNIFIED_FILE, &unified_write_args));
}

#[test]
fn setting_tool_execution_status_humanizes_call() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);

    set_tool_execution_status(&handle, "task_tracker", &json!({"action": "update"}));
    match rx.try_recv().expect("status command expected") {
        InlineCommand::SetInputStatus { left, right } => {
            assert_eq!(left.as_deref(), Some("Updating task tracker..."));
            assert_eq!(right, None);
        }
        _ => panic!("expected input status command"),
    }

    set_tool_execution_status(&handle, "diagram_render", &json!({}));
    match rx.try_recv().expect("status command expected") {
        InlineCommand::SetInputStatus { left, .. } => assert_eq!(left.as_deref(), Some("Running Diagram Render...")),
        _ => panic!("expected input status command"),
    }
}

#[test]
fn coalescer_emits_started_and_updated_events() {
    let temp_dir = TempDir::new().expect("create temp dir");
    let harness_path = temp_dir.path().join("events.jsonl");
    let emitter = HarnessEventEmitter::new(harness_path.clone()).expect("emitter");
    let coalescer = StreamingOutputCoalescer::new(emitter, "tool-1".to_string(), "tool_call_0".to_string());

    coalescer.on_chunk("abc");
    coalescer.on_chunk("def");
    coalescer.flush();

    let content = std::fs::read_to_string(harness_path).expect("read harness events");
    let lines = content.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 3);

    let started: serde_json::Value = serde_json::from_str(lines[0]).expect("parse event");
    assert_eq!(started["event"]["type"].as_str(), Some("item.started"));
    assert_eq!(started["event"]["item"]["output"].as_str(), Some(""));

    let first_update: serde_json::Value = serde_json::from_str(lines[1]).expect("parse event");
    assert_eq!(first_update["event"]["type"].as_str(), Some("item.updated"));
    assert_eq!(first_update["event"]["item"]["output"].as_str(), Some("abc"));

    // Each update emits only the new chunk, not the full accumulated output.
    // This avoids O(n^2) memory from cloning the full output on every chunk.
    // The final tool_output_completed_event carries the full output.
    let second_update: serde_json::Value = serde_json::from_str(lines[2]).expect("parse event");
    assert_eq!(second_update["event"]["type"].as_str(), Some("item.updated"));
    assert_eq!(second_update["event"]["item"]["output"].as_str(), Some("def"));
}

/// The rows of a running command carry the id its call was given here, and
/// stopping by that id is how a client ends one command of a turn.
#[cfg(unix)]
#[tokio::test]
async fn a_command_is_known_by_the_item_of_the_call_that_started_it() {
    let temp_dir = TempDir::new().expect("temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    registry.allow_all_tools().await.expect("tools allowed");
    let cache = Arc::new(tokio::sync::RwLock::new(ToolResultCache::new(8)));
    let (state, notify) = (Arc::new(CtrlCState::new()), Arc::new(tokio::sync::Notify::new()));
    let args = json!({"cmd": "sleep 60", "yield_time_ms": 30_000});
    let call = execute_prevalidated_read_only_with_cache(
        &registry,
        &cache,
        tools::EXEC_COMMAND,
        &args,
        &state,
        &notify,
        None,
        0,
        ExecSettlementMode::Manual,
        false,
        Some("item-7"),
    );
    let stop = async {
        assert!(!registry.stop_command_of_call_and_observe_cleanup("item-8").await.unwrap());
        while !registry.stop_command_of_call_and_observe_cleanup("item-7").await.unwrap() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let (status, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), async { tokio::join!(call, stop) })
        .await
        .expect("the stop ends the call");
    let super::ToolExecutionStatus::Success { output, command_success, .. } = status else {
        panic!("a stopped command still has a result: {status:?}");
    };
    assert!(!command_success);
    assert!(output.to_string().contains("The user stopped this command"), "{output}");
}
