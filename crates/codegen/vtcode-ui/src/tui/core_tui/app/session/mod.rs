use std::collections::VecDeque;

pub(super) use ratatui::crossterm::event::{
    Event as CrosstermEvent, KeyCode, KeyEvent, KeyEventKind, MouseEvent, MouseEventKind,
};
pub(super) use ratatui::prelude::*;
pub(super) use ratatui::widgets::Clear;
pub(super) use tokio::sync::mpsc::UnboundedSender;

use crate::tui::config::constants::ui;
use crate::tui::core_tui::app::types::{
    CompactActivityMetadata, DiffOverlayRequest, DiffPreviewMode, DiffPreviewState, InlineCommand, InlineEvent,
    InlineMessageKind, InlineSegment, LocalAgentsTransientRequest, SlashCommandItem, TaskPanelMetadata,
    TaskPanelTransientRequest, ToolOutputId, TransientActivitySignal, TransientRequest,
};
use crate::tui::core_tui::runner::TuiSessionDriver;
use crate::tui::core_tui::session::Session as CoreSessionState;
use crate::tui::core_tui::session::action::BindingStore;
use crate::tui::core_tui::types::EventCallbackRef;
use vtcode_commons::ui_protocol::TaskItemStatus;

mod agent_palette;
mod background_viewer;
mod cta;
/// Diff preview overlay for file changes.
pub(crate) mod diff_preview;
pub(crate) mod events;
/// File palette for workspace file selection.
pub mod file_palette;
/// Command history picker state and rendering.
pub mod history_picker;
/// Command history picker state and rendering.
mod impl_events;
mod impl_render;
mod layout;
mod local_agents;
mod palette;
/// Session rendering logic and layout composition.
pub(crate) mod render;
/// Slash command detection and suggestion UI.
pub(crate) mod slash;
/// Slash command palette widget.
pub mod slash_palette;
mod task_panel;
#[path = "transcript_review/mod.rs"]
mod tool_output_viewer;
mod transient;
mod transient_ops;
mod transient_show;
use self::background_viewer::BackgroundViewerState;
use self::file_palette::FilePalette;
use self::history_picker::HistoryPickerState;
use self::local_agents::LocalAgentsState;
use self::slash_palette::SlashPalette;
use self::tool_output_viewer::{ReviewIndex, ToolOutputViewerState};
use self::transient::{TransientFocusPolicy, TransientHost, TransientSurface, TransientVisibilityChange};
use crate::tui::core_tui::style::theme_from_styles;
use crate::tui::options::FullscreenInteractionSettings;
use crate::tui::ui::theme;
use agent_palette::AgentPalette;
use std::sync::{Arc, atomic::AtomicUsize};

