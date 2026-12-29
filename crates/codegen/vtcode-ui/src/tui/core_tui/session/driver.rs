use tokio::sync::mpsc::{Receiver, UnboundedSender};

use crate::tui::core_tui::log::LogEntry;
use crate::tui::core_tui::runner::TuiSessionDriver;
use crate::tui::core_tui::types::EventCallbackRef;
use crate::tui::core_tui::types::{InlineCommand, InlineEvent};
use crate::tui::options::FullscreenInteractionSettings;

use super::Session;

impl TuiSessionDriver for Session {
    type Command = InlineCommand;
    type Event = InlineEvent;

    fn handle_command(&mut self, command: Self::Command) {
        self.handle_command(command);
    }

    fn handle_event(
        &mut self,
        event: crossterm::event::Event,
        events: &UnboundedSender<Self::Event>,
        callback: Option<EventCallbackRef<'_, Self::Event>>,
    ) {
        self.handle_event(event, events, callback);
    }

    fn handle_tick(&mut self) {
        self.handle_tick();
    }

    fn needs_animation_tick(&self) -> bool {
        self.needs_animation_tick()
    }

    fn render(&mut self, frame: &mut ratatui::Frame<'_>) {
        self.render(frame);
    }

    fn take_redraw(&mut self) -> bool {
        self.take_redraw()
    }

    fn is_terminal_visible(&self) -> bool {
        self.is_terminal_visible()
    }

    fn use_steady_cursor(&self) -> bool {
        self.use_steady_cursor()
    }

    fn is_hovering_link(&self) -> bool {
        self.is_hovering_link()
    }

    fn is_selecting_text(&self) -> bool {
        self.is_selecting_text()
    }

    fn should_exit(&self) -> bool {
        self.should_exit()
    }

    fn request_exit(&mut self) {
        self.request_exit();
    }

    fn mark_dirty(&mut self) {
        self.mark_dirty();
    }

    fn update_terminal_title(&mut self) {
        self.update_terminal_title();
    }

    fn attach_program_status_terminal(&mut self) {
        self.program_status.attach_terminal();
    }

    fn flush_program_status(&mut self) {
        self.program_status.flush();
    }

    fn shutdown_program_status(&mut self) {
        self.program_status.shutdown();
    }

    fn attach_program_resume_terminal(&mut self) {
        self.program_resume.attach_terminal();
    }

    fn flush_program_resume(&mut self) {
        self.program_resume.flush();
    }

    fn reannounce_program_resume(&mut self) {
        self.program_resume.reannounce();
    }

    fn forget_terminal_title(&mut self) {
        self.forget_terminal_title();
    }

    fn clear_terminal_title(&mut self) {
        self.clear_terminal_title();
    }

    fn is_running_activity(&self) -> bool {
        self.is_running_activity()
    }

    fn has_status_spinner(&self) -> bool {
        self.has_status_spinner()
    }

    fn thinking_spinner_active(&self) -> bool {
        self.thinking_spinner.is_active
    }

    fn has_active_navigation_ui(&self) -> bool {
        self.has_active_overlay()
    }

    fn apply_coalesced_scroll(&mut self, line_delta: i32) {
        self.apply_coalesced_scroll(line_delta);
    }

    fn set_show_logs(&mut self, show: bool) {
        self.show_logs = show;
    }

    fn set_active_pty_sessions(&mut self, sessions: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>) {
        self.active_pty_sessions = sessions;
    }

    fn set_workspace_root(&mut self, root: Option<std::path::PathBuf>) {
        self.set_workspace_root(root);
    }

    fn set_log_receiver(&mut self, receiver: Receiver<LogEntry>) {
        self.set_log_receiver(receiver);
    }

    fn set_fullscreen_active(&mut self, active: bool) {
        self.set_fullscreen_active(active);
    }

    fn set_fullscreen_interaction(&mut self, config: FullscreenInteractionSettings) {
        self.set_fullscreen_interaction(config);
    }

    fn set_preview_callback(&mut self, _callback: Option<crate::tui::core_tui::types::PreviewCallback>) {
        // Core session does not use preview callbacks; only AppSession does.
    }
}
