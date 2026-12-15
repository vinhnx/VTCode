use std::{collections::VecDeque, sync::Arc, time::Instant};

#[cfg(test)]
use anstyle::Color as AnsiColorEnum;
use anstyle::RgbColor;
use ratatui::crossterm::event::{
    Event as CrosstermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
};

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span, Text},
    widgets::{Clear, Widget},
};
use tokio::sync::mpsc::{Receiver, UnboundedSender};

use super::{
    style::{measure_text_width, ratatui_color_from_ansi, ratatui_style_from_inline},
    types::{
        ActivityState, InlineCommand, InlineEvent, InlineHeaderContext, InlineListSelection, InlineMessageKind,
        InlineTextStyle, InlineTheme, OverlayRequest,
    },
};
use crate::tui::config::constants::ui;
use crate::tui::core_tui::types::{ActivePlanEntry, GoalTrackerRow, LocalAgentEntry, TaskTrackerRow};
use crate::tui::options::FullscreenInteractionSettings;
use crate::tui::ui::tui::widgets::SessionWidget;

mod diagnostics;
mod frame_layout;
mod goal_tracker;
mod header;
mod impl_events;
mod impl_init;
mod impl_input;
mod impl_layout;
mod impl_logs;
mod impl_render;
mod impl_scroll;
mod impl_style;
pub(crate) mod inline_list;
mod input;
pub(crate) mod input_manager;
mod layout_state;
pub(crate) mod list_navigator;
pub(crate) mod list_panel;
mod message;
pub mod modal;
pub mod mouse_selection;
mod navigation;
mod progress;
mod queue;
pub(crate) mod render;
mod render_state;
mod scroll;
pub mod styling;
mod task_tracker;
pub(crate) mod text_utils;
mod textarea_bridge;
mod transcript;
pub(crate) mod utils;
pub(crate) mod wrapping;

// New modular components (refactored from main session.rs)
mod command;
mod editing;

pub mod action;
pub(crate) mod clipboard_5522;
pub(crate) mod clipboard_image;
pub mod config;
mod driver;
mod events;
mod input_render;
pub(crate) mod message_renderer;
mod messages;
pub(crate) mod mode_switch_guard;
mod overlay_state;
mod reflow;
mod scroll_state;
mod spinner;
mod state;
mod sticky_prompt;
pub mod terminal_capabilities;
pub(crate) mod terminal_title;
#[cfg(test)]
mod tests;
mod tool_renderer;
mod transcript_links;
mod vim;

use self::input_manager::InputManager;
use self::layout_state::SessionAreas;
pub(crate) use self::message::TranscriptLine;
use self::message::{MessageLabels, MessageLine};
use self::modal::{ModalState, WizardModalState};

pub use self::action::{Action, BindingStore, parse_key_binding};
use self::clipboard_5522::Clipboard5522State;
use self::config::AppearanceConfig;
pub(crate) use self::input::status_requires_shimmer;
use self::mouse_selection::{DragAutoScroll, DragAutoScrollDirection, MouseSelectionState};
use self::queue::QueueOverlay;
use self::render_state::RenderState;
use self::scroll::ScrollManager;
pub(crate) use self::spinner::pulse_spinner_frame_for_phase;
pub(crate) use self::spinner::title_spinner_frame;
use self::spinner::{ShimmerState, ThinkingSpinner};
use self::styling::SessionStyles;
pub use self::terminal_title::{
    TERMINAL_TITLE_ATTENTION_NEEDLES, TERMINAL_TITLE_UNDOING_NEEDLES, TERMINAL_TITLE_WAITING_NEEDLES,
};
use self::transcript::TranscriptReflowCache;
use self::transcript_links::TranscriptFileLinkTarget;
pub(crate) use self::transcript_links::TranscriptLinkClickAction;
use self::vim::VimState;
#[cfg(test)]
use super::types::InlineHeaderHighlight;
// TaskPlan integration intentionally omitted in this UI crate.
use crate::tui::ui::tui::log::{LogEntry, highlight_log_entry};

const USER_PREFIX: &str = "";
const PLACEHOLDER_COLOR: RgbColor = RgbColor(ui::PLACEHOLDER_R, ui::PLACEHOLDER_G, ui::PLACEHOLDER_B);
const MAX_LOG_LINES: usize = 256;
const MAX_LOG_DRAIN_PER_TICK: usize = 256;

