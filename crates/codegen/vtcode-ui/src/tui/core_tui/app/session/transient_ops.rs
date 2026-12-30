//! Transient overlay lifecycle: showing modals/drawers, closing, and
//! focus hand-off between surfaces.

use super::*;

impl AppSession {
    /// Show the grouped keyboard help modal.
    ///
    /// The help flag travels on the request so a queued help modal still
    /// renders as help when it activates instead of clobbering the overlay
    /// that is currently visible.
    pub(crate) fn show_help_modal(&mut self) {
        self.show_transient(TransientRequest::Modal(crate::tui::core_tui::app::types::ModalOverlayRequest {
            title: "Keyboard Shortcuts".to_string(),
            lines: Vec::new(),
            secure_prompt: None,
            is_help_modal: true,
        }));
    }

    pub(crate) fn should_auto_open_local_agents(&self) -> bool {
        if self.has_active_overlay() {
            return false;
        }

        matches!(
            self.visible_transient_surface(),
            None | Some(TransientSurface::TaskPanel | TransientSurface::GoalPanel | TransientSurface::LocalAgents)
        )
    }

    pub(crate) fn close_transient(&mut self) {
        match self.visible_transient_surface() {
            Some(TransientSurface::FloatingOverlay) => self.close_overlay(),
            Some(TransientSurface::DiffPreview) => self.close_diff_overlay(),
            Some(TransientSurface::ToolOutputViewer) => self.close_tool_output_viewer(),
            // The task, goal, and queue panels are persistent.
            Some(TransientSurface::TaskPanel | TransientSurface::GoalPanel | TransientSurface::QueuePanel) => {}
            // Only the user closes an open background viewer. Hosts send this
            // close for a prompt they showed, which the UI usually closed
            // already as it was answered; the viewer beneath must survive it.
            Some(TransientSurface::LocalAgents) if self.background_viewer_visible() => {}
            Some(TransientSurface::HistoryPicker) => self.close_history_picker(),
            Some(TransientSurface::AgentPalette) => self.close_agent_palette(),
            Some(TransientSurface::FilePalette) => self.close_file_palette(),
            Some(TransientSurface::SlashPalette) => slash::clear_slash_suggestions(self),
            Some(TransientSurface::LocalAgents) => {
                self.close_local_agents_drawer(true);
            }
            None => {}
        }
    }

    pub(crate) fn open_local_agents_drawer(&mut self, auto_opened: bool) {
        // A new agent does not make a panel the user opened close by itself.
        self.local_agents_auto_opened = auto_opened && (!self.local_agents_visible() || self.local_agents_auto_opened);
        self.set_local_agents_focus(!auto_opened || (self.local_agents_visible() && self.local_agents_focused()));
        self.show_transient_surface(TransientSurface::LocalAgents);
    }

    /// Close the panel, and with it an open viewer. A caller that can emit
    /// events passes on the returned one, which stops the host's stream.
    pub(crate) fn close_local_agents_drawer(&mut self, clear_auto_opened: bool) -> Option<InlineEvent> {
        if clear_auto_opened {
            self.local_agents_auto_opened = false;
        }
        let stop_stream = self.close_background_viewer();
        self.local_agents_state.withdraw_stop_question();
        self.close_transient_surface(TransientSurface::LocalAgents);
        stop_stream
    }

    pub(crate) fn sync_transient_focus(&mut self) {
        if self.core.activity_state.is_busy() {
            self.core.set_input_enabled(false);
            self.core.set_cursor_visible(false);
            return;
        }
        let Some(surface) = self.visible_transient_surface() else {
            self.core.set_input_enabled(true);
            self.core.set_cursor_visible(true);
            return;
        };

        let policy = if surface == TransientSurface::LocalAgents && !self.local_agents_focused() {
            TransientFocusPolicy::SharedInput
        } else {
            surface.focus_policy()
        };
        match policy {
            TransientFocusPolicy::Modal | TransientFocusPolicy::CapturedInput => {
                self.core.set_input_enabled(false);
                self.core.set_cursor_visible(false);
            }
            TransientFocusPolicy::SharedInput | TransientFocusPolicy::Passive => {
                self.core.set_input_enabled(true);
                self.core.set_cursor_visible(true);
            }
        }
    }
}
