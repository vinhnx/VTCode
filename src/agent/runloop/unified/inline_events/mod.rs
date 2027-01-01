//! What the user does while no turn runs: [`poll_input`] waits for the next
//! input event, handles it, and says what the interaction loop does next.

mod driver;
mod events;
mod evidence;
pub(crate) mod exec_session_actions;
pub(crate) mod harness;
mod modal;
mod queue;
mod steer;
#[cfg(test)]
mod tests;

use vtcode_ui::tui::app::SubmittedInput;

use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;

pub(crate) use driver::poll_input;
pub(crate) use events::interjected_event;
pub(crate) use evidence::{EVIDENCE_LINK_PREFIX, review_evidence};
pub(crate) use queue::InputQueue;

/// What the interaction loop does after an input event.
#[derive(Debug)]
pub(crate) enum InlineLoopAction {
    /// Nothing to run. Idle work may go ahead.
    Continue,
    /// Composer input. It may be a slash command or a picker answer.
    Submit(SubmittedInput),
    /// A prompt, even when it starts with a slash.
    SubmitPrompt(SubmittedInput),
    Outcome(InteractionOutcome),
}