#[derive(Clone, Debug, Default)]
pub(crate) struct ToolOutputBlock {
    /// Session-local identifier used to keep a completed capture tied to its
    /// corresponding transcript entry while the overlay is refreshed.
    pub(crate) id: u64,
    /// Index of the summary line when the capture was recorded. The review
    /// layer uses this identity anchor without reverse-matching command text,
    /// which is ambiguous when the same command runs more than once.
    pub(crate) anchor_line: Option<usize>,
    /// Number of core transcript lines present when this capture was queued.
    /// PTY previews may use this boundary to find their already-rendered
    /// header without searching through earlier calls.
    pub(crate) anchor_search_start: usize,
    /// Original transcript position for a capture that has no identity anchor.
    /// `None` is retained for blocks constructed by older callers/tests, which
    /// are appended as genuine orphan content.
    pub(crate) recorded_at_line: Option<usize>,
    pub(crate) lines: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CompactActivityEntry {
    pub(crate) line_index: usize,
    pub(crate) metadata: CompactActivityMetadata,
}

/// Whether `segments` spell `text`, ignoring space around them.
fn segments_read(segments: &[InlineSegment], text: &str) -> bool {
    let mut characters = segments
        .iter()
        .flat_map(|segment| segment.text.chars())
        .skip_while(|character| character.is_whitespace());
    text.chars().all(|expected| characters.next() == Some(expected)) && characters.all(char::is_whitespace)
}

/// App-level session that layers VT Code features on top of the core session.
pub struct AppSession {
    pub(crate) core: CoreSessionState,
    agent_palette: Option<AgentPalette>,
    agent_palette_active: bool,
    file_palette: Option<FilePalette>,
    pub(crate) file_palette_active: bool,
    inline_lists_visible: bool,
    pub(crate) slash_palette: SlashPalette,
    pub(crate) history_picker_state: HistoryPickerState,
    local_agents_state: LocalAgentsState,
    local_agents_auto_opened: bool,
    /// A new delegated child arrived while another surface blocked the
    /// auto-open; open the panel once that surface closes.
    local_agents_auto_open_pending: bool,
    pub(crate) show_task_panel: bool,
    pub(crate) task_panel_lines: Vec<String>,
    pub(crate) task_panel_statuses: Vec<TaskItemStatus>,
    pub(crate) task_panel_current: Option<usize>,
    pub(crate) task_panel_metadata: Option<TaskPanelMetadata>,
    diff_preview_state: Option<DiffPreviewState>,
    tool_output_viewer_state: Option<ToolOutputViewerState>,
    /// Block heights of the last closed review, reused by the next open.
    closed_review_index: ReviewIndex,
    /// Viewport of the last frame, which is what the review covers.
    review_viewport: Rect,
    background_viewer: Option<BackgroundViewerState>,
    pub(crate) tool_output_blocks: Vec<ToolOutputBlock>,
    pub(crate) tool_output_revision: u64,
    pub(crate) compact_activity_entries: Vec<CompactActivityEntry>,
    /// Session id owning the trailing live PTY block, when it is a poll run.
    pty_live_owner: Option<String>,
    pub(crate) diff_review_anchors: Vec<vtcode_commons::ui_protocol::DiffReviewAnchor>,
    diff_overlay_queue: VecDeque<DiffOverlayRequest>,
    transient_host: TransientHost,
    transient_active_signal: Option<Arc<TransientActivitySignal>>,
    preview_callback: Option<crate::tui::core_tui::types::PreviewCallback>,
}

pub(super) type Session = AppSession;

mod commands;
mod overlays;
mod tool_output;

use commands::to_core_command;

impl AppSession {
    /// Create a new session with explicit log visibility, theme, and slash commands.
    pub(crate) fn new_with_logs(
        theme: crate::tui::core_tui::types::InlineTheme,
        placeholder: Option<String>,
        view_rows: u16,
        show_logs: bool,
        appearance: Option<crate::tui::core_tui::session::config::AppearanceConfig>,
        slash_commands: Vec<SlashCommandItem>,
        app_name: String,
    ) -> Self {
        let core = CoreSessionState::new_with_logs(theme, placeholder, view_rows, show_logs, appearance, app_name);

        Self {
            core,
            agent_palette: None,
            agent_palette_active: false,
            file_palette: None,
            file_palette_active: false,
            inline_lists_visible: true,
            slash_palette: SlashPalette::with_commands(slash_commands),
            history_picker_state: HistoryPickerState::new(),
            local_agents_state: LocalAgentsState::default(),
            local_agents_auto_opened: false,
            local_agents_auto_open_pending: false,
            show_task_panel: false,
            task_panel_lines: Vec::new(),
            task_panel_statuses: Vec::new(),
            task_panel_current: None,
            task_panel_metadata: None,
            diff_preview_state: None,
            tool_output_viewer_state: None,
            closed_review_index: ReviewIndex::default(),
            review_viewport: Rect::default(),
            background_viewer: None,
            tool_output_blocks: Vec::new(),
            tool_output_revision: 0,
            compact_activity_entries: Vec::new(),
            pty_live_owner: None,
            diff_review_anchors: Vec::new(),
            diff_overlay_queue: VecDeque::new(),
            transient_host: TransientHost::default(),
            transient_active_signal: None,
            preview_callback: None,
        }
    }

