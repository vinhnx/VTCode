use super::*;

use super::super::types::{ListOverlayRequest, ModalOverlayRequest, WizardOverlayRequest};
use super::modal::{ModalListState, ModalSearchState};

impl Session {
    /// Show a simple modal dialog
    #[cfg(test)]
    pub(crate) fn show_modal(
        &mut self,
        title: String,
        lines: Vec<String>,
        secure_prompt: Option<super::super::types::SecurePromptConfig>,
    ) {
        self.show_overlay(ModalOverlayRequest { title, lines, secure_prompt, is_help_modal: false });
    }

    /// Show a text modal, or queue it behind the overlay that is open.
    pub(crate) fn show_overlay(&mut self, request: ModalOverlayRequest) {
        if self.has_active_overlay() {
            self.overlay_queue.push_back(request);
            self.mark_dirty();
            return;
        }
        self.activate_overlay(OverlayRequest::Modal(request));
    }

    /// Show an overlay that owns the input surface and whose caller blocks
    /// waiting for a typed response (permissions, HITL questions, plan
    /// approval). Such a prompt must be the *visible* overlay: queueing it
    /// behind an already-active modal leaves the runtime waiting for input no
    /// visible UI can produce, so the session hangs behind a stale modal.
    ///
    /// Only the stale *active* overlay is replaced. Queued overlays keep their
    /// own blocked callers and are preserved: dropping them would strand those
    /// callers in the same way.
    pub(crate) fn show_blocking_overlay(&mut self, request: OverlayRequest) {
        let _ = self.detach_active_overlay();
        self.activate_overlay(request);
    }

    pub(crate) fn has_active_overlay(&self) -> bool {
        self.active_overlay.is_some()
    }

    /// Whether the active overlay offers a choice or a field, not only text.
    pub(crate) fn overlay_awaits_answer(&self) -> bool {
        match &self.active_overlay {
            Some(ActiveOverlay::Modal(modal)) => modal.list.is_some() || modal.secure_prompt.is_some(),
            Some(ActiveOverlay::Wizard(_)) => true,
            None => false,
        }
    }

    pub(crate) fn modal_state(&self) -> Option<&ModalState> {
        self.active_overlay.as_ref().and_then(ActiveOverlay::as_modal)
    }

    pub(crate) fn modal_state_mut(&mut self) -> Option<&mut ModalState> {
        self.active_overlay.as_mut().and_then(ActiveOverlay::as_modal_mut)
    }

    pub(crate) fn wizard_overlay(&self) -> Option<&WizardModalState> {
        self.active_overlay.as_ref().and_then(ActiveOverlay::as_wizard)
    }

    pub(crate) fn wizard_overlay_mut(&mut self) -> Option<&mut WizardModalState> {
        self.active_overlay.as_mut().and_then(ActiveOverlay::as_wizard_mut)
    }

    fn activate_overlay(&mut self, request: OverlayRequest) {
        match request {
            OverlayRequest::Modal(request) => {
                self.activate_modal_overlay(request);
            }
            OverlayRequest::List(request) => self.activate_list_overlay(request),
            OverlayRequest::Wizard(request) => {
                self.activate_wizard_overlay(request);
            }
        }
        if self.overlay_awaits_answer() {
            self.cta.prompt_shown();
        }
    }

    /// Detach the active overlay and restore input state without activating a
    /// queued successor. Shared by `close_overlay` and `show_blocking_overlay`,
    /// which must replace the visible overlay without consuming the queue.
    fn detach_active_overlay(&mut self) -> Option<ActiveOverlay> {
        let state = self.active_overlay.take()?;
        self.areas.clear_modal_areas();
        self.modal_link_targets.clear();
        self.input_enabled = state.restore_input() && !self.activity_state.is_busy();
        self.cursor_visible = state.restore_cursor() && !self.activity_state.is_busy();
        Some(state)
    }

    pub(crate) fn close_overlay(&mut self) {
        if self.detach_active_overlay().is_none() {
            return;
        }

        if let Some(next_request) = self.overlay_queue.pop_front() {
            self.activate_overlay(OverlayRequest::Modal(next_request));
            return;
        }

        self.mark_dirty();
    }

    fn activate_modal_overlay(&mut self, request: ModalOverlayRequest) {
        let state = ModalState {
            title: request.title,
            lines: request.lines,
            footer_hint: None,
            hotkeys: Vec::new(),
            list: None,
            search: None,
            secure_prompt: request.secure_prompt,
            is_help_modal: request.is_help_modal,
            help_scroll: 0,
            restore_input: true,
            restore_cursor: true,
            status: None,
        };
        if state.secure_prompt.is_none() {
            self.input_enabled = false;
        }
        self.cursor_visible = false;
        self.active_overlay = Some(ActiveOverlay::Modal(Box::new(state)));
        self.mark_dirty();
    }

    fn activate_list_overlay(&mut self, request: ListOverlayRequest) {
        let mut list_state = ModalListState::new(request.items, request.selected.clone());
        let search_state = request.search.map(ModalSearchState::from);
        if let Some(search) = &search_state {
            list_state.apply_search_with_preference(&search.query, request.selected, search.fuzzy);
        }
        let state = ModalState {
            title: request.title,
            lines: request.lines,
            footer_hint: request.footer_hint,
            hotkeys: request.hotkeys,
            list: Some(list_state),
            search: search_state,
            secure_prompt: None,
            restore_input: true,
            restore_cursor: true,
            is_help_modal: false,
            help_scroll: 0,
            status: request.status,
        };
        self.input_enabled = false;
        self.cursor_visible = false;
        self.active_overlay = Some(ActiveOverlay::Modal(Box::new(state)));
        self.mark_dirty();
    }

    fn activate_wizard_overlay(&mut self, request: WizardOverlayRequest) {
        let mut wizard =
            WizardModalState::new(request.title, request.steps, request.current_step, request.search, request.mode);
        wizard.queued_hint = Self::queued_hint_line(&self.queued_inputs);
        self.active_overlay = Some(ActiveOverlay::Wizard(Box::new(wizard)));
        self.input_enabled = false;
        self.cursor_visible = false;
        self.mark_dirty();
    }
}
