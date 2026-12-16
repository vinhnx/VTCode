//! Driver-side quit resolution, split from `driver` for the src
//! file-length budget: the confirmation decision needs the live
//! session, which only the poll loop owns.

use std::sync::Arc;

use anyhow::Result;
use tokio::sync::Notify;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineHandle, InlineSession};

use super::{InlineInterruptCoordinator, InlineLoopAction};
use crate::agent::runloop::unified::quit_guard::{QuitAssessment, QuitDecision, run_quit_guard};
use crate::agent::runloop::unified::state::CtrlCState;

/// Resolve one ordinary quit intent with the live session. Quit prints
/// the check mark and exits; Stay preserves queue and background work.
pub(super) async fn resolve_confirm_quit(
    handle: &InlineHandle,
    session: &mut InlineSession,
    renderer: &mut AnsiRenderer,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    assessment: QuitAssessment,
) -> Result<InlineLoopAction> {
    match run_quit_guard(handle, session, renderer, ctrl_c_state, ctrl_c_notify, assessment).await? {
        QuitDecision::Quit => {
            renderer.line(MessageStyle::Info, "✓")?;
            Ok(InlineLoopAction::Exit(vtcode_core::hooks::SessionEndReason::Exit))
        }
        QuitDecision::Stay => Ok(InlineLoopAction::Continue),
    }
}

/// Map a committed-latch interrupt to the loop's exit action. Only
/// the terminal latch exits here; pending quit intents resolve through
/// [`resolve_confirm_quit`] instead.
pub(super) fn committed_exit_action(interrupts: InlineInterruptCoordinator<'_>) -> Option<InlineLoopAction> {
    match interrupts.action_for_interrupt() {
        InlineLoopAction::Exit(reason) => Some(InlineLoopAction::Exit(reason)),
        InlineLoopAction::ConfirmQuit(_) => None,
        InlineLoopAction::Continue => None,
        InlineLoopAction::Submit(_) => None,
        InlineLoopAction::SubmitPrompt(_) => None,
        InlineLoopAction::SubmitQueued(_) => None,
        InlineLoopAction::CyclePrimaryAgent => None,
        InlineLoopAction::CyclePrimaryAgentPrevious => None,
        InlineLoopAction::SelectPrimaryAgent { .. } => None,
        InlineLoopAction::RequestInlinePromptSuggestion(_) => None,
        InlineLoopAction::OpenToolOutputInEditor(_) => None,
        InlineLoopAction::OpenToolOutputScrollback(_) => None,
        InlineLoopAction::ResumeSession(_) => None,
        InlineLoopAction::ForkSession { .. } => None,
        InlineLoopAction::PlanApproved { .. } => None,
        InlineLoopAction::PlanEditRequested => None,
        InlineLoopAction::LaunchEditorWithDraft { .. } => None,
        InlineLoopAction::DiffApproved => None,
        InlineLoopAction::DiffRejected => None,
    }
}