    /// Create a new session with explicit log visibility, theme, slash commands, and key bindings.
    pub(crate) fn new_with_logs_and_bindings(
        theme: crate::tui::core_tui::types::InlineTheme,
        placeholder: Option<String>,
        view_rows: u16,
        show_logs: bool,
        appearance: Option<crate::tui::core_tui::session::config::AppearanceConfig>,
        slash_commands: Vec<SlashCommandItem>,
        app_name: String,
        bindings: BindingStore,
    ) -> Self {
        let core = CoreSessionState::new_with_bindings(
            theme,
            placeholder,
            view_rows,
            show_logs,
            appearance,
            app_name,
            bindings,
        );

        Self {
            core,
            agent_palette: None,
            agent_palette_active: false,
            file_palette: None,
            file_palette_active: false,
            inline_lists_visible: true,
            slash_palette: SlashPalette::with_commands(slash_commands),
            history_picker_state: HistoryPickerState::new(),
            local_agents_state: LocalAgentsState::default(),
            local_agents_auto_opened: false,
            local_agents_auto_open_pending: false,
            show_task_panel: false,
            task_panel_lines: Vec::new(),
            task_panel_statuses: Vec::new(),
            task_panel_current: None,
            task_panel_metadata: None,
            diff_preview_state: None,
            tool_output_viewer_state: None,
            closed_review_index: ReviewIndex::default(),
            review_viewport: Rect::default(),
            background_viewer: None,
            tool_output_blocks: Vec::new(),
            tool_output_revision: 0,
            compact_activity_entries: Vec::new(),
            pty_live_owner: None,
            diff_review_anchors: Vec::new(),
            diff_overlay_queue: VecDeque::new(),
            transient_host: TransientHost::default(),
            transient_active_signal: None,
            preview_callback: None,
        }
    }

    pub fn new(theme: crate::tui::core_tui::types::InlineTheme, placeholder: Option<String>, view_rows: u16) -> Self {
        Self::new_with_logs(theme, placeholder, view_rows, true, None, Vec::new(), "Agent TUI".to_string())
    }

    pub(crate) fn record_diff_review(&mut self, anchor: vtcode_commons::ui_protocol::DiffReviewAnchor) {
        self.diff_review_anchors.push(anchor);
        // Bound session-local anchors so a long edit-heavy session cannot grow
        // without limit; the newest notices stay available for explicit expand.
        const MAX_DIFF_REVIEW_ANCHORS: usize = 32;
        if self.diff_review_anchors.len() > MAX_DIFF_REVIEW_ANCHORS {
            let excess = self.diff_review_anchors.len() - MAX_DIFF_REVIEW_ANCHORS;
            self.diff_review_anchors.drain(..excess);
        }
        // Anchors are activation-only; recording them does not change visible
        // transcript content, so skip mark_dirty to avoid cache invalidation
        // on every clipped preview.
    }

    /// Open full-viewport ReadonlyReview for the expand notice on a transcript line.
    ///
    /// Two edits can show the same notice, so its position decides: the newest
    /// copy belongs to the newest stored diff with that notice. A notice whose
    /// diff is no longer stored opens nothing rather than another edit. The
    /// anchor stays stored because its notice remains in the transcript.
    pub(crate) fn open_diff_review_at_line(&mut self, line_index: usize) -> bool {
        self.diff_review_at_line(line_index)
            .cloned()
            .is_some_and(|anchor| self.open_diff_review_anchor(anchor))
    }

    /// Asked for every visible row on every frame, so it must stay cheap: it
    /// borrows the stored diff and builds no text.
    pub(super) fn has_diff_review_at_line(&self, line_index: usize) -> bool {
        self.diff_review_at_line(line_index).is_some()
    }

    fn diff_review_at_line(&self, line_index: usize) -> Option<&vtcode_commons::ui_protocol::DiffReviewAnchor> {
        let segments = &self.core.lines.get(line_index)?.segments;
        let mut newest_first = self
            .diff_review_anchors
            .iter()
            .rev()
            .filter(|anchor| segments_read(segments, &anchor.notice))
            .peekable();
        let notice = newest_first.peek()?.notice.as_str();
        let newer_copies = self
            .core
            .lines
            .iter()
            .skip(line_index + 1)
            .filter(|line| segments_read(&line.segments, notice))
            .count();
        newest_first.nth(newer_copies)
    }

