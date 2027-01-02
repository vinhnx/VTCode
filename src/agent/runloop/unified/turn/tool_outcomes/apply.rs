use anyhow::Result;
use vtcode_core::llm::provider as uni;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::unified::display::reset_inline_input;
use crate::agent::runloop::unified::turn::context::{TurnLoopResult, TurnOutcomeContext};
use crate::agent::runloop::unified::turn::turn_loop::TurnLoopOutcome;

pub(crate) fn apply_turn_outcome(outcome: TurnLoopOutcome, ctx: TurnOutcomeContext<'_>) -> Result<()> {
    match outcome.result {
        TurnLoopResult::Cancelled => {
            if ctx.ctrl_c_state.is_exit_requested() {
                *ctx.session_end_reason = vtcode_core::hooks::SessionEndReason::Exit;
                return Ok(());
            }
            ctx.renderer.line_if_not_empty(MessageStyle::Output)?;
            ctx.renderer
                .line(MessageStyle::Info, "Interrupted current task. Use /exit or Ctrl+D to quit.")?;
            ctx.handle.set_activity_state(vtcode_commons::ui_protocol::ActivityState::Idle);
            ctx.handle
                .set_placeholder(Some(vtcode_config::constants::ui::CHAT_INPUT_PLACEHOLDER_INTERRUPTED.to_owned()));
            ctx.ctrl_c_state.settle_cancel();
            *ctx.session_end_reason = vtcode_core::hooks::SessionEndReason::Cancelled;
            Ok(())
        }
        TurnLoopResult::Exit => {
            *ctx.session_end_reason = vtcode_core::hooks::SessionEndReason::Exit;
            Ok(())
        }
        TurnLoopResult::Aborted => {
            if let Some(last) = ctx.conversation_history.last() {
                match last.role {
                    uni::MessageRole::Assistant | uni::MessageRole::Tool => {
                        let _ = ctx.conversation_history.pop();
                    }
                    _ => {}
                }
            }
            Ok(())
        }
        TurnLoopResult::Blocked { reason } => {
            // A refusal notice is already the turn's final response; printing
            // the same reason again would duplicate it.
            if !outcome.refused
                && let Some(reason) = reason.as_deref()
            {
                let _ = ctx.renderer.line(MessageStyle::Info, reason);
            }
            reset_inline_input(ctx.handle, ctx.default_placeholder.clone());
            Ok(())
        }
        TurnLoopResult::Completed { .. } => {
            // Planning mode can remain selected while waiting for a new
            // request, but its completed turn must stop advertising live work.
            ctx.handle.set_activity_state(vtcode_commons::ui_protocol::ActivityState::Idle);
            if ctx.show_turn_timer {
                ctx.renderer.line(
                    MessageStyle::Info,
                    &format!("Worked for {}", vtcode_commons::message_timestamp::format_turn_elapsed(ctx.turn_elapsed)),
                )?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
    use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
    use vtcode_ui::tui::app::{InlineCommand, InlineHandle};

    use super::*;
    use crate::agent::runloop::unified::state::CtrlCState;

    fn renderer_with_channel() -> (InlineHandle, AnsiRenderer, UnboundedReceiver<InlineCommand>) {
        let (tx, rx) = unbounded_channel();
        let handle = InlineHandle::new_for_tests(tx);
        let renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
        (handle, renderer, rx)
    }

    fn drain_appended_lines(receiver: &mut UnboundedReceiver<InlineCommand>) -> Vec<String> {
        let mut lines = Vec::new();
        while let Ok(command) = receiver.try_recv() {
            if let InlineCommand::AppendLine { segments, .. } = command {
                let line = segments.into_iter().map(|segment| segment.text).collect::<String>();
                if !line.trim().is_empty() {
                    lines.push(line);
                }
            }
        }
        lines
    }

    #[test]
    fn blocked_turn_resets_interactive_input_without_ending_session() {
        let (handle, mut renderer, mut receiver) = renderer_with_channel();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let default_placeholder = None;
        let mut session_end_reason = vtcode_core::hooks::SessionEndReason::Completed;
        let mut conversation_history = Vec::new();
        let outcome = TurnLoopOutcome::new(TurnLoopResult::Blocked { reason: Some("blocked for test".to_owned()) });

        apply_turn_outcome(
            outcome,
            TurnOutcomeContext {
                conversation_history: &mut conversation_history,
                renderer: &mut renderer,
                handle: &handle,
                ctrl_c_state: &ctrl_c_state,
                default_placeholder: &default_placeholder,
                session_end_reason: &mut session_end_reason,
                turn_elapsed: Duration::from_secs(1),
                show_turn_timer: true,
            },
        )
        .expect("apply blocked outcome");

        assert!(matches!(session_end_reason, vtcode_core::hooks::SessionEndReason::Completed));
        let mut saw_clear_input = false;
        let mut saw_default_placeholder = false;
        while let Ok(command) = receiver.try_recv() {
            match command {
                InlineCommand::ClearInput => saw_clear_input = true,
                InlineCommand::SetPlaceholder { hint: None, .. } => saw_default_placeholder = true,
                _ => {}
            }
        }
        assert!(saw_clear_input);
        assert!(saw_default_placeholder);
    }

    #[test]
    fn completed_planning_turn_clears_activity_and_emits_worked_for_divider() {
        let (handle, mut renderer, mut receiver) = renderer_with_channel();
        handle.set_activity_state(vtcode_commons::ui_protocol::ActivityState::Planning);
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let default_placeholder = None;
        let mut session_end_reason = vtcode_core::hooks::SessionEndReason::Completed;
        let mut conversation_history = Vec::new();
        let outcome = TurnLoopOutcome::new(TurnLoopResult::Completed { plan_approved_execution_pending: false });
        conversation_history.push(uni::Message::assistant("done".to_string()));

        apply_turn_outcome(
            outcome,
            TurnOutcomeContext {
                conversation_history: &mut conversation_history,
                renderer: &mut renderer,
                handle: &handle,
                ctrl_c_state: &ctrl_c_state,
                default_placeholder: &default_placeholder,
                session_end_reason: &mut session_end_reason,
                turn_elapsed: Duration::from_secs(90),
                show_turn_timer: true,
            },
        )
        .expect("apply completed outcome");

        let mut activities = Vec::new();
        let mut lines = Vec::new();
        while let Ok(command) = receiver.try_recv() {
            match command {
                InlineCommand::SetActivityState(state) => activities.push(state),
                InlineCommand::AppendLine { segments, .. } => {
                    lines.push(segments.into_iter().map(|segment| segment.text).collect::<String>());
                }
                _ => {}
            }
        }
        assert_eq!(
            activities,
            vec![
                vtcode_commons::ui_protocol::ActivityState::Planning,
                vtcode_commons::ui_protocol::ActivityState::Idle,
            ]
        );
        assert!(lines.iter().any(|line| line == "Worked for 1m 30s"));
    }

    #[test]
    fn cancelled_turn_does_not_emit_worked_for_divider() {
        let (handle, mut renderer, mut receiver) = renderer_with_channel();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        assert!(matches!(ctrl_c_state.register_signal(), crate::agent::runloop::unified::state::CtrlCSignal::Cancel));
        let default_placeholder = None;
        let mut session_end_reason = vtcode_core::hooks::SessionEndReason::Completed;
        let mut conversation_history = Vec::new();
        let outcome = TurnLoopOutcome::new(TurnLoopResult::Cancelled);
        conversation_history.push(uni::Message::assistant("done".to_string()));

        apply_turn_outcome(
            outcome,
            TurnOutcomeContext {
                conversation_history: &mut conversation_history,
                renderer: &mut renderer,
                handle: &handle,
                ctrl_c_state: &ctrl_c_state,
                default_placeholder: &default_placeholder,
                session_end_reason: &mut session_end_reason,
                turn_elapsed: Duration::from_secs(90),
                show_turn_timer: true,
            },
        )
        .expect("apply cancelled outcome");

        assert!(ctrl_c_state.is_cancel_handled());
        assert_eq!(conversation_history.len(), 1);
        assert!(matches!(ctrl_c_state.register_signal(), crate::agent::runloop::unified::state::CtrlCSignal::Exit));
        let lines = drain_appended_lines(&mut receiver);
        assert!(!lines.iter().any(|line| line.contains("Worked for")));
    }

    #[test]
    fn completed_turn_skips_timer_when_disabled() {
        let (handle, mut renderer, mut receiver) = renderer_with_channel();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let default_placeholder = None;
        let mut session_end_reason = vtcode_core::hooks::SessionEndReason::Completed;
        let mut conversation_history = Vec::new();
        let outcome = TurnLoopOutcome::new(TurnLoopResult::Completed { plan_approved_execution_pending: false });
        conversation_history.push(uni::Message::assistant("done".to_string()));

        apply_turn_outcome(
            outcome,
            TurnOutcomeContext {
                conversation_history: &mut conversation_history,
                renderer: &mut renderer,
                handle: &handle,
                ctrl_c_state: &ctrl_c_state,
                default_placeholder: &default_placeholder,
                session_end_reason: &mut session_end_reason,
                turn_elapsed: Duration::from_secs(90),
                show_turn_timer: false,
            },
        )
        .expect("apply completed outcome with timer disabled");

        let lines = drain_appended_lines(&mut receiver);
        assert!(!lines.iter().any(|line| line.contains("Worked for")));
    }
}
