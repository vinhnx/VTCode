//! Transient overlay entry: routing requests to overlays and surfaces.

use super::*;

impl AppSession {
    pub(crate) fn show_transient(&mut self, request: TransientRequest) {
        self.core.clear_inline_prompt_suggestion();
        match request {
            TransientRequest::Modal(request) => {
                // Text without an input field has no caller waiting for a typed
                // response. Keep it queued behind an overlay that does, so it
                // cannot replace a blocking prompt and strand that caller.
                let waits_its_turn =
                    request.is_help_modal || (request.secure_prompt.is_none() && self.core.overlay_awaits_answer());
                let overlay = crate::tui::core_tui::types::OverlayRequest::Modal(request.into());
                if waits_its_turn {
                    self.core.show_overlay(overlay);
                } else {
                    self.core.show_blocking_overlay(overlay);
                }
                self.show_transient_surface(TransientSurface::FloatingOverlay);
            }
            TransientRequest::List(request) => {
                self.core
                    .show_blocking_overlay(crate::tui::core_tui::types::OverlayRequest::List(request.into()));
                self.show_transient_surface(TransientSurface::FloatingOverlay);
            }
            TransientRequest::Wizard(request) => {
                self.core
                    .show_blocking_overlay(crate::tui::core_tui::types::OverlayRequest::Wizard(request.into()));
                self.show_transient_surface(TransientSurface::FloatingOverlay);
            }
            TransientRequest::Diff(request) => {
                self.show_diff_overlay(request);
            }
            TransientRequest::FilePalette(request) => {
                self.load_file_palette(request.dir_lister, request.workspace);
                match request.visible {
                    Some(true) => {
                        self.ensure_inline_lists_visible_for_trigger();
                        self.file_palette_active = true;
                        self.show_transient_surface(TransientSurface::FilePalette);
                    }
                    Some(false) => {
                        self.close_file_palette();
                    }
                    None => {}
                }
            }
            TransientRequest::AgentPalette(request) => {
                self.load_agent_palette(request.agents);
                match request.visible {
                    Some(true) => {
                        self.ensure_inline_lists_visible_for_trigger();
                        self.agent_palette_active = true;
                        self.show_transient_surface(TransientSurface::AgentPalette);
                    }
                    Some(false) => {
                        self.close_agent_palette();
                    }
                    None => {}
                }
            }
            TransientRequest::HistoryPicker => {
                events::open_history_picker(self);
            }
            TransientRequest::SlashPalette => {
                self.ensure_inline_lists_visible_for_trigger();
                self.show_transient_surface(TransientSurface::SlashPalette);
            }
            TransientRequest::TaskPanel(TaskPanelTransientRequest { lines, statuses, current, visible, metadata }) => {
                // Visibility-only requests (show/hide) must not mutate panel body,
                // metadata, or terminal-title progress. Content updates own those
                // fields; typed metadata is the authoritative progress source.
                if visible.is_none() {
                    // Parallel statuses must align 1:1 with lines; mismatched
                    // legacy payloads fall back to the uniform base style.
                    let aligned = statuses.len() == lines.len();
                    self.task_panel_statuses = if aligned { statuses } else { Vec::new() };
                    self.task_panel_current =
                        (aligned.then_some(current).flatten()).filter(|index| *index < lines.len());
                    self.task_panel_lines = lines;
                    self.core.mark_task_panel_content_dirty();
                    match metadata {
                        Some(metadata) => {
                            let percent = if metadata.total == 0 {
                                None
                            } else {
                                let completed = metadata.completed.min(metadata.total) as u64;
                                let total = metadata.total as u64;
                                let percent = completed.saturating_mul(100) / total.max(1);
                                Some(u8::try_from(percent.min(100)).unwrap_or(100))
                            };
                            self.core
                                .program_status
                                .apply(vtcode_commons::program_status::ProgramStatusUpdate::Progress { percent });
                            self.task_panel_metadata = Some(metadata);
                        }
                        None => {
                            // Content updates without typed metadata (session
                            // clear) must not leave stale title/progress on the
                            // panel header or terminal title.
                            self.task_panel_metadata = None;
                            self.core
                                .program_status
                                .apply(vtcode_commons::program_status::ProgramStatusUpdate::Progress { percent: None });
                        }
                    }
                }
                if let Some(visible) = visible {
                    let suppressed = visible && !self.core.appearance.should_show_task_panel();
                    if !suppressed {
                        self.set_task_panel_visible(visible);
                    }
                    // When suppressed, the lines are retained so the manual
                    // `toggle_task_panel` keybinding can reveal them later.
                } else {
                    self.core.mark_dirty();
                }
            }
            TransientRequest::ToggleGoalPanel => self.toggle_goal_panel(),
            TransientRequest::LocalAgents(LocalAgentsTransientRequest { visible }) => {
                if let Some(visible) = visible {
                    if visible {
                        self.ensure_inline_lists_visible_for_trigger();
                        self.open_local_agents_drawer(false);
                    } else if !self.background_viewer_visible() {
                        // Only the user closes a transcript they are reading.
                        self.close_local_agents_drawer(true);
                    }
                } else {
                    self.core.mark_dirty();
                }
            }
        }
        self.core.mark_dirty();
    }
}
