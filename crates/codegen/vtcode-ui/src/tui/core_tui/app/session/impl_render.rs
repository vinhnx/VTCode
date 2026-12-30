use super::layout::{BottomPanelKind, resolve_bottom_panel_spec, split_input_and_bottom_panel_area};
use super::queue_panel::render_queue_panel;
use super::task_panel;
use super::*;
use crate::tui::core_tui::app::session::transient::TransientSurface;
use crate::tui::core_tui::session::action::Action;
use crate::tui::core_tui::session::cta::CtaCommand;
use crate::tui::core_tui::session::render as core_render;
use crate::tui::core_tui::session::{inline_list, list_panel, message_renderer};

impl Session {
    #[cfg_attr(feature = "profiling", hotpath::measure)]
    pub fn render(&mut self, frame: &mut Frame<'_>) {
        self.core.cta.set_enabled(self.core.fullscreen.interaction.mouse_capture);
        let Some(viewport) = self.core.begin_frame(frame) else {
            return;
        };
        self.review_viewport = viewport;
        let mut metrics = self.core.measure_frame(viewport);
        // The slash palette renders its own focused search field with a visible
        // cursor. Keeping the base input rendered alongside it produces a double
        // input + double cursor, so hand the full input region to the panel and
        // suppress the base input (and its status line) while it is open.
        let panel_captures_input = self.inline_lists_visible()
            && matches!(self.visible_bottom_docked_surface(), Some(TransientSurface::SlashPalette));
        let panel = resolve_bottom_panel_spec(
            self,
            viewport,
            metrics.header_height,
            if panel_captures_input {
                0
            } else {
                metrics.input_core_height
            },
        );
        if panel_captures_input {
            metrics.input_core_height = 0;
        }
        let layout = self.core.build_frame_layout(viewport, metrics, panel.height);
        self.core.set_modal_list_area(None);
        let modal_area = self
            .has_active_overlay()
            .then(|| core_render::floating_modal_area(layout.viewport));
        let transcript_area = modal_area
            .map_or(layout.main_area, |modal_area| core_render::clip_transcript_area(layout.main_area, modal_area));
        let (input_area, bottom_panel_area) = if matches!(panel.kind, BottomPanelKind::SlashPalette) {
            (
                Rect::new(layout.input_area.x, layout.input_area.y, layout.input_area.width, 0),
                Some(layout.input_area),
            )
        } else {
            split_input_and_bottom_panel_area(layout.input_area, panel.height)
        };
        self.core.set_bottom_panel_area(bottom_panel_area);
        self.core.render_base_frame(frame, &layout, transcript_area);
        self.register_transcript_ctas();
        if self.background_viewer_visible() {
            self.core.cta.occlude(layout.main_area);
            self.render_background_viewer(frame, layout.main_area);
        }
        let input_area = self.core.render_composer_stack(frame, input_area);
        self.core.render_input(frame, input_area);
        if let Some(panel_area) = bottom_panel_area {
            match panel.kind {
                BottomPanelKind::AgentPalette => {
                    render::render_agent_palette(self, frame, panel_area);
                }
                BottomPanelKind::FilePalette => {
                    render::render_file_palette(self, frame, panel_area);
                }
                BottomPanelKind::HistoryPicker => {
                    render::render_history_picker(self, frame, panel_area);
                }
                BottomPanelKind::SlashPalette => {
                    slash::render_slash_palette(self, frame, panel_area);
                }
                BottomPanelKind::TaskPanel => {
                    render_task_panel(self, frame, panel_area);
                }
                BottomPanelKind::GoalPanel => {
                    render_goal_panel(self, frame, panel_area);
                }
                BottomPanelKind::QueuePanel => {
                    render_queue_panel(self, frame, panel_area);
                }
                BottomPanelKind::LocalAgents => {
                    render::render_local_agents(self, frame, panel_area);
                }
                BottomPanelKind::None => {
                    frame.render_widget(Clear, panel_area);
                }
            }
        }

        if let Some(modal_area) = modal_area {
            core_render::render_modal(self, frame, modal_area);
        }

        if self.diff_preview_state().is_some() {
            self.core.cta.occlude(layout.viewport);
            diff_preview::render_diff_preview(self, frame, layout.viewport);
        }
        if let Some(mut state) = self.tool_output_viewer_state.take() {
            let width = tool_output_viewer::viewer_content_width(layout.viewport);
            let height = tool_output_viewer::viewer_content_height(self, &state, layout.viewport);
            state.refresh(self, width, height);
            state.advance_measuring(self);
            self.core.cta.occlude(layout.viewport);
            tool_output_viewer::render_tool_output_viewer(self, frame, layout.viewport, &mut state);
            self.tool_output_viewer_state = Some(state);
        }
        if self.diff_preview_state().is_some()
            || self.tool_output_viewer_state().is_some()
            || self.background_viewer_visible()
        {
            self.core.clear_sticky_prompt_target();
            self.core.occlude_progress_feedback(layout.viewport);
        }
        self.core.finalize_mouse_selection(frame, layout.viewport);
        self.core.observe_progress_feedback();
    }

