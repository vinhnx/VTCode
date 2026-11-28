//! Command palette state: the open palette entity and its kind, query, and
//! command groups, focus handling, and the prompt-history scope and
//! cross-thread recent-prompts cache the history palette searches.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `palette_panel`; field
/// doc comments carry the invariants.
pub(crate) struct PalettePanelState {
    /// Focus to restore when the palette closes, captured at open.
    pub(super) palette_return_focus: Option<FocusHandle>,
    /// Focus trap for the palette overlay.
    pub(super) palette_focus: FocusHandle,
    /// Open palette; `None` while closed. Opening another kind closes this one.
    pub(super) palette: Option<Entity<CommandState>>,
    /// Which palette is open (commands, go-to, search, models, ...).
    pub(super) palette_kind: PaletteKind,
    /// Tab stop for the prompt-history scope switcher; the Kit tabs inside it
    /// are not focusable on their own.
    pub(super) history_scope_focus: FocusHandle,
    /// Current query, reset on every open.
    pub(super) palette_query: gpui_kit::SharedString,
    /// History-palette search scope; kept across opens like the CLI picker.
    pub(super) history_scope: HistoryScope,
    /// Last cross-thread recent prompts from `session/recent-prompts`, merged
    /// under the live thread in the history palette so empty threads still
    /// offer history search. Refreshed on every palette open (async).
    pub(super) recent_prompts: Vec<protocol::RecentPrompt>,
    /// Scope the cache was fetched for; responses echo their scope so
    /// out-of-order arrivals after a scope change never mislabel rows.
    pub(super) recent_prompts_scope: Option<HistoryScope>,
    /// A recent-prompts request is in flight; guards against stacking one per
    /// keypress while the palette stays open.
    pub(super) recent_prompts_loading: bool,
    /// Grouped commands the open palette filters; rebuilt on open and when
    /// composer suggestions change the query.
    pub(super) palette_groups: PaletteGroups,
}

impl PalettePanelState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            palette_return_focus: None,
            palette_focus: cx.focus_handle(),
            palette: None,
            palette_kind: PaletteKind::Commands,
            history_scope_focus: cx.focus_handle().tab_stop(true),
            palette_query: gpui_kit::SharedString::default(),
            history_scope: HistoryScope::default(),
            recent_prompts: Vec::new(),
            recent_prompts_scope: None,
            recent_prompts_loading: false,
            palette_groups: Vec::new(),
        }
    }
}
