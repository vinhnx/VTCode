//! CLI configuration page state: catalog snapshot and search, group paging, value and secret editors, and write flight state.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `config_page`; field
/// doc comments carry the invariants.
pub(crate) struct ConfigPageState {
    pub(super) config_page_open: bool,
    pub(super) config_page_group: Option<String>,
    pub(super) config_rail_scroll: ScrollHandle,
    pub(super) cli_config_settings: Option<Rc<protocol::ConfigSettingsSnapshot>>,
    /// Memoized catalog grouping; refreshed on every snapshot/query change.
    /// `refresh_config_catalog` is the only writer besides tests.
    pub(super) config_catalog_cache: Option<configuration::ConfigCatalogCache>,
    /// Bumped on each catalog snapshot so the cache cannot go stale.
    pub(super) config_catalog_epoch: u64,
    /// Precomputed search haystacks, rebuilt only when the snapshot epoch
    /// changes so per-keystroke filtering allocates nothing.
    pub(super) config_search_corpus: Option<config_search::ConfigSearchCorpus>,
    /// Rows rendered for the selected group; the "Show more" control grows it.
    pub(super) config_visible_row_limit: usize,
    pub(super) config_target: protocol::ConfigTarget,
    pub(super) config_search_input: Entity<InputState>,
    pub(super) _config_search_subscription: Subscription,
    pub(super) config_value_input: Entity<TextareaState>,
    pub(super) config_editor: Option<configuration::ConfigEditor>,
    pub(super) config_editor_focus: FocusHandle,
    pub(super) config_editor_return_focus: Option<FocusHandle>,
    pub(super) config_editor_error: Option<String>,
    pub(super) config_write_pending: bool,
    pub(super) config_write_notice: Option<String>,
    pub(super) secret_input: Entity<InputState>,
    pub(super) secret_editor_error: Option<String>,
    pub(super) secret_save_pending: bool,
}

impl ConfigPageState {
    pub(super) fn new(
        cx: &mut Context<DesktopView>,
        config_search_input: Entity<InputState>,
        config_search_subscription: Subscription,
        config_value_input: Entity<TextareaState>,
        secret_input: Entity<InputState>,
    ) -> Self {
        Self {
            config_page_open: false,
            config_page_group: None,
            config_rail_scroll: ScrollHandle::default(),
            cli_config_settings: None,
            config_catalog_cache: None,
            config_catalog_epoch: 0,
            config_search_corpus: None,
            config_visible_row_limit: configuration::CONFIG_GROUP_PAGE_SIZE,
            config_target: protocol::ConfigTarget::Workspace,
            config_search_input,
            _config_search_subscription: config_search_subscription,
            config_value_input,
            config_editor: None,
            config_editor_focus: cx.focus_handle().tab_stop(true),
            config_editor_return_focus: None,
            config_editor_error: None,
            config_write_pending: false,
            config_write_notice: None,
            secret_input,
            secret_editor_error: None,
            secret_save_pending: false,
        }
    }
}
