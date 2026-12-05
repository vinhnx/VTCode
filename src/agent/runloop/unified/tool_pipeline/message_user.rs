//! Turn-ending semantics for `message_user`.
//!
//! A successful `message_user` call with `final: true` is the model's closing
//! answer: the turn completes after its result is recorded, and
//! `TurnCompleted.final_response_item_id` points at the derived `UserMessage`
//! item instead of an `AgentMessage`. A non-final post leaves the loop running.
//!
//! `message_user` is never parallel-safe, so every call reaches the sequential
//! `run_tool_call` path, which is the only caller of this helper.

use vtcode_core::config::constants::tools;
use vtcode_core::core::agent::events::user_message_item_id;

use super::status::{ToolExecutionStatus, ToolPipelineOutcome};
use crate::agent::runloop::unified::run_loop_context::HarnessTurnState;

/// Finish the turn after a successful final `message_user` post.
///
/// `item_emitted` reports whether the completed invocation reached a harness
/// emitter, which derives the `UserMessage` item from it. Without an emitter
/// there is no item to reference, so the turn still ends but records no id.
pub(super) fn finish_turn_on_final_post(
    harness_state: &mut HarnessTurnState,
    tool_name: &str,
    harness_item_id: &str,
    item_emitted: bool,
    outcome: &mut ToolPipelineOutcome,
) {
    if tool_name != tools::MESSAGE_USER || !is_final_post(&outcome.status) {
        return;
    }
    outcome.stop_after_tool = true;
    harness_state.mark_final_response_rendered();
    harness_state.mark_final_response_item_emitted(item_emitted.then(|| user_message_item_id(harness_item_id)));
}

fn is_final_post(status: &ToolExecutionStatus) -> bool {
    match status {
        ToolExecutionStatus::Success { output, command_success: true, .. } => {
            output.get("final").and_then(serde_json::Value::as_bool) == Some(true)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::runloop::unified::run_loop_context::{TurnId, TurnRunId};
    use serde_json::json;

    fn harness_state() -> HarnessTurnState {
        HarnessTurnState::new(TurnRunId("run".to_string()), TurnId("turn".to_string()), 60, 0)
    }

    fn success(output: serde_json::Value, command_success: bool) -> ToolPipelineOutcome {
        ToolPipelineOutcome::from_status(ToolExecutionStatus::Success {
            output,
            stdout: None,
            modified_files: Vec::new(),
            command_success,
        })
    }

    #[test]
    fn final_post_ends_turn_and_points_at_user_message_item() {
        let mut state = harness_state();
        let mut outcome = success(json!({"posted": true, "final": true}), true);

        finish_turn_on_final_post(&mut state, tools::MESSAGE_USER, "call-7", true, &mut outcome);

        assert!(outcome.stop_after_tool);
        assert!(state.final_response_rendered());
        assert!(state.final_response_event_emitted());
        assert_eq!(state.final_response_item_id(), Some("call-7:user_message"));
    }

    #[test]
    fn final_post_without_emitter_ends_turn_without_item_id() {
        let mut state = harness_state();
        let mut outcome = success(json!({"posted": true, "final": true}), true);

        finish_turn_on_final_post(&mut state, tools::MESSAGE_USER, "call-7", false, &mut outcome);

        assert!(outcome.stop_after_tool);
        assert!(state.final_response_event_emitted());
        assert_eq!(state.final_response_item_id(), None);
    }

    #[test]
    fn non_final_failed_or_other_tool_posts_keep_the_turn_running() {
        let cases = [
            (tools::MESSAGE_USER, success(json!({"posted": true, "final": false}), true)),
            (tools::MESSAGE_USER, success(json!({"posted": true}), true)),
            (tools::MESSAGE_USER, success(json!({"posted": true, "final": true}), false)),
            (tools::RECORD_DECISION, success(json!({"final": true}), true)),
        ];
        for (tool_name, mut outcome) in cases {
            let mut state = harness_state();
            finish_turn_on_final_post(&mut state, tool_name, "call-1", true, &mut outcome);
            assert!(!outcome.stop_after_tool, "{tool_name}");
            assert!(!state.final_response_rendered(), "{tool_name}");
            assert!(!state.final_response_event_emitted(), "{tool_name}");
        }
    }
}
