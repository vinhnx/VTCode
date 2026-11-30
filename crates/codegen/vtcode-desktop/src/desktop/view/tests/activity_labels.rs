//! Turn activity shimmer labels for tool calls.

use super::*;

#[gpui_kit::test]
fn activity_label_humanizes_tool_calls(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    running_turn_without_content(cx, &view);
    view.update(cx, |view, cx| {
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
        assert_eq!(view.status, "Updating task tracker");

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
        assert_eq!(view.status, "Running command: cargo check --locked");

        view.handle_backend_event(tool_invocation_started_event("session", "turn-1", "item-3", "DiagramCommand"), cx);
        assert_eq!(view.status, "Running Diagram Command");
    });
}
