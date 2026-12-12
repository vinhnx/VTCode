//! Steer and queue-edit event handling for [`InlineEventContext`].
//!
//! Extracted from `context.rs` to keep the event-context module under its
//! file-length budget; behavior is unchanged.

use std::sync::Arc;

use anyhow::Result;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineEvent, InlineMessageKind, InlineSegment, InlineTextStyle, SubmittedInput};

use super::super::action::InlineLoopAction;
use super::super::queue::InlineQueueState;
use super::InlineEventContext;
use crate::agent::runloop::unified::state::steer_seq_from_entry_id;

impl<'a> InlineEventContext<'a> {
    pub(super) fn handle_steer(
        &mut self,
        input: SubmittedInput,
        queue: &mut InlineQueueState<'_>,
    ) -> Result<InlineLoopAction> {
        if input.has_attachments() {
            self.state.reset_interrupt_state();
            self.state.renderer().line(
                MessageStyle::Warning,
                "Live steering supports text only. Remove image attachments before steering.",
            )?;
            self.modal.restore_input_draft(input);
            Ok(InlineLoopAction::Continue)
        } else if let Some(pending) = self.ctrl_c_state.take_pending_steer(&input) {
            // A live handoff is outstanding and its pending row is
            // already visible. Park the receipt until the runtime
            // reports its terminal outcome: acceptance links the
            // intent id and the row retires when the steering
            // boundary applies the intent after the current tool
            // call; only a rejection removes the row and falls
            // through to the ordinary queue, exactly once.
            let handle = self.handle.clone();
            let ctrl_c_state = self.ctrl_c_state.clone();
            let original = pending.input;
            let seq = pending.seq;
            let row_retired = pending.row_retired;
            tokio::spawn(async move {
                match pending.receipt.await {
                    Ok(vtcode_core::core::agent::steering::SteerOutcome::Accepted { intent_id }) => {
                        if row_retired {
                            // Already delivered (or cancelled) before
                            // this event drained: discard the pairing
                            // record silently instead of queueing twice.
                            ctrl_c_state.remove_pending_steer(seq);
                        } else {
                            ctrl_c_state.mark_pending_steer_accepted(seq, &intent_id);
                        }
                    }
                    _ => {
                        // Rejected, turn closed first, or the receipt
                        // was abandoned on session/turn replacement.
                        ctrl_c_state.remove_pending_steer(seq);
                        ctrl_c_state.publish_merged_queued_inputs(&handle);
                        if ctrl_c_state.is_steer_cancelled(seq) {
                            // The user edited this message back into
                            // the composer: it must not run anyway.
                            return;
                        }
                        if let Err(error) =
                            handle.defer_event(InlineEvent::RejectedSteerFallback { seq, input: original.clone() })
                        {
                            tracing::warn!(%error, "could not defer rejected steer to the inline queue");
                            // Never lose the message silently: the row
                            // already left the visible list, so name
                            // the loss (with its text) in the transcript.
                            handle.append_line(
                                InlineMessageKind::Warning,
                                vec![InlineSegment {
                                    text: format!(
                                        "Rejected steer could not be re-queued and was lost: {}",
                                        vtcode_commons::sanitizer::sanitize_terminal_text(&original.text, 200)
                                    ),
                                    style: Arc::new(InlineTextStyle::default()),
                                }],
                            );
                        }
                    }
                }
            });
            Ok(self.input_processor().passive())
        } else {
            // Steering was unavailable (no sender, closed channel, or
            // the callback never ran). Queue the message so it is
            // processed once the agent is ready instead of vanishing.
            self.state.reset_interrupt_state();
            let primary_agent = self.modal.active_primary_agent_name();
            Ok(self.input_processor().queue_submit(input, queue, primary_agent))
        }
    }

    /// Ordinary-queue delivery of a rejected steer, processed on the
    /// main task so a queue-edit tombstone created after the watcher
    /// deferred this fallback still suppresses it. The watcher-side
    /// cancel check alone races the buffered edit event.
    pub(super) fn handle_rejected_fallback(
        &mut self,
        seq: u64,
        input: SubmittedInput,
        queue: &mut InlineQueueState<'_>,
    ) -> InlineLoopAction {
        if self.ctrl_c_state.is_steer_cancelled(seq) {
            return self.input_processor().passive();
        }
        self.state.reset_interrupt_state();
        let primary_agent = self.modal.active_primary_agent_name();
        self.input_processor().queue_submit(input, queue, primary_agent)
    }

    pub(super) fn handle_edit_queue(
        &mut self,
        entry_id: Option<String>,
        text: String,
        target_is_steer: bool,
        queue: &mut InlineQueueState<'_>,
    ) -> InlineLoopAction {
        self.state.reset_interrupt_state();
        // The UI popped its last visible row for editing. Retire
        // that exact row by snapshot identity first: a steer id
        // cancels its pending steer, a queued id removes that
        // queued input. Only optimistic rows (local-only ids the
        // runloop never assigned) miss legitimately and fall
        // through to the text route below. An acknowledged id
        // that misses means the row already dispatched, applied,
        // or was retired while the gesture was in flight; falling
        // back to text then could delete a different row carrying
        // the same text, so it is a no-op.
        let mut handled = false;
        if let Some(entry_id) = entry_id.as_deref() {
            if let Some(seq) = steer_seq_from_entry_id(entry_id) {
                handled = self.ctrl_c_state.cancel_pending_steer(seq, &text);
                if handled {
                    self.ctrl_c_state.publish_merged_queued_inputs(self.handle);
                }
            } else {
                handled = queue.edit_entry_id(entry_id);
            }
        }
        // A steer-row edit already tombstoned at send time must not
        // fall through to text routing here: that could delete a
        // same-text queued row the user never edited.
        let already_cancelled = target_is_steer && self.ctrl_c_state.has_cancelled_steer_text(&text);
        let text_fallback = !already_cancelled && entry_id.as_deref().is_none_or(|id| id.starts_with("local-"));
        if !handled && text_fallback {
            let steer_at = self.ctrl_c_state.newest_pending_steer(&text);
            let edit_steer =
                steer_at.is_some_and(|(_, at)| queue.last_queued_at().is_none_or(|queued_at| at >= queued_at));
            if edit_steer {
                if let Some((seq, _)) = steer_at {
                    self.ctrl_c_state.cancel_pending_steer(seq, &text);
                    self.ctrl_c_state.publish_merged_queued_inputs(self.handle);
                }
            } else {
                queue.edit_queued_text(&text);
            }
        }
        InlineLoopAction::Continue
    }
}
