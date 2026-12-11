use anyhow::Result;

use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use super::action::InlineLoopAction;
use super::queue::InlineQueueState;
use crate::agent::runloop::unified::state::CtrlCState;
use vtcode_core::hooks::SessionEndReason;

#[derive(Clone, Copy)]
pub(crate) struct InlineInterruptCoordinator<'a> {
    state: &'a CtrlCState,
}

impl<'a> InlineInterruptCoordinator<'a> {
    pub(crate) fn new(state: &'a CtrlCState) -> Self {
        Self { state }
    }

    pub(crate) fn reset_after_user_action(self, notice_displayed: &mut bool) {
        if !self.state.is_cancel_requested() && !self.state.is_cancel_handled() {
            *notice_displayed = false;
        }
    }

    pub(crate) fn reset_after_submission(self, notice_displayed: &mut bool) {
        self.state.reset_handled_cancel();
        *notice_displayed = false;
    }

    pub(crate) fn ensure_notice_displayed(
        self,
        notice_displayed: &mut bool,
        renderer: &mut AnsiRenderer,
        handle: &InlineHandle,
        queue: &mut InlineQueueState<'_>,
    ) -> Result<bool> {
        if self.state.is_cancel_requested() {
            if !*notice_displayed {
                self.display_notice(renderer, handle, queue)?;
                *notice_displayed = true;
                return Ok(true);
            }
        } else if self.state.is_cancel_handled() && !*notice_displayed && !queue.is_empty() {
            // The stop was already consumed by the turn it cancelled
            // (phase `ExitArmed`), so the requested-case notice above can
            // never fire for it. Speak now: this is the only signal that
            // the preserved queue is paused rather than dismissed, and
            // without it the queue used to vanish from the overlay and
            // auto-run anyway.
            self.display_notice(renderer, handle, queue)?;
            *notice_displayed = true;
            return Ok(true);
        } else if !self.state.is_cancel_handled() {
            *notice_displayed = false;
        }

        Ok(false)
    }

    pub(crate) fn action_for_interrupt(self) -> InlineLoopAction {
        if self.state.is_exit_requested() {
            InlineLoopAction::Exit(SessionEndReason::Exit)
        } else {
            InlineLoopAction::Continue
        }
    }

    pub(crate) fn display_notice(
        self,
        renderer: &mut AnsiRenderer,
        handle: &InlineHandle,
        queue: &mut InlineQueueState<'_>,
    ) -> Result<()> {
        renderer.line_if_not_empty(MessageStyle::Output)?;
        let preserved = queue.preserve_on_interrupt();
        if preserved > 0 {
            renderer.line(
                MessageStyle::Info,
                &format!(
                    "Interrupt received. Stopping task... Preserved {preserved} queued message(s) — paused. \
                     Submit a new message or press Ctrl+Enter to resume."
                ),
            )?;
        } else {
            renderer.line(MessageStyle::Info, "Interrupt received. Stopping task...")?;
        }
        handle.set_placeholder(Some(vtcode_config::constants::ui::CHAT_INPUT_PLACEHOLDER_INTERRUPTED.to_owned()));
        Ok(())
    }
}