    fn open_diff_review_anchor(&mut self, anchor: vtcode_commons::ui_protocol::DiffReviewAnchor) -> bool {
        self.show_diff_overlay(DiffOverlayRequest {
            file_path: anchor.file_path,
            before: String::new(),
            after: String::new(),
            hunks: Vec::new(),
            current_hunk: 0,
            mode: DiffPreviewMode::ReadonlyReview,
            unified: Some(anchor.unified),
        });
        true
    }

    fn close_history_picker(&mut self) {
        if !self.history_picker_state.active {
            return;
        }
        self.history_picker_state.cancel(&mut self.core.input_manager);
        self.close_transient_surface(TransientSurface::HistoryPicker);
        self.update_input_triggers();
        self.mark_dirty();
    }

    pub(super) fn sync_transient_activity_signal(&self) {
        let Some(signal) = self.transient_active_signal.as_ref() else {
            return;
        };
        let active = self
            .visible_transient_surface()
            .is_some_and(|surface| surface.focus_policy() != TransientFocusPolicy::Passive);
        signal.set_active(active);
    }

    pub(super) fn apply_transient_visibility_change(&mut self, change: TransientVisibilityChange) {
        if matches!(change.previous_visible, Some(TransientSurface::FilePalette | TransientSurface::AgentPalette))
            || matches!(change.current_visible, Some(TransientSurface::FilePalette | TransientSurface::AgentPalette))
        {
            self.core.request_full_clear();
        }
        self.core
            .set_local_agents_drawer_visible(change.current_visible == Some(TransientSurface::LocalAgents));
        self.sync_transient_focus();
        self.sync_transient_activity_signal();
        if change.current_visible == Some(TransientSurface::LocalAgents) {
            self.local_agents_auto_open_pending = false;
        }
        // Retry an auto-open a modal or palette blocked, once it is gone and a
        // delegated child is still running. Clear first: opening re-enters here.
        if self.local_agents_auto_open_pending
            && change.current_visible.is_none()
            && self.should_auto_open_local_agents()
        {
            self.local_agents_auto_open_pending = false;
            if self.local_agents_state.has_live_delegated() {
                self.ensure_inline_lists_visible_for_trigger();
                self.open_local_agents_drawer(true);
            }
        }
    }

