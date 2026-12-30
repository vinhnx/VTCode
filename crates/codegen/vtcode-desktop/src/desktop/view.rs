use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
// Re-exported through `use super::*`: several view modules hash element IDs
// and need these traits in scope for method resolution.
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::{Disableable, FocusTrapElement, FocusableExt, InteractiveElementExt, StyledExt, TextViewStyle};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::attachment::{
    Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle,
};
use gpui_kit::component::bubble::{Bubble, BubbleContent, BubbleVariant};
use gpui_kit::component::button::{Button, ButtonRounded, ButtonVariants, Toggle, ToggleVariants};
use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::dialog::{DialogDescription, DialogHeader, DialogTitle};
use gpui_kit::component::diff::DiffState;
use gpui_kit::component::empty::{
    Empty as EmptyState, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::group_box::GroupBox;
use gpui_kit::component::input::{
    Copy, Cut, DeleteToBeginningOfLine, DeleteToEndOfLine, DeleteToNextWordEnd, DeleteToPreviousWordStart, Enter,
    IndentInline, Input, InputEvent, InputGroup, InputGroupAddon, InputGroupAddonAlignment, InputState, MoveDown,
    MoveLeft, MoveRight, MoveToEnd, MoveUp, OutdentInline, Paste, Position, Redo, SelectAll, Textarea, TextareaState,
    Undo,
};
use gpui_kit::component::marker::{Marker, MarkerContent, MarkerIcon, MarkerLoadingStyle, MarkerVariant};
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::component::message::{Message, MessageAlignment, MessageContent, MessageFooter};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::radio::Radio;
use gpui_kit::component::resizable::{HandleEdge, resize_handle, resize_handle_pill_appearance};
use gpui_kit::component::scroll::{ScrollableElement, ScrollableMask, Scrollbar};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::shimmer::{ShimmerStyle, ShimmerText};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::stepper::{Stepper, StepperItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::theme::{ActiveTheme, Theme, ThemeMode};
use gpui_kit::component::toolbar::{Toolbar, ToolbarGroup};
use gpui_kit::component::{
    Icon, Selectable, Sizable, TitleBar, VirtualListScrollHandle, h_virtual_list, v_virtual_list,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, Animation, AnimationExt, AnyElement, App, Axis, Context, CursorStyle, DragMoveEvent, Edges, Entity,
    ExternalPaths, FocusHandle, Focusable, KeyBinding, KeyDownEvent, KeyUpEvent, Menu, MenuItem, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection, NoAction, OsAction, PathPromptOptions, Pixels,
    Render, ScrollHandle, Size, Subscription, SystemMenuType, Task, TestSupportExt, WeakEntity, Window, anchored,
    deferred, div, img, point, px, size,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use vtcode_commons::history_scope::HistoryScope;
use vtcode_commons::ui_protocol::AppIconPreference;
use vtcode_desktop_protocol as protocol;
use vtcode_desktop_protocol::{
    ConfigurationSnapshot, InteractionChoice, InteractionRequest, InteractionResponse, InteractionStep,
    SessionHistoryMessage, SessionHistoryPage, SessionLoadResult, SessionOutputCursor, SessionOutputPage,
    SessionSummary, ThreadEventNotification,
};

use super::markdown::{
    code_block_style, has_viewable_plan_markdown, interaction_markdown_style, markdown_style, prepared_markdown,
    render_code_preview, render_code_preview_with_style, render_markdown_with_style, render_output_text,
    render_selectable_output_text,
};
use super::sidebar_organization::{
    CustomSection, CustomSectionFilter, MAX_CUSTOM_SECTIONS, SidebarOrganization, SidebarRow, SidebarSectionContext,
    ThreadGrouping, ThreadSort, row_index_for_session, sidebar_rows, visible_sessions,
};
use super::strings::{app, bundle, display, i18n, key, key_context, keys};
use super::transcript::{
    ActivityDigest, ActivityDigestCache, ActivityState, DiffCard, DiffFile, DiffFileKind, EditTotals, NoticePayload,
    NoticeSeverity, SessionPollKey, SessionPollRun, ToolCategory, ToolTailCacheEntry, Transcript, TranscriptItem,
    TranscriptRole, TurnWorkSummary, UserAttachment, activity_details_summary, activity_output_text, activity_payload,
    activity_text, cached_tool_tail, edit_target, harness_is_user_visible, humanize_elapsed, read_file_path,
    resolve_tool_tail, session_poll_key, split_tool_title_verb, status as tool_status, title_in_state,
    title_with_poll_count, tool_category, tool_row_gist,
};
use super::transport::{
    BackendCommand, BackendEvent, BackendEventSender, BackendHandle, UI_EVENT_CAPACITY, launch_backend,
    request_fits_frame,
};
use super::{app_icon, build_info, preferences, themes};
use cli_handoff::CliHandoff;
use custom_section_dialog::{CustomSectionDraft, SidebarRemoveSection};
use full_access_confirm::FullAccessConfirmState;
use ids::{opaque_path_element_id, uuid_like_id};
use navigation_history::{NavigationHistory, NavigationLocation, PendingNavigation};
use overlays::{DiscardIntent, NotificationTarget, Route, RouteHistory, notification_click_handler};

mod about;
mod app_icon_settings;
mod appearance;
mod appearance_chat_width;
mod appearance_code_theme;
mod appearance_theme_picker;
mod appearance_themes;
mod attachment_cards;
mod attachment_picker;
mod backend_events;
mod bootstrap;
mod browser;
mod chrome;
mod cli_handoff;
mod components;
mod composer_actions;
mod composer_attachments;
mod composer_controls;
mod composer_highlight;
mod composer_history;
mod composer_render;
mod composer_stack;
mod config_editor_copy;
mod config_search;
mod configuration;
mod configuration_render;
mod context_format;
mod curated;
mod custom_section_dialog;
mod diagnostics;
mod exec_controls;
mod full_access_confirm;
mod goal;
mod ids;
mod interaction_render;
mod launch_bounds;
mod licenses;
mod login_items;
mod menu_bar;
mod motion;
mod navigation;
mod navigation_history;
use motion::{NavigationFadeExt as _, NavigationMotion};
mod output_viewer;
mod overlays;
mod palette;
mod palette_render;
mod pane_target;
mod plan_pane_state;
use pane_target::{PaneTarget, pane_link};
use plan_pane_state::PlanPaneState;
mod pinned;
mod project_tags;
mod prompt_confirm;
mod queue;
mod quit_confirm;
mod resize;
mod root_render;
mod running_confirm;
mod runtime_items;
mod runtime_tool_output;
mod secret_store;
mod session_list_state;
mod session_nav;
mod session_options;
mod sessions;
mod settings;
mod settings_accessibility;
mod settings_computer_use;
mod settings_connections;
mod settings_diff;
mod settings_local_models;
mod settings_notifications;
mod settings_vtcode;
mod shared_preferences;
mod shortcuts;
mod shortcuts_render;
mod side_pane;
mod sidebar;
mod sidebar_organization_ui;
mod skills_consent;
mod storage;
mod submit;
mod tabs;
#[cfg(test)]
use session_list_state::FixedRowSizeCache;
use session_list_state::SessionListState;
mod interaction_panel_state;
use interaction_panel_state::InteractionPanelState;
mod config_page_state;
use config_page_state::ConfigPageState;
mod prompt_queue_state;
mod thread_lanes;
use prompt_queue_state::PromptQueueState;
use thread_lanes::ThreadLanes;
mod session_load_state;
use session_load_state::SessionLoadState;
mod app_update_state;
use app_update_state::AppUpdateState;
mod tag_panel_state;
use tag_panel_state::TagPanelState;
mod attachment_panel_state;
use attachment_panel_state::AttachmentPanelState;
mod shortcut_editor_state;
use shortcut_editor_state::ShortcutEditorState;
mod goal_bar_state;
use goal_bar_state::GoalBarState;
mod trust_panel_state;
use trust_panel_state::TrustPanelState;
mod about_panel_state;
use about_panel_state::AboutPanelState;
mod diagnostics_panel_state;
use diagnostics_panel_state::DiagnosticsPanelState;
mod settings_selects_state;
use settings_selects_state::SettingsSelectsState;
mod appearance_controls_state;
use appearance_controls_state::AppearanceControlsState;
mod theme_picker_state;
use theme_picker_state::ThemePickerState;
mod pane_layout_state;
use pane_layout_state::PaneLayoutState;
mod palette_panel_state;
use palette_panel_state::PalettePanelState;
mod turn_lifecycle_state;
use turn_lifecycle_state::TurnLifecycleState;
mod restored_history_state;
use restored_history_state::RestoredHistoryState;
mod submission_drafts_state;
use submission_drafts_state::SubmissionDraftsState;
mod settings_page_state;
use settings_page_state::SettingsPageState;
mod workspace_selection_state;
use workspace_selection_state::WorkspaceSelectionState;
mod confirm_dialogs_state;
use confirm_dialogs_state::ConfirmDialogsState;
mod route_navigation_state;
use route_navigation_state::RouteNavigationState;
mod transcript_view_state;
use transcript_view_state::TranscriptViewState;
mod activity_pane_state;
mod agent_view_state;
mod file_menu;
mod file_tree;
mod files_pane_state;
mod task_actions;
mod terminal_pane_state;
mod web_control;
mod web_float;
mod web_pane_state;
use activity_pane_state::{ActivityKey, ActivityPaneState};
use files_pane_state::FilesPaneState;
use terminal_pane_state::TerminalPaneState;
use web_pane_state::WebPaneState;
mod side_pane_state;
use side_pane_state::{SidePanePlacement, SidePaneState, SidePaneTab};
mod recorded_changes;
mod review_comparison;
mod review_file_load;
mod review_screen_state;
use review_screen_state::ReviewScreenState;
mod composer_panel_state;
use composer_panel_state::ComposerPanelState;
mod transcript_activity;
use transcript_activity::{TRACKER_INLINE_MAX_ROWS, render_task_line, tracker_current_index};
mod transcript_changes_card;
mod transcript_command;
mod transcript_nav;
mod transcript_notice;
mod transcript_render;
mod turn_undo;
mod typography;
mod updates;
mod workspace;
mod workspace_picker;
use workspace_picker::{
    MAX_INLINE_PROJECT_ROWS, PINNED_NAMESPACE, WorkspacePickerSurface, WorkspaceRowClick, WorkspaceRowPin,
    inline_projects, recent_workspace_list, workspace_picker_popover,
};
mod workspace_review;
mod workspace_trust;
use super::localization::{UiLanguageOption, UiLanguageSelectState};
#[cfg(test)]
use backend_events::*;
pub(crate) use bootstrap::run;
#[cfg(test)]
use bootstrap::{dispatch_handoff_links, init_keybindings, open_or_activate_main_window};
pub(super) use components::desktop_ghost_button;
use components::*;
use launch_bounds::{active_screen_frame, desktop_window_options, reduced_transparency_requested};
use palette::*;
use queue::*;
use resize::{PaneResize, ResizeEdge};
use running_confirm::RunningSwitch;
use runtime_items::*;
use sessions::*;
use transcript_nav::*;
use typography::FontTarget;
mod view_extras;
pub(super) use view_extras::*;
use workspace_review::WorkspaceReviewState;
use workspace_trust::WorkspaceTrustConfirmState;

const MAX_UI_EVENTS_PER_TICK: usize = 64;
/// Events of a parked thread applied per tick when it returns, more than live
/// ones because the user waits for the end of them.
const MAX_REPLAY_EVENTS_PER_TICK: usize = 1024;
const DEFAULT_UI_FONT_SIZE: f32 = 16.;

const SESSION_ROW_HEIGHT: f32 = 36.;
/// Palette panel id; the focus trap targets the same element.
const COMMAND_PALETTE_ELEMENT_ID: &str = "command-palette";
/// The single zen toggle slot: one title-bar trailing id shared by the
/// enter/exit states across modes, so the button never moves when toggled.
const ZEN_MODE_TOGGLE_ELEMENT_ID: &str = "zen-mode-toggle";

fn service_reconnect_guidance(has_retained_submission: bool) -> String {
    if has_retained_submission {
        rust_i18n::t!("app.service.reconnect_with_draft").to_string()
    } else {
        rust_i18n::t!("app.service.reconnect_plain").to_string()
    }
}

mod auth_guidance;
use auth_guidance::*;

/// Pane-width drag bounds, shared with the preferences clamp.
const MIN_PANE_WIDTH: f32 = preferences::MIN_PANE_WIDTH;
const MAX_PANE_WIDTH: f32 = preferences::MAX_PANE_WIDTH;

/// Window toolbar height. Left-side navigation content starts below this
/// line so it clears the macOS traffic lights while the sidebar surface
/// itself still spans the full window height.
///
/// macOS traffic-light anchor (see `desktop_window_options`): the lights sit
/// at (16, 17) and are at most 14px tall, so they center on the 48px toolbar.
/// The first one starts where the rail's 16px glyphs start, on one spine.
/// Windowed zen hides the toolbar that otherwise owns this zone, so the
/// zen drag strip owns it instead and every route starts below the lights
/// instead of floating them over its corner.
const TRAFFIC_LIGHT_X: f32 = (NAVIGATION_RAIL_WIDTH - 16.) / 2.;
const TRAFFIC_LIGHT_Y: f32 = 17.;
/// Window x where title-bar content may start on macOS: the three lights span
/// 60px, plus one 12px group gap. Fixed pixels, like the lights themselves.
const TRAFFIC_LIGHTS_CLEARANCE: f32 = TRAFFIC_LIGHT_X + 60. + 12.;
/// Height of the zen drag strip (see `render_zen_drag_strip`), which doubles
/// as the traffic-light clearance when the toolbar is hidden (windowed
/// zen): the lights end by y = 31, so 40px clears them.
/// Fixed pixels: this matches a platform window inset, not the rem scale.
/// Fullscreen hides the lights and cannot move, so no strip renders there.
const ZEN_DRAG_STRIP_HEIGHT: f32 = 40.;

/// Compact layout breakpoint: below this viewport width the sidebar yields
/// to its rail on every route, workspace included: at 600px a full sidebar
/// would starve the main column to ~274px and hide bar buttons underneath
/// it. The preference is untouched, so the sidebar returns on widen.
const NARROW_PANEL_BREAKPOINT: f32 = 900.;
/// Main-column width that keeps the title-bar speed tag. Below it the tag
/// collapses first, because it repeats the composer's model pill, and the
/// thread title keeps the room. The title itself truncates at any width.
const MAIN_COLUMN_DETAILS_BREAKPOINT: f32 = 760.;
/// Navigation rail width, shared with render_navigation.
const NAVIGATION_RAIL_WIDTH: f32 = 48.;
/// The rail plus its 1px divider: the room navigation always takes.
const NAVIGATION_LANE_WIDTH: f32 = NAVIGATION_RAIL_WIDTH + 1.;
/// Share of the window width the floating hover preview aims for, clamped by
/// the standard sidebar width bounds. The preview has no splitter while open,
/// so it scales with the window instead of inheriting a narrowly pinned width.
const PEEK_SIDEBAR_WIDTH_SHARE: f32 = 0.2;
/// Docked navigation never takes more than half of the viewport.
const SIDEBAR_MAX_VIEWPORT_SHARE: f32 = 0.5;
/// A compact-viewport peek may use most of the window because it floats.
const COMPACT_SIDEBAR_PEEK_VIEWPORT_SHARE: f32 = 0.9;
/// Space between the title bar and the first row of a navigation on the left.
/// The rail and the sidebar share it, so Home and New thread stay on one line.
const LEFT_NAVIGATION_TOP_INSET: f32 = 8.;
/// Upper bound for the sidebar resize handle beside expanded navigation.
/// Generous on purpose; the breakpoint margins absorb the slack.
const SIDEBAR_RESIZE_SLOP: f32 = 12.;
const TOOLBAR_HEIGHT: f32 = 48.;

/// Whether panels collapse for a narrow viewport. Shared by root layout
/// (sidebar rail) and chrome (title-bar budgets) so both agree on the
/// sidebar footprint for a given window.
fn compact_viewport(window: &Window) -> bool {
    window.viewport_size().width < px(NARROW_PANEL_BREAKPOINT)
}

/// Release a stored task slot without cancelling the task itself.
/// Dropping a [`Task`] cancels it, so a completion callback running
/// inside its own task must detach instead of dropping the handle:
/// the slot reads empty afterwards while the callback returns normally.
fn detach_task_slot<T>(slot: &mut Option<Task<T>>) {
    if let Some(task) = slot.take() {
        task.detach();
    }
}

mod actions;
pub(super) use actions::*;

struct DesktopView {
    focus_handle: FocusHandle,
    _focus_lost_subscription: Subscription,
    _home_focus_in_subscription: Subscription,
    _home_focus_out_subscription: Subscription,
    _window_bounds_subscription: Subscription,
    workspace: Option<PathBuf>,
    /// Composer state (prompt input, history recall, pill bounds, suggestion catalogs).
    pub(super) composer_panel: ComposerPanelState,
    /// Thread list state: loaded sessions and paging, open tabs, keyboard highlight, and threads-panel/browser list focus and scroll.
    pub(super) session_list: SessionListState,
    /// Interaction panel state: the pending service request, choice/answer staging, wizard step, and panel focus/scroll geometry.
    pub(super) interaction_panel: InteractionPanelState,
    /// CLI configuration page state: catalog snapshot and search, group paging, value and secret editors, and write flight state.
    pub(super) config_page: ConfigPageState,
    /// Prompt queue state: optimistic queued submissions, the service queue snapshot, steer receipts, and the inline queue editor.
    pub(super) prompt_queue: PromptQueueState,
    /// Shared single-line input for the inline queue-prompt editor.
    pub(super) queue_edit_input: Entity<InputState>,
    /// Enter-to-commit subscription for the shared queue edit input.
    pub(super) _queue_edit_subscription: Subscription,
    /// Threads that are open but not shown.
    pub(super) lanes: ThreadLanes,
    /// Session load and paging state: the in-flight session request, load task and generation, earlier-history paging, and restored output paging.
    pub(super) session_load: SessionLoadState,
    /// App update state: cached update status, check/install flight flags, live install progress, and release-notes banner visibility.
    pub(super) app_update: AppUpdateState,
    /// Project-tag sidebar state: filter popover, section disclosure, tag search, the tag manager with per-project editor, rename, and delete confirmation.
    pub(super) tag_panel: TagPanelState,
    /// Composer attachment state: staged attachments and thumbnails, the attachment picker overlay with its file tree and filter, and the load task.
    pub(super) attachment_panel: AttachmentPanelState,
    /// Keyboard-shortcut editor state: staged bindings, search input, key capture, status message, and edit mode.
    pub(super) shortcut_editor: ShortcutEditorState,
    /// Composer goal bar state: the latest goal snapshot and its arrival time, the 1s tick task, expansion, and the last notified state.
    pub(super) goal_bar: GoalBarState,
    /// Workspace trust state: the full-auto consent dialog, write flight, first-open prompt dedupe, wizard override, and trusted-folder list expansion.
    pub(super) trust_panel: TrustPanelState,
    /// About dialog, license viewer, and changelog sheet.
    pub(super) about_panel: AboutPanelState,
    /// Diagnostics checkup repairs, request flag, and notice.
    pub(super) diagnostics_panel: DiagnosticsPanelState,
    /// Settings preference dropdowns and the installed-app scan.
    pub(super) settings_selects: SettingsSelectsState,
    /// Effort and contrast sliders plus their focus stops.
    pub(super) appearance_controls: AppearanceControlsState,
    /// Light/dark theme grids, their scroll handles, and the theme editor.
    pub(super) theme_picker: ThemePickerState,
    /// Sidebar, Zen mode, pane widths, and splitter resizing.
    pub(super) pane_layout: PaneLayoutState,
    /// Command palette, its focus, and the prompt-history cache.
    pub(super) palette_panel: PalettePanelState,
    /// Active/finished turn ids, turn undo flights, and cancel state.
    pub(super) turn_lifecycle: TurnLifecycleState,
    /// Archived activity rows, restored timeline, and truncation flags.
    pub(super) restored_history: RestoredHistoryState,
    /// In-flight, first-session, and retained submission drafts.
    pub(super) submissions: SubmissionDraftsState,
    /// Settings tab, section fade, scroll positions, and focus stops.
    pub(super) settings_page: SettingsPageState,
    /// Native folder dialog, picker popover, and folder canonicalization.
    pub(super) workspace_selection: WorkspaceSelectionState,
    /// Full-access, skills consent, and running-switch confirmations.
    pub(super) confirm_dialogs: ConfirmDialogsState,
    /// Panel route history and the route and chat fades.
    pub(super) routes: RouteNavigationState,
    /// Transcript focus, hover, search matches, flash, and layout settling.
    pub(super) transcript_view: TranscriptViewState,
    /// Open workspace review, its focus stop, and scroll position.
    pub(super) review_screen: ReviewScreenState,
    /// Side pane tabs, visibility, width, and focus stops.
    pub(super) side_pane: SidePaneState,
    pub(super) activity: ActivityPaneState,
    pub(super) files_pane: FilesPaneState,
    pub(super) terminal_pane: TerminalPaneState,
    pub(super) web_pane: WebPaneState,
    pending_workspace: Option<PathBuf>,
    navigation_history: NavigationHistory,
    pending_navigation: Option<PendingNavigation>,
    backend: Option<BackendHandle>,
    event_rx: Receiver<BackendEvent>,
    event_tx: BackendEventSender,
    event_drain_task: Option<Task<()>>,
    selected_session_id: Option<String>,
    active_primary_agent_display: Option<ActivePrimaryAgentDisplay>,
    transcript: Transcript,
    message_scroller: Entity<MessageScrollerState>,
    /// Bounded tails for expanded transcript tool rows, keyed by row id and
    /// valid only at the stored transcript revision. `output_tail` scans up
    /// to 128 KB, so expanded rows resolve through `resolve_tool_tail`
    /// instead of recomputing per frame.
    tool_tail_cache: HashMap<String, ToolTailCacheEntry>,
    activity_digest_cache: ActivityDigestCache,
    pub(super) mention_files: Vec<String>,
    /// Whether `mention_files` reflects the workspace as last known, so the
    /// tree is not re-walked on every `@` trigger. Reset whenever the
    /// workspace or its files change.
    pub(super) mention_files_scanned: bool,
    /// In-flight background mention scan. The walk blocks for tens of
    /// milliseconds on large trees, so it runs off the UI thread; the
    /// token guards against a workspace switch landing stale results.
    pub(super) mention_scan_task: Option<Task<()>>,
    pub(super) mention_scan_token: u64,
    pub(super) output_viewer: Option<output_viewer::OutputViewer>,
    pub(super) output_viewer_trigger_focus: RefCell<HashMap<String, FocusHandle>>,
    running: bool,
    /// Whether the active turn has produced transcript content. Meaningful
    /// only while `running`: reset when a turn begins (submit, `TurnStarted`),
    /// set by content events. Stale `true` after a turn ends is unobserved
    /// because the pending row also requires `running`.
    turn_content_seen: bool,
    status: String,
    ui_progress_active: bool,
    /// Loading delegated/matrix tasks from the latest `matrix.updated`
    /// snapshot. Feeds the shared loading model (`background`), mirroring the
    /// CLI's local-agent loading count; reset on session switch and disconnect.
    background_activity_count: usize,
    /// Latest `tracker.updated` checklist snapshot. Feeds the inline
    /// transcript task block; reset on session switch and disconnect so
    /// another conversation cannot inherit it.
    tracker_snapshot: Option<vtcode_exec_events::tracker::TrackerSnapshot>,
    plan_pane: PlanPaneState,
    error: Option<String>,
    configuration: Option<ConfigurationSnapshot>,
    pending_permission_choice: Option<protocol::PermissionMode>,
    armed_running_switch: Option<RunningSwitch>,
    service_info: Option<protocol::InitializeResult>,
    question_answer: Entity<TextareaState>,
    theme_mode: ThemeMode,
    /// Disclosure state for the Workspace Pinned section. Pin data itself is
    /// persisted in `Preferences.pinned`, not here.
    pinned_section_expanded: bool,
    git_branch: Option<String>,
    /// Newest branch read; replacing it drops an older result.
    git_branch_task: Option<Task<()>>,
    storage: storage::StorageState,
    models: Vec<protocol::ModelInfo>,
    /// Mirrors `window.is_fullscreen()` for the native menu labels.
    menus_show_exit_full_screen: bool,
    cli_handoff: Option<CliHandoff>,
    /// Opens the terminal chosen for the handoff.
    cli_handoff_launch: Option<Task<()>>,
    last_usage: Option<vtcode_exec_events::Usage>,
    /// Tokens used and the budget they count against, from the runloop.
    context_usage: Option<(u64, u64)>,
    theme_id: String,
    preferences: preferences::Preferences,
    /// Cached login-item status. None means the launch query can still apply.
    login_item_status: Option<login_items::LoginItemStatus>,
    system_motion_baseline: bool,
    default_code_font: gpui_kit::SharedString,
    /// UI family that `apply_typography` last resolved, for the Appearance row.
    applied_ui_font: gpui_kit::SharedString,
}

#[cfg(test)]
mod tests;