    #[expect(
        dead_code,
        reason = "Intentional compatibility, platform, test, or API-shape suppression."
    )]
    fn render_message_spans(&self, index: usize) -> Vec<Span<'static>> {
        let Some(line) = self.core.lines.get(index) else {
            return vec![Span::raw(String::new())];
        };
        message_renderer::render_message_spans(
            line,
            &self.core.theme,
            &self.core.labels,
            |kind| self.core.prefix_text(kind),
            |line| self.core.prefix_style(line),
            |kind| self.core.text_fallback(kind),
        )
    }
}

fn render_task_panel(session: &mut Session, frame: &mut Frame<'_>, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let (panel_lines, panel_statuses, panel_current) = task_panel::aligned_body(
        &session.task_panel_lines,
        &session.task_panel_statuses,
        session.task_panel_current,
        session.task_panel_metadata.as_ref(),
    );
    let base = session.core.header_secondary_style();
    let row_styles: Vec<Style> = panel_lines
        .iter()
        .enumerate()
        .map(|(index, _)| match panel_statuses.get(index).copied() {
            Some(status) => task_panel::row_style(status, Some(index) == panel_current, base),
            None => base,
        })
        .collect();
    let rows = task_panel::styled_rows(panel_lines, &row_styles, base, area.width);
    let item_count = panel_lines.len();
    let (title, progress) = task_panel::header(session.task_panel_metadata.as_ref(), item_count);
    let hints = session
        .core
        .primary_binding_label(Action::ToggleTaskPanel)
        .map(|key| (format!("{key} hide"), CtaCommand::Action(Action::ToggleTaskPanel)))
        .into_iter()
        .collect();
    let panel = DockedRows {
        title,
        status: progress,
        hints,
        rows,
        selected: None,
        footer: None,
    };
    render_docked_rows(session, frame, area, panel);
}

/// The goal's details, laid out like the task panel.
fn render_goal_panel(session: &mut Session, frame: &mut Frame<'_>, area: Rect) {
    let Some(row) = session.core.goal_tracker().filter(|_| !area.is_empty()) else {
        return;
    };
    let rows = task_panel::rows(&row.panel, area.width, session.core.header_secondary_style());
    let status = std::iter::once(&row.status)
        .chain(&row.progress)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ");
    let hints = session
        .core
        .cta
        .is_enabled()
        .then(|| ("hide".to_string(), CtaCommand::ToggleGoalPanel))
        .into_iter()
        .collect();
    let panel = DockedRows {
        title: "Goal".to_string(),
        status,
        hints,
        rows,
        selected: None,
        footer: None,
    };
    render_docked_rows(session, frame, area, panel);
}

/// Content of a docked panel.
pub(super) struct DockedRows {
    pub(super) title: String,
    pub(super) status: String,
    /// Clickable hints after the status.
    pub(super) hints: Vec<(String, CtaCommand)>,
    pub(super) rows: Vec<(inline_list::InlineListRow, u16)>,
    pub(super) selected: Option<usize>,
    /// Key hints below the rows.
    pub(super) footer: Option<&'static str>,
}

/// Paint a docked panel. Returns the area of its rows and the index of the
/// first one shown there.
pub(super) fn render_docked_rows(
    session: &mut Session,
    frame: &mut Frame<'_>,
    area: Rect,
    panel: DockedRows,
) -> (Rect, usize) {
    let info = std::iter::once(panel.status.as_str())
        .chain(panel.hints.iter().map(|(hint, _)| hint.as_str()))
        .collect::<Vec<_>>()
        .join(" · ");
    let sections = list_panel::SharedListPanelSections {
        header: vec![Line::from(vec![Span::styled(
            panel.title,
            session.core.section_title_style(),
        )])],
        info: vec![Line::from(info.clone())],
        footer: panel.footer.map(Line::from).into_iter().collect(),
        ..Default::default()
    };
    let styles = list_panel::SharedListPanelStyles {
        base_style: session.core.styles.default_style(),
        text_style: session.core.styles.default_style(),
        divider_style: None,
        input_styles: list_panel::input_styles_from_theme(&session.core.theme),
        show_divider: false,
    };
    let mut model = list_panel::StaticRowsListPanelModel {
        rows: panel.rows,
        selected: panel.selected,
        offset: 0,
        visible_rows: area.height as usize,
    };
    let footer_area = list_panel::render_shared_list_panel(frame, area, sections, styles, &mut model);
    if area.height > 1 {
        let info_row = Rect::new(area.x, area.y + 1, area.width, 1);
        for (hint, command) in &panel.hints {
            session.core.cta.register_text(info_row, &info, hint, *command);
        }
    }
    if let Some(footer) = panel.footer {
        session.core.cta.register_key_hints(footer_area, footer);
    }
    let list_top = area.y.saturating_add(2).min(area.bottom());
    let list_height = (area.bottom() - list_top).saturating_sub(footer_area.height);
    (Rect::new(area.x, list_top, area.width, list_height), model.offset)
}
