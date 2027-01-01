//! Confirmation dialog state: the full-access consent modal, the
//! bundled-skills consent card, the running-switch confirmation, and the new
//! sidebar-section draft, each with the focus handle its dialog traps. The
//! armed running switch stays on the root view: every `running = false` writer
//! must drain or drop it.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::quit_confirm::{QuitAssessmentPending, QuitConfirmState};
use super::*;

/// Retained per-view state owned by `DesktopView` as `confirm_dialogs`; field
/// doc comments carry the invariants.
pub(crate) struct ConfirmDialogsState {
    /// Pending full-access consent (requested options plus the checkbox
    /// acknowledgement); `None` while closed.
    pub(super) full_access_confirm: Option<FullAccessConfirmState>,
    pub(super) full_access_focus: FocusHandle,
    /// The bundled-skills consent card is showing.
    pub(super) skills_consent_open: bool,
    /// The card already opened this launch; dismissing without answering asks
    /// again next launch, not on the next configuration snapshot.
    pub(super) skills_consent_seen: bool,
    pub(super) skills_consent_focus: FocusHandle,
    /// Session change requested during a running turn, awaiting confirmation.
    pub(super) running_confirm: Option<RunningSwitch>,
    pub(super) running_confirm_focus: FocusHandle,
    /// Application-quit confirmation awaiting the user's choice.
    pub(super) quit_confirm: Option<QuitConfirmState>,
    pub(super) quit_confirm_focus: FocusHandle,
    /// Quit whose backend assessment is still in flight; coalesces
    /// repeated quit requests onto the one pending read.
    pub(super) quit_assessment_pending: Option<QuitAssessmentPending>,
    /// New sidebar section draft: name plus one of the existing filters.
    pub(super) custom_section_dialog: Option<CustomSectionDraft>,
    pub(super) custom_section_focus: FocusHandle,
    pub(super) custom_section_return_focus: Option<FocusHandle>,
}

impl ConfirmDialogsState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            full_access_confirm: None,
            full_access_focus: cx.focus_handle(),
            skills_consent_open: false,
            skills_consent_seen: false,
            skills_consent_focus: cx.focus_handle(),
            running_confirm: None,
            running_confirm_focus: cx.focus_handle(),
            quit_confirm: None,
            quit_confirm_focus: cx.focus_handle(),
            quit_assessment_pending: None,
            custom_section_dialog: None,
            custom_section_focus: cx.focus_handle(),
            custom_section_return_focus: None,
        }
    }
}
