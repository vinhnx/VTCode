//! Steers that no turn took, and edits of the pending rows.

use std::sync::Arc;

use anyhow::Result;
use vtcode_core::core::agent::steering::SteerOutcome;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineEvent, InlineMessageKind, InlineSegment, InlineTextStyle, SubmittedInput};

use super::events::queue_submit;
use crate::agent::runloop::unified::state::steer_seq_from_entry_id;
use crate::agent::runloop::unified::turn::Session;

pub(super) fn steer(s: &mut Session<'_>, input: SubmittedInput) -> Result<()> {
    if input.has_attachments() {
        s.renderer.line(
            MessageStyle::Warning,
            "Live steering supports text only. Remove image attachments before steering.",
        )?;
        s.handle.restore_input_draft(input);
        return Ok(());
    }
    let Some(pending) = s.ctrl_c_state.take_pending_steer(&input) else {
        // No turn could take it (no sender, closed channel, or the callback
        // never ran). Queue the message so it does not vanish.
        queue_submit(s, input);
        return Ok(());
    };

    // A live handoff is outstanding and its pending row is already visible.
    // Park the receipt until the runtime reports the outcome: acceptance links
    // the intent id, and the row retires when the steering boundary applies the
    // intent after the current tool call. Only a rejection removes the row and
    // falls through to the ordinary queue, exactly once.
    let handle = s.handle.clone();
    let ctrl_c_state = s.ctrl_c_state.clone();
    let seq = pending.seq;
    tokio::spawn(async move {
        if let Ok(SteerOutcome::Accepted { intent_id }) = pending.receipt.await {
            if pending.row_retired {
                // Already delivered (or cancelled) before this event drained:
                // discard the pairing record silently, or it queues twice.
                ctrl_c_state.remove_pending_steer(seq);
            } else {
                ctrl_c_state.mark_pending_steer_accepted(seq, &intent_id);
            }
            return;
        }
        // Rejected, turn closed first, or the receipt was abandoned on
        // session/turn replacement.
        ctrl_c_state.remove_pending_steer(seq);
        ctrl_c_state.publish_merged_queued_inputs(&handle);
        if ctrl_c_state.is_steer_cancelled(seq) {
            // The user edited this message back into the composer: it must not
            // run anyway.
            return;
        }
        let input = pending.input;
        if let Err(error) = handle.defer_event(InlineEvent::RejectedSteerFallback { seq, input: input.clone() }) {
            tracing::warn!(%error, "could not defer rejected steer to the inline queue");
            // Never lose the message silently: the row already left the visible
            // list, so name the loss (with its text) in the transcript.
            let text = format!(
                "Rejected steer could not be re-queued and was lost: {}",
                vtcode_commons::sanitizer::sanitize_terminal_text(&input.text, 200)
            );
            let style = Arc::new(InlineTextStyle::default());
            handle.append_line(InlineMessageKind::Warning, vec![InlineSegment { text, style }]);
        }
    });
    Ok(())
}

/// Take back the row the UI popped for editing.
///
/// Retire that exact row by snapshot identity first: a steer id cancels its
/// pending steer, a queued id removes that queued input. Only optimistic rows
/// (local-only ids the runloop never assigned) miss legitimately and fall
/// through to the text route. An acknowledged id that misses means the row
/// already dispatched, applied, or was retired while the gesture was in flight;
/// falling back to text then could delete a different row with the same text.
pub(super) fn edit_queue(s: &mut Session<'_>, entry_id: Option<String>, text: &str, target_is_steer: bool) {
    let found = match entry_id.as_deref() {
        None => false,
        Some(id) => match steer_seq_from_entry_id(id) {
            Some(seq) => cancel_steer(s, seq, text),
            None => s.queue.remove_id(id),
        },
    };
    // A steer-row edit already tombstoned at send time must not fall through to
    // text routing: that could delete a same-text queued row the user never
    // edited.
    let already_cancelled = target_is_steer && s.ctrl_c_state.has_cancelled_steer_text(text);
    let acknowledged = entry_id.is_some_and(|id| !id.starts_with("local-"));
    if found || already_cancelled || acknowledged {
        return;
    }
    match s.ctrl_c_state.newest_pending_steer(text) {
        Some((seq, at)) if s.queue.last_queued_at().is_none_or(|queued_at| at >= queued_at) => {
            cancel_steer(s, seq, text);
        }
        _ => s.queue.remove_text(text),
    }
}

fn cancel_steer(s: &Session<'_>, seq: u64, text: &str) -> bool {
    let cancelled = s.ctrl_c_state.cancel_pending_steer(seq, text);
    if cancelled {
        s.ctrl_c_state.publish_merged_queued_inputs(&s.handle);
    }
    cancelled
}