    pub fn handle_command(&mut self, command: InlineCommand) {
        match command {
            InlineCommand::SetLocalAgents { entries } => {
                let has_delegated_entries = entries
                    .iter()
                    .any(|entry| entry.kind == crate::tui::core_tui::types::LocalAgentKind::Delegated);
                let update = self.local_agents_state.set_entries(entries.clone());
                self.close_viewer_of_removed_entry();
                // Auto-open is for live delegated work attention. Finished rows
                // stay listed for history, so close the auto-opened panel as soon
                // as nothing delegated is still loading: a finished or failed
                // child dismisses it even while the parent turn runs on (which
                // can be minutes of unrelated work), and a later spawn reopens
                // it. Panels the user opened themselves stay put.
                let awaited_agents = self.local_agents_state.live_delegated_count();
                let has_live_delegated = awaited_agents > 0;
                let background_count = self.local_agents_state.loading_count();
                let finished_count = self.local_agents_state.finished_count();
                self.core.set_local_agents(entries);
                self.core.set_background_activity_count(background_count);
                self.core.set_awaited_agent_count(awaited_agents);
                self.core.set_background_finished_count(finished_count);
                if update.has_new_delegated_entries && self.should_auto_open_local_agents() {
                    self.local_agents_auto_open_pending = false;
                    self.ensure_inline_lists_visible_for_trigger();
                    self.open_local_agents_drawer(true);
                } else if update.has_new_delegated_entries {
                    self.local_agents_auto_open_pending = true;
                } else if self.local_agents_auto_opened && !has_live_delegated {
                    self.close_local_agents_drawer(true);
                } else if !self.local_agents_visible() && !has_delegated_entries {
                    self.local_agents_auto_opened = false;
                }
                if !has_live_delegated {
                    self.local_agents_auto_open_pending = false;
                }
            }
            InlineCommand::SetBackgroundTranscript { target, lines } => {
                self.apply_background_transcript(&target, lines)
            }
            InlineCommand::SetActivePlan { entry } => {
                self.core.set_active_plan(entry);
            }
            InlineCommand::SetGoalTracker(row) => {
                if row.is_none() {
                    self.close_transient_surface(TransientSurface::GoalPanel);
                }
                self.core.set_goal_tracker(row);
            }
            InlineCommand::SetArchivedHistory { entries } => {
                let mut input_entries = Vec::new();
                let archived = entries
                    .into_iter()
                    .map(|e| {
                        input_entries.push(
                            crate::tui::core_tui::session::input_manager::InputHistoryEntry::from_content_and_timestamp(
                                e.content.clone(),
                                e.created_at,
                            ),
                        );
                        history_picker::ArchivedPrompt {
                            content: e.content,
                            created_at: e.created_at,
                            in_workspace: e.in_workspace,
                        }
                    })
                    .collect();
                self.history_picker_state.set_archived_prompts(archived);
                self.core.input_manager.prepend_archived_history(input_entries);
                self.core.mark_dirty();
            }
            InlineCommand::SetInput(value) => {
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::SetInput(value));
                self.update_input_triggers();
            }
            InlineCommand::ApplyEditedDraft { draft, edited } => {
                if edited != draft {
                    let input = commands::keep_later_typing(self.core.input_manager.content(), &draft, edited);
                    self.handle_command(InlineCommand::SetInput(input));
                }
            }
            InlineCommand::RestoreInputDraft(input) => {
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::RestoreInputDraft(input));
                self.update_input_triggers();
            }
            InlineCommand::ApplySuggestedPrompt(value) => {
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::ApplySuggestedPrompt(value));
                self.update_input_triggers();
            }
            InlineCommand::SetInlinePromptSuggestion { suggestion, llm_generated } => {
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::SetInlinePromptSuggestion {
                    suggestion,
                    llm_generated,
                });
                self.update_input_triggers();
            }
            InlineCommand::ClearInlinePromptSuggestion => {
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::ClearInlinePromptSuggestion);
                self.update_input_triggers();
            }
            InlineCommand::ClearInput => {
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::ClearInput);
                self.update_input_triggers();
            }
            InlineCommand::RecordToolOutput { id, lines } => {
                self.record_tool_output_block(id, lines);
            }
            InlineCommand::AppendToolOutputLine { id, kind, segments } => {
                self.append_tool_output_line(id, kind, segments);
            }
            InlineCommand::AppendCompactActivity(metadata) => {
                self.append_compact_activity(metadata);
            }
            InlineCommand::ReplaceCompactActivity(metadata) => {
                self.replace_compact_activity(metadata);
            }
            InlineCommand::CollapsePtyBlock(metadata) => {
                self.pty_live_owner = None;
                self.collapse_pty_block(metadata);
            }
            InlineCommand::SetKeyBindings { bindings } => {
                self.core.set_bindings(BindingStore::new(bindings));
            }
            InlineCommand::SetAppearance { appearance } => {
                let enabling_screen_reader = appearance.screen_reader_mode && !self.core.appearance.screen_reader_mode;
                if enabling_screen_reader {
                    self.with_retained_review(|session, viewer| {
                        viewer.set_render_mode(session, tool_output_viewer::TranscriptRenderMode::Raw);
                    });
                }
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::SetAppearance { appearance });
                self.refresh_compact_activity_presentations();
            }
            InlineCommand::SetFullscreenInteraction { interaction } => {
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::SetFullscreenInteraction {
                    interaction,
                });
            }
            InlineCommand::AppendAside { lines } => {
                let count = lines.len();
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::AppendLines { lines });
                for line in self.core.lines.iter_mut().rev().take(count) {
                    line.aside = true;
                }
            }
            InlineCommand::ReplaceLast { count, kind, lines, link_ranges } => {
                // A count-based replacement belongs to a command launch, not
                // to a previous session poll run.
                self.pty_live_owner = None;
                let tail = self.core.notices_below_live_block(count);
                let first_removed = self.core.lines.len().saturating_sub(tail + count);
                self.compact_activity_entries.retain(|entry| entry.line_index < first_removed);
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::ReplaceLast {
                    count,
                    kind,
                    lines,
                    link_ranges,
                });
            }
            InlineCommand::ReplaceTrailingPty { owner, lines, link_ranges } => {
                // Only a poll of the same session may replace the trailing
                // block; a different owner must append a fresh block instead
                // of clobbering the previous command's live output.
                let count = pty_replace_count(
                    owner.as_deref(),
                    self.pty_live_owner.as_deref(),
                    self.core.trailing_pty_line_count(),
                );
                self.pty_live_owner = owner.clone();
                let tail = self.core.notices_below_live_block(count);
                let first_removed = self.core.lines.len().saturating_sub(tail + count);
                self.compact_activity_entries.retain(|entry| entry.line_index < first_removed);
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::ReplaceLast {
                    count,
                    kind: InlineMessageKind::Pty,
                    lines,
                    link_ranges,
                });
            }
            InlineCommand::ClearScreen => {
                self.tool_output_blocks.clear();
                self.closed_review_index = ReviewIndex::default();
                self.compact_activity_entries.clear();
                self.diff_review_anchors.clear();
                self.tool_output_revision = self.tool_output_revision.wrapping_add(1);
                self.handle_core_command(crate::tui::core_tui::types::InlineCommand::ClearScreen);
            }
            InlineCommand::CloseTransient => self.close_transient(),
            InlineCommand::ShowTransient { request } => self.show_transient(*request),
            InlineCommand::RecordDiffReview(anchor) => self.record_diff_review(anchor),
            InlineCommand::FocusTranscriptReview { id } => self.open_tool_output_viewer(
                self.core.transcript_width.max(1),
                self.core.transcript_rows.max(1),
                Some(id),
            ),
            InlineCommand::UpdateFilePaletteSearch { files } => {
                if let Some(palette) = &mut self.file_palette {
                    palette.set_search_index(files);
                }
            }
            InlineCommand::SetSlashCommands { commands } => {
                self.slash_palette.set_commands(commands);
            }
            _ => {
                if let Some(core_cmd) = to_core_command(&command) {
                    self.handle_core_command(core_cmd);
                }
            }
        }
    }
}

