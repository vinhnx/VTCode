//! Composer panel state: the prompt editor entity, its expansion and height
//! motion, inline history recall, trigger-pill geometry, and the slash
//! command / resource catalogs that feed composer suggestions. Extracted
//! from `DesktopView` as the second sub-entity cluster.

use std::cell::Cell;
use std::time::Instant;

use gpui_kit::component::input::EditorState;
use gpui_kit::{Entity, Subscription};
use vtcode_desktop_protocol as protocol;

use super::composer_highlight::SharedComposerHighlightStyles;
use super::composer_render::ComposerPillBounds;
use super::motion::ComposerHeightMotion;

/// Retained per-view composer state. Owned by `DesktopView` as
/// `composer_panel`; field doc comments carry the invariants.
pub(crate) struct ComposerPanelState {
    /// `EditorState` hosts the token highlighter and matches the other inputs.
    pub(super) composer: Entity<EditorState>,
    pub(super) composer_expanded: bool,
    /// Manual collapse override, retired in render once the draft fits again.
    pub(super) composer_collapse_override: Cell<bool>,
    /// Sampled rows easing the composer between its two surfaces.
    pub(super) composer_height_motion: ComposerHeightMotion,
    /// Theme-derived highlighter colors.
    pub(super) composer_highlight_styles: SharedComposerHighlightStyles,
    pub(super) _composer_subscription: Subscription,
    /// Last Escape with nothing to dismiss (CLI `Esc Esc` parity): a second
    /// press clears the composer draft only when the draft is unchanged since
    /// arming, so typing between the presses disarms the clear.
    pub(super) last_escape_press: Option<(Instant, gpui_kit::SharedString)>,
    /// Inline history-recall cursor (CLI Up/Down/Ctrl+P/N parity): index into
    /// [`super::DesktopView::prompt_history_entries`], `None` while editing live.
    pub(super) composer_history_index: Option<usize>,
    /// Live draft stashed when recall starts; restored when traversing back.
    pub(super) composer_history_stash: gpui_kit::SharedString,
    /// Pre-search draft stashed when reverse search opens; restored on cancel.
    pub(super) history_filter_stash: gpui_kit::SharedString,
    /// Window-space bounds of each composer trigger pill, captured at
    /// prepaint every frame so composer popups can anchor to the CTA that
    /// opened them (`anchored().attach`) while mounting at the composer
    /// panel level — mounting inside the pill subtree detaches the popup's
    /// focus trap and breaks keyboard navigation.
    pub(super) composer_pill_bounds: ComposerPillBounds,
    pub(super) composer_resources: Vec<protocol::ComposerResource>,
    pub(super) slash_commands: Vec<protocol::SlashCommandInfo>,
    pub(super) resources_loading: bool,
    pub(super) resources_loaded: bool,
    /// Take-latest text awaiting composer restore (applied with a window by
    /// `process_drained_event`).
    pub(super) pending_composer_restore: Option<String>,
}

impl ComposerPanelState {
    /// The editor entity, its highlighter styles, and the editor-event
    /// subscription are built by bootstrap, which holds the window and theme.
    pub(super) fn new(
        composer: Entity<EditorState>,
        composer_highlight_styles: SharedComposerHighlightStyles,
        composer_subscription: Subscription,
    ) -> Self {
        Self {
            composer,
            composer_expanded: false,
            composer_collapse_override: Cell::new(false),
            composer_height_motion: ComposerHeightMotion::default(),
            composer_highlight_styles,
            _composer_subscription: composer_subscription,
            last_escape_press: None,
            composer_history_index: None,
            composer_history_stash: gpui_kit::SharedString::from(""),
            history_filter_stash: gpui_kit::SharedString::from(""),
            composer_pill_bounds: ComposerPillBounds::default(),
            composer_resources: Vec::new(),
            slash_commands: Vec::new(),
            resources_loading: false,
            resources_loaded: false,
            pending_composer_restore: None,
        }
    }
}