#[derive(Clone, Debug)]
struct CollapsedPaste {
    line_index: usize,
    full_text: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SuggestedPromptState {
    active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlinePromptSuggestionSource {
    Llm,
    Local,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InlinePromptSuggestionState {
    suggestion: Option<String>,
    source: Option<InlinePromptSuggestionSource>,
}

pub(crate) enum ActiveOverlay {
    Modal(Box<ModalState>),
    Wizard(Box<WizardModalState>),
}

impl ActiveOverlay {
    fn as_modal(&self) -> Option<&ModalState> {
        match self {
            Self::Modal(state) => Some(state),
            Self::Wizard(_) => None,
        }
    }

    fn as_modal_mut(&mut self) -> Option<&mut ModalState> {
        match self {
            Self::Modal(state) => Some(state),
            Self::Wizard(_) => None,
        }
    }

    fn as_wizard(&self) -> Option<&WizardModalState> {
        match self {
            Self::Wizard(state) => Some(state),
            Self::Modal(_) => None,
        }
    }

    fn as_wizard_mut(&mut self) -> Option<&mut WizardModalState> {
        match self {
            Self::Wizard(state) => Some(state),
            Self::Modal(_) => None,
        }
    }

    fn restore_input(&self) -> bool {
        match self {
            Self::Modal(state) => state.restore_input,
            Self::Wizard(_) => true,
        }
    }

    fn restore_cursor(&self) -> bool {
        match self {
            Self::Modal(state) => state.restore_cursor,
            Self::Wizard(_) => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MouseDragTarget {
    #[default]
    None,
    Transcript,
    ModalText,
    Input,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FullscreenSessionState {
    pub(crate) active: bool,
    pub(crate) interaction: FullscreenInteractionSettings,
}

/// Transient jump-landing tint: which transcript line index glows and when
/// the glow ends. Message-index keying keeps the paint reflow-safe; eviction
/// and clears drop it rather than shifting a 1.5s cosmetic.
#[derive(Clone, Debug)]
pub(crate) struct TranscriptFlash {
    pub(crate) line_idx: usize,
    pub(crate) expires_at: Instant,
}

pub struct Session {
    // --- Managers (Phase 2) ---
    /// Manages user input, cursor, and command history
    pub(crate) input_manager: InputManager,
    /// Manages scroll state and viewport metrics
    pub(crate) scroll_manager: ScrollManager,
    user_scrolled: bool,

    // --- Message Management ---
    pub(crate) lines: Vec<MessageLine>,
    collapsed_pastes: Vec<CollapsedPaste>,
    /// Thinking/reasoning run bookkeeping (collapse overrides + the run
    /// currently streaming), isolated behind a narrow interface so the policy
    /// can evolve and be tested independently of transcript storage.
    thinking_runs: ThinkingRunIndex,
    pub(crate) theme: InlineTheme,
    pub(crate) styles: SessionStyles,
    pub(crate) appearance: AppearanceConfig,
    /// Follow live terminal light/dark reports (Contour `CSI ? 997` DSR) and
    /// switch themes automatically. Opt-in via `SetColorSchemeAuto`.
    pub(crate) auto_color_scheme: bool,
    header_context: InlineHeaderContext,
    pub(crate) header_rows: u16,
    pub(crate) labels: MessageLabels,

    // --- Prompt/Input Display ---
    prompt_prefix: String,
    prompt_style: InlineTextStyle,
    placeholder: Option<String>,
    placeholder_style: Option<InlineTextStyle>,
    pub(crate) input_status_left: Option<String>,
    footer_context_status: Option<String>,
    footer_context_right: Option<String>,
    footer_context_configured: bool,
    pub(crate) input_status_right: Option<String>,
    /// Transient "copied"/"copy failed" confirmation shown in the input status row.
    copy_notification_until: Option<Instant>,
    copy_notification_failed: bool,
    copy_notification_chars: usize,
    input_compact_mode: bool,

    // --- UI State ---
    input_enabled: bool,
    pub(crate) program_status: super::program_status::ProgramStatus,
    pub(crate) program_resume: super::program_resume::ProgramResume,
    pub(crate) activity_state: ActivityState,
    image_input_enabled: bool,
    cursor_visible: bool,
    /// Whether the terminal view may currently be observable.
    ///
    /// Tracks `CSI ? 999 ; Ps n` visibility reports (mode `2033`). Fail-visible
    /// default: terminals without support never send a report, so the session
    /// always paints. While `false` the drive loop skips frame draws and
    /// animation ticks; input and state updates continue so the session can
    /// repaint its latest state on return to visible.
    terminal_visible: bool,
    /// Kitty OSC 5522 clipboard-read fallback state (image paste over SSH).
    clipboard_5522: Clipboard5522State,
    render_state: RenderState,
    /// Track whether the transcript viewport must be cleared before repainting.
    pub(crate) transcript_clear_required: bool,
    /// Total number of message lines removed by transcript eviction.
    pub(crate) evicted_message_count: usize,
    /// Number of new transcript lines that arrived while the user was scrolled
    /// away from the live bottom edge.
    pub(crate) pending_new_messages: usize,
    /// Most recent transcript line index that was created or revised.
    /// Backs the minimal Jump-to-last-change navigation (`Ctrl+End`).
    pub(crate) last_change_line_idx: Option<usize>,
    /// Transient tint on the jump-landing message; expires via `handle_tick`.
    pub(crate) transcript_flash: Option<TranscriptFlash>,
    should_exit: bool,
    /// Timestamp of the last Ctrl+C press for double-press exit detection.
    pub(crate) last_interrupt_press: Option<Instant>,
    /// Timestamp of the last Esc press for double-Escape actions.
    ///
    /// First Esc arms the timer; a second Esc within
    /// `DOUBLE_ESCAPE_WINDOW` clears the current line (multiline) or the
    /// entire input (single-line) when content is present, or opens the
    /// rewind picker (`/rewind`) when the composer is empty. Any non-Esc key
    /// resets it so the double press must be consecutive.
    pub(crate) last_escape_press: Option<Instant>,
    scroll_cursor_steady_until: Option<Instant>,
    last_shimmer_active: bool,
    view_rows: u16,
    pub(crate) input_height: u16,
    pub(crate) transcript_rows: u16,
    pub(crate) transcript_width: u16,
    pub(crate) transcript_view_top: usize,
    areas: SessionAreas,
    sticky_prompt_target: Option<sticky_prompt::StickyPromptTarget>,
    sticky_prompt_preview_cache: Option<sticky_prompt::StickyPromptPreviewCache>,
    leading_user_prompt_truncated: bool,
    transcript_file_link_targets: Vec<TranscriptFileLinkTarget>,
    modal_link_targets: Vec<TranscriptFileLinkTarget>,
    hovered_transcript_file_link: Option<usize>,
    last_mouse_position: Option<(u16, u16)>,
    last_link_open: Option<(String, Instant)>,
    pending_link_open: Option<String>,
    held_key_modifiers: KeyModifiers,

    // --- Logging ---
    log_receiver: Option<Receiver<LogEntry>>,
    log_lines: VecDeque<Arc<Text<'static>>>,
    log_cached_text: Option<Arc<Text<'static>>>,
    log_evicted: bool,
    pub(crate) show_logs: bool,

    // --- Rendering ---
    transcript_cache: Option<TranscriptReflowCache>,
    /// Cache of visible lines by (scroll_offset, width) - shared via Arc for zero-copy reads
    /// Avoids expensive clone on cache hits
    visible_lines_cache: Option<(usize, u16, usize, Arc<Vec<TranscriptLine>>)>,
    pub(crate) queued_inputs: VecDeque<crate::tui::queue::QueueEntrySnapshot>,
    pub(crate) local_agents: Vec<LocalAgentEntry>,
    pub(crate) active_plan: Option<ActivePlanEntry>,
    local_agents_drawer_visible: bool,
    subprocess_entries: Vec<String>,
    subagent_preview: Option<String>,
    goal_tracker: Option<GoalTrackerRow>,
    task_tracker: Option<TaskTrackerRow>,
    queue_overlay_cache: Option<QueueOverlay>,
    queue_overlay_version: u64,
    active_overlay: Option<ActiveOverlay>,
    overlay_queue: VecDeque<OverlayRequest>,
    last_overlay_list_selection: Option<InlineListSelection>,
    last_overlay_list_was_last: bool,
    line_revision_counter: u64,
    pub(crate) transcript_presentation_revision: u64,
    /// Track the first line that needs reflow/update to avoid O(N) scans
    first_dirty_line: Option<usize>,
    in_tool_code_fence: bool,

    // --- Prompt Suggestions ---
    suggested_prompt_state: SuggestedPromptState,
    inline_prompt_suggestion: InlinePromptSuggestionState,

    // --- Thinking Indicator ---
    pub(crate) thinking_spinner: ThinkingSpinner,
    pub(crate) shimmer_state: ShimmerState,
    pub(crate) progress: progress::TransientProgress,

    // --- PTY Session Management ---
    pub(crate) active_pty_sessions: Option<Arc<std::sync::atomic::AtomicUsize>>,

    // --- Background Activity ---
    /// Number of live background tasks (managed subagents and retained exec
    /// sessions) surfaced by the most recent local-agents refresh. Drives the
    /// global loading shimmer so background work is visible without opening
    /// the drawer; it never feeds the turn-busy guards.
    pub(crate) background_activity_count: usize,
    /// Retained finished background rows (completed/failed/stopped/exited).
    pub(crate) background_finished_count: usize,
    /// Absolute hit rects for clickable background-indicator spans on the
    /// input status line (activity text and the `{key} background` hint only).
    pub(crate) background_indicator_hits: Vec<Rect>,

    // --- Keybinding store ---
    bindings: BindingStore,

    // --- Clipboard for yank/paste operations ---
    clipboard: String,
    vim_state: VimState,

    // --- Mouse Text Selection ---
    pub(crate) mouse_selection: MouseSelectionState,
    pub(crate) mouse_drag_target: MouseDragTarget,
    pub(crate) drag_auto_scroll: Option<DragAutoScroll>,
    pub(crate) fullscreen: FullscreenSessionState,

    // --- Performance Caching ---
    header_lines_cache: Option<Arc<Vec<Line<'static>>>>,
    header_block_title_cache: Option<Line<'static>>,
    header_height_cache: hashbrown::HashMap<u16, u16>,
    pub(crate) queued_inputs_preview_cache: Option<Vec<String>>,
    subprocess_entries_preview_cache: Option<Vec<String>>,
    /// Fingerprint of the last `build_input_render` inputs (width, height,
    /// content_hash, cursor, compact, suggested) plus the built result.
    input_render_cache: Option<(u16, u16, u64, usize, bool, bool, input::InputRender)>,

    // --- Terminal Title ---
    /// Product/app name used in terminal title branding
    app_name: String,
    /// Workspace root path for dynamic title generation
    workspace_root: Option<std::path::PathBuf>,
    /// Raw config items for terminal title rendering (`None` means use defaults).
    terminal_title_items: Option<Vec<String>>,
    /// Active thread label shown in terminal title when configured.
    terminal_title_thread_label: Option<String>,
    /// Active git branch shown in terminal title when configured.
    terminal_title_git_branch: Option<String>,
    /// Latest task tracker progress label extracted from the task panel.
    terminal_title_task_progress: Option<String>,
    /// Last set terminal title to avoid redundant updates
    last_terminal_title: Option<String>,

    // --- Streaming State ---
    /// Track if the assistant is currently streaming a final answer.
    /// When true, user input should be queued instead of submitted immediately
    /// to prevent race conditions with turn completion (see GitHub #12569).
    is_streaming_final_answer: bool,
}

/// Per-session index of thinking/reasoning (`Policy`) runs.
///
/// Owns the collapse overrides and the start of the run currently streaming,
/// exposing them through a narrow interface. Keeping this state behind guard
/// rails isolates thinking-run bookkeeping from transcript storage so the
/// policy can be tested and evolved without coupling to `Session`.
#[derive(Debug, Default, Clone)]
pub(crate) struct ThinkingRunIndex {
    /// Explicit collapse overrides keyed by run-start line index. Absence means
    /// "use the config default" (`appearance.thinking_collapsed_by_default()`).
    collapsed: std::collections::HashMap<usize, bool>,
    /// Start line index of the reasoning run currently being streamed, if any.
    /// `None` when no reasoning is actively streaming. Because the transcript
    /// only ever appends lines, this index stays valid until `clear_screen`.
    active_start: Option<usize>,
}

impl ThinkingRunIndex {
    /// Whether the run starting at `start` should render collapsed, falling
    /// back to `default` when no explicit override exists.
    fn is_collapsed(&self, start: usize, default: bool) -> bool {
        self.collapsed.get(&start).copied().unwrap_or(default)
    }

    /// Set the explicit collapse state for the run starting at `start`.
    fn set_collapsed(&mut self, start: usize, collapsed: bool) {
        self.collapsed.insert(start, collapsed);
    }

    /// Record the start of a newly begun reasoning run.
    fn begin_run(&mut self, start: usize) {
        self.active_start = Some(start);
    }

    /// End the active reasoning run (a non-reasoning line was appended).
    fn end_run(&mut self) {
        self.active_start = None;
    }

    /// Start line index of the reasoning run currently streaming, if any.
    fn active_start(&self) -> Option<usize> {
        self.active_start
    }

    /// Reset all tracked runs (e.g. on `clear_screen`).
    fn clear(&mut self) {
        self.collapsed.clear();
        self.active_start = None;
    }
}