mod text_helpers;
use text_helpers::{folded_pty_header, normalize_tool_output_header};

impl std::ops::Deref for AppSession {
    type Target = CoreSessionState;

    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

impl std::ops::DerefMut for AppSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.core
    }
}

impl TuiSessionDriver for AppSession {
    type Command = InlineCommand;
    type Event = InlineEvent;

    fn handle_command(&mut self, command: Self::Command) {
        AppSession::handle_command(self, command);
    }

    fn handle_event(
        &mut self,
        event: CrosstermEvent,
        events: &UnboundedSender<Self::Event>,
        callback: Option<EventCallbackRef<'_, Self::Event>>,
    ) {
        AppSession::handle_event(self, event, events, callback);
    }

    fn handle_tick(&mut self) {
        // Background work (managed subagents, background subprocesses, retained
        // exec sessions) animates the same shimmer phase: `core.handle_tick`
        // already ORs `background_status_shimmer_active` into its single update
        // per tick, so no separate drawer-visible pass is needed here.
        self.core.handle_tick();
        // The core knows nothing about the review, so ask for the frame that
        // clears its landing tint or measures its next batch.
        if self
            .tool_output_viewer_state
            .as_ref()
            .is_some_and(ToolOutputViewerState::needs_frame)
        {
            self.mark_visual_dirty();
        }
    }

    fn needs_animation_tick(&self) -> bool {
        // Hidden terminal view: no frame can be observed, so never extend
        // active-rate ticking (mirrors the core gate; AppSession's own
        // drawer/viewer terms must not bypass it).
        if !self.core.is_terminal_visible() {
            return false;
        }
        // Core covers drag, spinner, shimmer, core background, and expiries;
        // AppSession adds its own drawer-local background loading count, which
        // feeds `has_status_spinner` but lives outside `core`, plus the
        // review-viewer landing tint, whose refresh clears it on the tick.
        self.core.needs_animation_tick()
            || (self.core.appearance.should_animate_progress_status() && self.background_activity_active())
            || self.tool_output_viewer_state.as_ref().is_some_and(|viewer| viewer.needs_tick())
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        AppSession::render(self, frame);
    }

    fn take_redraw(&mut self) -> bool {
        self.core.take_redraw()
    }

