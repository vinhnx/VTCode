//! Interaction panel state: the pending service request, choice/answer staging, wizard step, and panel focus/scroll geometry.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `interaction_panel`; field
/// doc comments carry the invariants.
pub(crate) struct InteractionPanelState {
    pub(super) interaction: Option<InteractionRequest>,
    pub(super) interaction_focus: FocusHandle,
    /// Scroll region for the interaction body: long choice lists and plan
    /// proposals scroll inside a capped panel instead of stretching the
    /// composer (header and decision row stay pinned).
    pub(super) interaction_scroll: ScrollHandle,
    /// Window-space bounds of each rendered interaction choice row, captured
    /// at paint each frame and indexed by `visible_choices` position. Keyboard
    /// Up/Down reads them to keep the highlighted row inside the capped scroll
    /// region (`DesktopView::reveal_interaction_choice`): Confirm submits the
    /// highlight, so an off-screen highlight would commit an unseen choice.
    pub(super) interaction_choice_bounds: Rc<RefCell<Vec<Option<gpui_kit::Bounds<Pixels>>>>>,
    pub(super) pending_interaction_response: Option<String>,
    /// A plan-edit hotkey is in flight: the service owns the editor and will
    /// re-show the approval, so the panel stays locked on the editing copy
    /// until the follow-up request arrives.
    pub(super) interaction_edit_pending: bool,
    pub(super) interaction_choice_ids: Vec<Option<String>>,
    pub(super) interaction_choice_groups: Vec<Vec<String>>,
    pub(super) interaction_answer_texts: Vec<Option<String>>,
    pub(super) interaction_step_index: usize,
    /// Mouse selection for immediate (non-wizard) choice panels. `None` means
    /// the service default (selected row, else first row). Clicking a card
    /// moves this; digits still commit immediately and Confirm submits it.
    pub(super) interaction_immediate_choice_id: Option<String>,
    /// The answer typed before the thread was parked. The answer field is
    /// shared, so it is filled again when the thread returns.
    pub(super) parked_answer: Option<String>,
}

impl InteractionPanelState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            interaction: None,
            interaction_focus: cx.focus_handle(),
            interaction_scroll: ScrollHandle::new(),
            interaction_choice_bounds: Default::default(),
            pending_interaction_response: None,
            interaction_edit_pending: false,
            interaction_choice_ids: Vec::new(),
            interaction_choice_groups: Vec::new(),
            interaction_answer_texts: Vec::new(),
            interaction_step_index: 0,
            interaction_immediate_choice_id: None,
            parked_answer: None,
        }
    }
}
