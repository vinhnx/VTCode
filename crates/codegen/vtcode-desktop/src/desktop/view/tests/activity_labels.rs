//! Turn activity shimmer labels for tool calls. The loading shimmer mirrors
//! CLI progress phases ("Running tools") and never leaks raw tool arguments.

use super::*;

#[gpui_kit::test]
fn activity_label_starts_waiting_for_model_then_runs_tools(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    running_turn_without_content(cx, &view);
    view.update(cx, |view, cx| {
        // A fresh turn waits on the model; the shimmer mirrors the CLI
        // "Waiting for model" phase until the first tool call.
        view.handle_backend_event(turn_started_event("session", "turn-1"), cx);
        assert_eq!(view.status, "Waiting for model");

        view.handle_backend_event(
            tool_invocation_started_event_with_args(
                "session",
                "turn-1",
                "item-1",
                "task_tracker",
                Some(serde_json::json!({"action": "update"})),
            ),
            cx,
        );
        assert_eq!(view.status, "Running tools");

        view.handle_backend_event(
            tool_invocation_started_event_with_args(
                "session",
                "turn-1",
                "item-2",
                "exec_command",
                Some(serde_json::json!({"command": "cargo check --locked"})),
            ),
            cx,
        );
        // Raw commands (including spool paging like `sed -n ... tool_outputs/`)
        // must not leak into the shimmer.
        assert_eq!(view.status, "Running tools");

        // Exec spool pages flip the shimmer to the generic phase (no raw args),
        // matching the CLI which only suppresses its spinner for read-file
        // spool reads.
        view.handle_backend_event(
            tool_invocation_started_event_with_args(
                "session",
                "turn-1",
                "item-spool",
                "exec_command",
                Some(serde_json::json!({"command": "sed -n '1,80p' .vtcode/context/tool_outputs/spool.txt"})),
            ),
            cx,
        );
        assert_eq!(view.status, "Running tools");

        view.handle_backend_event(tool_invocation_started_event("session", "turn-1", "item-3", "DiagramCommand"), cx);
        assert_eq!(view.status, "Running tools");

        view.handle_backend_event(
            mcp_tool_call_started_event("session", "turn-1", "item-4", "some-server__do_thing"),
            cx,
        );
        // MCP names are open-ended and caller-chosen; never leak them into
        // the shimmer.
        assert_eq!(view.status, "Running tools");

        view.handle_backend_event(
            command_execution_started_event(
                "session",
                "turn-1",
                "item-5",
                "sed -n '1,80p' .vtcode/context/tool_outputs/spool.txt",
            ),
            cx,
        );
        // Shell command lines are caller-supplied; the shimmer stays generic.
        assert_eq!(view.status, "Running tools");
    });
}

#[gpui_kit::test]
fn activity_label_appends_turn_elapsed_time(cx: &mut TestAppContext) {
    use std::time::{Duration, Instant};

    let (_window, view) = open_desktop(cx);
    running_turn_without_content(cx, &view);
    view.update(cx, |view, _| {
        // Fresh turn: no elapsed suffix yet.
        view.status = "Running tools".to_string();
        view.turn_lifecycle.active_turn_started_at = Some(Instant::now());
        assert_eq!(view.turn_activity_label(), "Running tools");

        // Long-running turn mirrors the CLI `· {elapsed}s` suffix.
        view.turn_lifecycle.active_turn_started_at = Some(
            Instant::now()
                .checked_sub(Duration::from_secs(107))
                .expect("current instant is later than 107 seconds ago"),
        );
        assert_eq!(view.turn_activity_label(), "Running tools · 1m 47s");

        // No start instant (e.g. restored view): plain status, no suffix.
        view.turn_lifecycle.active_turn_started_at = None;
        assert_eq!(view.turn_activity_label(), "Running tools");
    });
}

#[gpui_kit::test]
fn activity_label_read_file_spool_read_keeps_prior_status(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    running_turn_without_content(cx, &view);
    view.update(cx, |view, cx| {
        view.status = "Thinking".to_string();
        view.handle_backend_event(
            tool_invocation_started_event_with_args(
                "session",
                "turn-1",
                "item-spool",
                "read_file",
                Some(serde_json::json!({"path": ".vtcode/context/tool_outputs/spool.txt"})),
            ),
            cx,
        );
        assert_eq!(view.status, "Thinking");
    });
}

#[gpui_kit::test]
fn activity_label_exec_spool_page_shows_generic_running_tools(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    running_turn_without_content(cx, &view);
    view.update(cx, |view, cx| {
        view.status = "Thinking".to_string();
        view.handle_backend_event(
            tool_invocation_started_event_with_args(
                "session",
                "turn-1",
                "item-spool",
                "exec_command",
                Some(serde_json::json!({
                    "command": "sed -n '1,80p' .vtcode/context/tool_outputs/spool.txt"
                })),
            ),
            cx,
        );
        assert_eq!(view.status, "Running tools");
    });
}