    fn is_terminal_visible(&self) -> bool {
        self.core.is_terminal_visible()
    }

    fn use_steady_cursor(&self) -> bool {
        self.core.use_steady_cursor()
    }

    fn is_hovering_link(&self) -> bool {
        self.core.is_hovering_link()
    }

    fn is_selecting_text(&self) -> bool {
        self.core.is_selecting_text()
    }

    fn should_exit(&self) -> bool {
        self.core.should_exit()
    }

    fn request_exit(&mut self) {
        self.core.request_exit();
    }

    fn mark_dirty(&mut self) {
        self.core.mark_dirty();
    }

    fn update_terminal_title(&mut self) {
        self.core.update_terminal_title();
    }

    fn attach_program_status_terminal(&mut self) {
        self.core.program_status.attach_terminal();
    }

    fn flush_program_status(&mut self) {
        self.core.program_status.flush();
    }

    fn shutdown_program_status(&mut self) {
        self.core.program_status.shutdown();
    }

    fn attach_program_resume_terminal(&mut self) {
        self.core.program_resume.attach_terminal();
    }

    fn flush_program_resume(&mut self) {
        self.core.program_resume.flush();
    }

    fn reannounce_program_resume(&mut self) {
        self.core.program_resume.reannounce();
    }

    fn forget_terminal_title(&mut self) {
        self.core.forget_terminal_title();
    }

    fn clear_terminal_title(&mut self) {
        self.core.clear_terminal_title();
    }

    fn is_running_activity(&self) -> bool {
        // Turn-scoped only. Background tasks and drawer previews are
        // asynchronous, so they must not lock mode switches, block slash
        // commands, or convert plain submissions into queued input.
        self.core.is_running_activity()
    }

    fn has_status_spinner(&self) -> bool {
        // Drives the animation tick rate and the drawer row shimmer, so it
        // includes background activity even when the drawer is closed.
        self.core.has_status_spinner() || self.background_activity_active()
    }

    fn thinking_spinner_active(&self) -> bool {
        self.core.thinking_spinner.is_active
    }

    fn has_active_navigation_ui(&self) -> bool {
        self.transient_host.has_active_navigation_surface()
    }

    fn apply_coalesced_scroll(&mut self, line_delta: i32) {
        self.core.apply_coalesced_scroll(line_delta);
    }

    fn set_show_logs(&mut self, show: bool) {
        self.core.show_logs = show;
    }

    fn set_active_pty_sessions(&mut self, sessions: Option<Arc<AtomicUsize>>) {
        self.core.active_pty_sessions = sessions;
    }

    fn set_workspace_root(&mut self, root: Option<std::path::PathBuf>) {
        self.core.set_workspace_root(root);
    }

    fn set_log_receiver(&mut self, receiver: tokio::sync::mpsc::Receiver<crate::tui::core_tui::log::LogEntry>) {
        self.core.set_log_receiver(receiver);
    }

    fn set_fullscreen_active(&mut self, active: bool) {
        self.core.set_fullscreen_active(active);
    }

    fn set_fullscreen_interaction(&mut self, config: FullscreenInteractionSettings) {
        self.core.set_fullscreen_interaction(config);
    }

    fn set_preview_callback(&mut self, callback: Option<crate::tui::core_tui::types::PreviewCallback>) {
        self.preview_callback = callback;
    }
}

/// How many trailing PTY rows a live update may replace. Only another poll of
/// the same session owns that block; a new command appends a fresh one.
fn pty_replace_count(owner: Option<&str>, current: Option<&str>, trailing_rows: usize) -> usize {
    if owner.is_some() && owner == current {
        trailing_rows
    } else {
        0
    }
}

#[cfg(test)]
mod notice_rows_tests;
#[cfg(test)]
mod tests {
    use super::pty_replace_count;

    #[test]
    fn session_poll_replaces_only_its_own_live_block() {
        assert_eq!(pty_replace_count(Some("run-1"), Some("run-1"), 4), 4);
        assert_eq!(pty_replace_count(Some("run-2"), Some("run-1"), 4), 0);
        assert_eq!(pty_replace_count(None, Some("run-1"), 4), 0);
        assert_eq!(pty_replace_count(None, None, 4), 0);
    }
}
