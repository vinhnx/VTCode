use std::sync::Arc;

use anyhow::Result;
use tokio::sync::Notify;

use vtcode_ui::tui::app::{
    InlineHandle, InlineListSearchConfig, InlineListSelection, InlineSession, TransientRequest, TransientSubmission,
    WizardModalMode, WizardOverlayRequest, WizardStep,
};

use super::overlay_prompt::{OverlayAttention, OverlayWaitOutcome, show_overlay_and_wait_with_attention};
use super::state::CtrlCState;

pub(crate) enum WizardModalOutcome {
    Submitted(Vec<InlineListSelection>),
    Cancelled { signal: Option<&'static str> },
}

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
pub(crate) async fn show_wizard_modal_and_wait(
    handle: &InlineHandle,
    session: &mut InlineSession,
    title: String,
    steps: Vec<WizardStep>,
    current_step: usize,
    search: Option<InlineListSearchConfig>,
    mode: WizardModalMode,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
) -> Result<WizardModalOutcome> {
    let outcome = show_overlay_and_wait_with_attention(
        handle,
        session,
        TransientRequest::Wizard(WizardOverlayRequest { title, steps, current_step, search, mode }),
        ctrl_c_state,
        ctrl_c_notify,
        OverlayAttention::Question,
        |submission| match submission {
            TransientSubmission::Wizard(selections) => Some(selections),
            _ => None,
        },
    )
    .await?;

    Ok(match outcome {
        OverlayWaitOutcome::Submitted(selections) => WizardModalOutcome::Submitted(selections),
        OverlayWaitOutcome::Cancelled | OverlayWaitOutcome::Deferred => WizardModalOutcome::Cancelled { signal: None },
        OverlayWaitOutcome::Interrupted => WizardModalOutcome::Cancelled { signal: Some("cancel") },
        OverlayWaitOutcome::Exit => WizardModalOutcome::Cancelled { signal: Some("exit") },
    })
}
