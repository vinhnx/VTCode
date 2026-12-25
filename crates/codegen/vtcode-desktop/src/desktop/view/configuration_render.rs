//! CLI configuration page, setting rows, and editor dialog renders.
use super::config_editor_copy::config_editor_copy_group;
use super::config_search::ConfigSearchCorpus;
use super::configuration::{
    CONFIG_GROUP_PAGE_SIZE, CliConfigurationProps, ConfigCatalogCache, ConfigCatalogGroup, ConfigValueKind,
    build_config_catalog_cache, config_target_label, setting_value_label,
};
use super::*;
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::select::Select;
use std::borrow::Cow;
use std::rc::Rc;

/// Cloned render inputs for the CLI configuration page (see
/// `NotificationSettingsProps` for the Kit-hosting rationale). The
/// catalog cache, snapshot, and scroll state cross as owned clones;
/// the search query and catalog resolution run in the content builder
/// from the input entity so capture stays a pure snapshot.
#[derive(Clone)]
pub(super) struct ConfigPageProps {
    pub(super) search_input: Entity<InputState>,
    // `Rc`-wrapped: the Kit item closure re-clones props on every Kit
    // render, so the large fields cross as shared pointers. The snapshot
    // is `Rc` on the view itself, so capture only bumps the refcount —
    // the 730-setting deep clone per settings render is gone.
    pub(super) catalog_cache: Option<Rc<ConfigCatalogCache>>,
    pub(super) epoch: u64,
    pub(super) snapshot: Option<Rc<protocol::ConfigSettingsSnapshot>>,
    pub(super) page_group: Option<String>,
    pub(super) cli: CliConfigurationProps,
    pub(super) server_version: Option<String>,
    pub(super) write_notice: Option<String>,
    pub(super) row_limit: usize,
    pub(super) can_reload: bool,
    pub(super) settings_scroll: ScrollHandle,
    pub(super) focus_handle: FocusHandle,
    curated: curated_overview::CuratedProps,
}

impl ConfigPageProps {
    /// Snapshot the view fields the config page reads. Both the legacy
    /// shell wrapper and the Kit adapter build props here.
    pub(super) fn capture(view: &DesktopView) -> Self {
        Self {
            search_input: view.config_page.config_search_input.clone(),
            catalog_cache: view.config_page.config_catalog_cache.clone().map(Rc::new),
            epoch: view.config_page.config_catalog_epoch,
            snapshot: view.config_page.cli_config_settings.clone(),
            page_group: view.config_page.config_page_group.clone(),
            cli: CliConfigurationProps::capture(view),
            server_version: view.service_info.as_ref().map(|info| info.server_version.clone()),
            write_notice: view.config_page.config_write_notice.clone(),
            row_limit: view.config_page.config_visible_row_limit,
            can_reload: view.can_reload_cli_settings(),
            settings_scroll: view.settings_page.settings_scroll.clone(),
            focus_handle: view.focus_handle.clone(),
            curated: curated_overview::CuratedProps::capture(view),
        }
    }
}

/// The grouped catalog for `query`. The cache is fresh on every production path
/// (refresh runs on each snapshot and query change); the cold-start fallback
/// keeps direct snapshot swaps correct without a second grouping
/// implementation, and never runs per keystroke.
fn resolve_catalog<'a>(
    cache: Option<&'a ConfigCatalogCache>,
    snapshot: Option<&protocol::ConfigSettingsSnapshot>,
    query: &str,
    epoch: u64,
) -> Option<Cow<'a, ConfigCatalogCache>> {
    if let Some(cached) = cache.filter(|cached| cached.is_fresh(query, epoch)) {
        return Some(Cow::Borrowed(cached));
    }
    snapshot.map(|snapshot| {
        let corpus = ConfigSearchCorpus::build(snapshot, epoch);
        Cow::Owned(build_config_catalog_cache(snapshot, &corpus, query, epoch))
    })
}

/// The group on screen: the overview until the user picks a group or searches,
/// then that group, or the first one that still has matches.
fn resolve_group<'a>(groups: &'a [ConfigCatalogGroup], picked: Option<&'a str>, searching: bool) -> Option<&'a str> {
    if !searching && picked.is_none_or(|group| group == curated::CURATED_GROUP_NAME) {
        return Some(curated::CURATED_GROUP_NAME);
    }
    picked
        .filter(|picked| groups.iter().any(|group| group.name == *picked))
        .or_else(|| groups.first().map(|group| group.name.as_str()))
}

impl DesktopView {
    /// Configuration content for the settings page: a fixed header, the group
    /// strip when the Settings navigation is not beside the page, and the
    /// scrolling rows. The settings shell owns the dialog role, focus tracking,
    /// and the typed editor overlay.
    pub(super) fn render_cli_config_page_content(
        props: ConfigPageProps,
        view: Entity<Self>,
        groups_rail: Option<AnyElement>,
        cx: &mut App,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let query = props.search_input.read(cx).value().trim().to_string();
        let searching = !query.is_empty();
        let catalog = resolve_catalog(props.catalog_cache.as_deref(), props.snapshot.as_deref(), &query, props.epoch);
        let catalog = catalog.as_deref();
        let groups: &[ConfigCatalogGroup] = catalog.map_or(&[], |catalog| catalog.groups.as_slice());
        let (total, editable_total, visible_count) =
            catalog.map_or((0, 0, 0), |catalog| (catalog.total, catalog.editable_total, catalog.visible_count));
        let selected = resolve_group(groups, props.page_group.as_deref(), searching);
        let counts = if searching {
            rust_i18n::t!(
                "app.configuration.match_summary",
                visible = visible_count,
                total = total,
                query = query.as_str()
            )
            .to_string()
        } else {
            rust_i18n::t!("app.configuration.editable_count", editable = editable_total, total = total).to_string()
        };

        let mut header = div()
            .id("cli-config-header")
            .test_support()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Input::new(&props.search_input)
                            .id("config-search")
                            .flex_1()
                            .min_w_0()
                            .small()
                            .aria_label(rust_i18n::t!("app.configuration.search_label").to_string())
                            .prefix(Icon::new(IconName::Search).size_4())
                            .cleanable(true),
                    )
                    .child(
                        desktop_secondary_button("open-config-file")
                            .label(rust_i18n::t!("app.configuration.open_file").to_string())
                            .accessibility_label(rust_i18n::t!("app.configuration.open_file_label").to_string())
                            .small()
                            .desktop_disabled(!props.curated.can_open)
                            .on_click({
                                let view = view.clone();
                                move |_, _: &mut Window, cx: &mut App| {
                                    view.update(cx, |view, cx| view.open_config_target_file(cx));
                                }
                            }),
                    )
                    .child(
                        desktop_secondary_button("reload-cli-config")
                            .label(rust_i18n::t!("app.configuration.reload").to_string())
                            .small()
                            .tooltip_with_action(
                                rust_i18n::t!("app.configuration.reload_tooltip").to_string(),
                                &ReloadCliSettings,
                                Some(key_context::DESKTOP),
                            )
                            .desktop_disabled(!props.can_reload)
                            .dispatches_desktop_action(ReloadCliSettings, props.focus_handle.clone()),
                    ),
            );
        let targets = [
            (protocol::ConfigTarget::User, "config-target-user"),
            (protocol::ConfigTarget::Workspace, "config-target-workspace"),
            (protocol::ConfigTarget::Project, "config-target-project"),
        ]
        .into_iter()
        .fold(div().flex().flex_wrap().items_center().gap_2().flex_shrink_0(), |row, (target, id)| {
            let selected = props.cli.target == target;
            let label = config_target_label(target);
            let accessibility = write_target_accessibility_label(&label, selected);
            row.child(
                desktop_ghost_button(id)
                    .label(label)
                    .accessibility_label(accessibility)
                    .desktop_selected(selected, &colors)
                    .small()
                    .desktop_disabled(!props.cli.can_edit)
                    .on_click({
                        let view = view.clone();
                        move |_, _: &mut Window, cx: &mut App| {
                            view.update(cx, |view, cx| view.set_cli_config_target(target, cx));
                        }
                    }),
            )
        });
        header = header.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(row_title(rust_i18n::t!("app.configuration.write_to").to_string(), &colors))
                .child(targets)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_right()
                        .text_size(themes::layout::typography::ROW)
                        .text_color(themes::muted_text(&colors))
                        .child(counts),
                ),
        );
        if let Some(notice) = props.write_notice.as_ref() {
            header = header.child(
                div()
                    .id("config-write-notice")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(notice.clone())
                    .text_sm()
                    .text_color(colors.foreground)
                    .child(notice.clone()),
            );
        }

        let curated_selected = props.cli.has_snapshot && selected == Some(curated::CURATED_GROUP_NAME);
        let body = if curated_selected {
            Self::render_config_content_frame_content(
                &props.settings_scroll,
                Self::render_curated_configuration_content(&props, view.clone(), cx),
            )
        } else {
            match (props.snapshot.as_deref(), selected) {
                (None, _) if !props.cli.has_workspace => Self::render_config_content_frame_content(
                    &props.settings_scroll,
                    centered_empty_state(
                        rust_i18n::t!("app.configuration.empty_workspace_title").to_string(),
                        rust_i18n::t!("app.configuration.empty_workspace_description").to_string(),
                        IconName::Folder,
                    )
                    .gap_3()
                    .child(
                        desktop_primary_button("choose-workspace-from-config")
                            .label(rust_i18n::t!("app.workspace.choose_folder").to_string())
                            .small()
                            .on_click({
                                let view = view.clone();
                                move |_, window: &mut Window, cx: &mut App| {
                                    view.update(cx, |view, cx| view.choose_workspace(window, cx));
                                }
                            }),
                    ),
                ),
                (None, _) => Self::render_config_content_frame_content(
                    &props.settings_scroll,
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(div().text_sm().text_color(colors.muted_foreground).child(shimmer_label(
                            "config-loading-label",
                            rust_i18n::t!("app.configuration.loading").to_string(),
                            colors.muted_foreground,
                            cx,
                        ))),
                ),
                (Some(_), None) => Self::render_config_content_frame_content(
                    &props.settings_scroll,
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            centered_empty_state(
                                rust_i18n::t!("app.configuration.empty_search_title").to_string(),
                                rust_i18n::t!("app.configuration.empty_search_hint").to_string(),
                                IconName::Search,
                            )
                            .gap_3()
                            .child(
                                desktop_ghost_button("clear-config-search")
                                    .label(rust_i18n::t!("app.configuration.clear_search").to_string())
                                    .small()
                                    .on_click({
                                        let view = view.clone();
                                        move |_, window: &mut Window, cx: &mut App| {
                                            view.update(cx, |view, cx| {
                                                view.set_config_search_query("", window, cx);
                                            });
                                        }
                                    }),
                            ),
                        )
                        .child(Self::render_config_page_footer_content(
                            &props.cli,
                            props.server_version.as_deref(),
                            &colors,
                        )),
                ),
                (Some(snapshot), Some(name)) => {
                    let catalog_group = catalog.and_then(|catalog| catalog.group(name));
                    let row_count = catalog_group.map_or(0, |group| group.indices.len());
                    let limit = props.row_limit.max(1);
                    let mut list = settings_group_box_untitled();
                    let mut shown = 0;
                    if let Some(catalog_group) = catalog_group {
                        for setting in catalog_group
                            .indices
                            .iter()
                            .filter_map(|index| snapshot.settings.get(*index))
                            .take(limit)
                        {
                            shown += 1;
                            list = list.child(Self::render_config_setting_row_content(
                                setting,
                                props.cli.can_edit,
                                view.clone(),
                                &colors,
                            ));
                        }
                    }
                    if row_count > shown {
                        list = list.child(
                            div().pt_2().child(
                                desktop_ghost_button("config-show-more")
                                    .label(
                                        rust_i18n::t!("app.configuration.show_more", remaining = row_count - shown)
                                            .to_string(),
                                    )
                                    .accessibility_label(
                                        rust_i18n::t!(
                                            "app.configuration.show_more_label",
                                            shown = shown,
                                            total = row_count
                                        )
                                        .to_string(),
                                    )
                                    .small()
                                    .on_click({
                                        let view = view.clone();
                                        move |_, _: &mut Window, cx: &mut App| {
                                            view.update(cx, |view, cx| {
                                                view.config_page.config_visible_row_limit = view
                                                    .config_page
                                                    .config_visible_row_limit
                                                    .saturating_add(CONFIG_GROUP_PAGE_SIZE);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                        );
                    }
                    let status = if row_count > shown {
                        rust_i18n::t!("app.configuration.showing_summary", shown = shown, count = row_count).to_string()
                    } else {
                        rust_i18n::t!("app.configuration.total_settings", count = row_count).to_string()
                    };
                    let mut group = div().flex().flex_col().gap_2().child(section_label(name.to_owned(), &colors));
                    if let Some(description) =
                        catalog_group.and_then(|catalog_group| catalog_group.description.as_ref())
                    {
                        group = group.child(row_description(description.clone(), &colors));
                    }
                    group = group.child(
                        div()
                            .id("config-group-status")
                            .test_support()
                            .child(row_description(status, &colors)),
                    );
                    group = group.child(list);
                    group = group.child(Self::render_config_page_footer_content(
                        &props.cli,
                        props.server_version.as_deref(),
                        &colors,
                    ));
                    Self::render_config_content_frame_content(&props.settings_scroll, group)
                }
            }
        };

        div()
            .id("cli-config-page")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.configuration.title").to_string())
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_4()
            .child(header)
            .children(groups_rail)
            .child(body)
            .into_any_element()
    }

    /// Captures props and delegates to the App-context content builder.
    /// `nav_beside` says whether the Settings navigation already lists the groups.
    pub(super) fn render_cli_config_page(&self, nav_beside: bool, cx: &mut Context<Self>) -> AnyElement {
        let rail = if nav_beside {
            None
        } else {
            self.render_config_groups(false, cx)
        };
        let props = ConfigPageProps::capture(self);
        let view = cx.entity();
        Self::render_cli_config_page_content(props, view, rail, cx)
    }

    /// The configuration groups. Nested, they hang under the Configuration row
    /// of the Settings navigation, with labels on that row's label edge;
    /// otherwise they form a strip that scrolls sideways above the rows. While
    /// searching, each group carries its match count, so the spread of results
    /// reads at a glance. `None` when there is nothing to choose between.
    pub(super) fn render_config_groups(&self, nested: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = cx.theme().colors;
        let page = &self.config_page;
        let query = page.config_search_input.read(cx).value().trim().to_string();
        let searching = !query.is_empty();
        let catalog = resolve_catalog(
            page.config_catalog_cache.as_ref(),
            page.cli_config_settings.as_deref(),
            &query,
            page.config_catalog_epoch,
        )?;
        let groups = catalog.groups.as_slice();
        if groups.is_empty() {
            return None;
        }
        let selected = resolve_group(groups, page.config_page_group.as_deref(), searching);
        let entry = |id: String, label_id: String, name: String, label: String| {
            let active = selected == Some(name.as_str());
            desktop_ghost_button(id)
                .accessibility_label(label.clone())
                .child(
                    div()
                        .id(label_id)
                        .test_support()
                        .when(nested, |label| label.w_full())
                        .min_w_0()
                        .truncate()
                        .when(!active, |label| label.text_color(themes::muted_text(&colors)))
                        .child(label),
                )
                .small()
                .rounded_lg()
                .flex_shrink_0()
                .when(nested, |button| button.w_full().pl(themes::layout::settings::NAV_LABEL_INSET).justify_start())
                .desktop_selected(active, &colors)
                .press_when_clipped(!self.modal_open())
                .on_click(cx.listener(move |view, _, _, cx| view.select_config_group(name.clone(), cx)))
        };
        let overview = (!searching).then(|| {
            entry(
                "config-category-curated".into(),
                "config-category-label-curated".into(),
                curated::CURATED_GROUP_NAME.into(),
                rust_i18n::t!("app.configuration.overview_group").to_string(),
            )
        });
        let entries = groups.iter().map(|group| {
            let name = group.name.clone();
            let label = if searching {
                format!("{name} ({})", group.indices.len())
            } else {
                name.clone()
            };
            entry(format!("config-category-{name}"), format!("config-category-label-{name}"), name, label)
        });
        let rail = div()
            .id("config-rail")
            .when(!nested, |rail| rail.lock_scroll_axis())
            .test_support()
            .role(gpui_kit::Role::Navigation)
            .aria_label(rust_i18n::t!("app.configuration.groups").to_string())
            .w_full()
            .flex_shrink_0()
            .flex()
            .gap_0p5()
            .children(overview)
            .children(entries);
        Some(if nested {
            rail.flex_col().into_any_element()
        } else {
            rail.track_scroll(&page.config_rail_scroll)
                .overflow_x_scroll()
                .into_any_element()
        })
    }

    /// Open one configuration group from its first row.
    fn select_config_group(&mut self, name: String, cx: &mut Context<Self>) {
        self.config_page.config_page_group = Some(name);
        self.config_page.config_visible_row_limit = CONFIG_GROUP_PAGE_SIZE;
        self.settings_page.settings_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Shared scroll frame for the configuration content column: one
    /// scrollable region keeps the header fixed while the catalog, empty
    /// states, and trailing notes share the remaining height.
    fn render_config_content_frame_content(scroll: &ScrollHandle, child: impl IntoElement) -> AnyElement {
        scroll_column_flex("cli-config-page-content", scroll, child).into_any_element()
    }

    /// One value-first setting row: title and live value on stable lanes,
    /// the description beneath, path and provenance last. Boolean rows toggle
    /// in place; every other editable row opens the typed editor dialog.
    fn render_config_setting_row_content(
        setting: &protocol::ConfigSetting,
        can_edit: bool,
        view: Entity<Self>,
        colors: &gpui_kit::component::theme::ThemeColor,
    ) -> AnyElement {
        let label = setting.label.as_deref().unwrap_or(&setting.path).to_owned();
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().child(row_title(label.clone(), colors)));
        let switch = setting.value.is_boolean() && setting.editable;
        if setting.value.is_null() {
            header = header.child(
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child(rust_i18n::t!(i18n::CONFIGURATION_UNSET).to_string()),
            );
        } else if !switch {
            // A switch already shows its state; every other row spells it out.
            let overridden = configuration::config_value_state(setting) == configuration::ConfigValueState::Overridden;
            header = header.child(
                div()
                    .flex_shrink_0()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .when(overridden, |value| value.font_semibold())
                    .text_color(colors.foreground)
                    .child(setting_value_label(setting)),
            );
        }
        if switch {
            let path = setting.path.clone();
            let enabled = setting.value.as_bool().unwrap_or(false);
            header = header.child(
                gpui_kit::component::switch::Switch::new(format!("config-toggle-{path}"))
                    .small()
                    .checked(enabled)
                    .disabled(!can_edit)
                    .when(can_edit, |switch| switch.cursor_pointer())
                    .accessibility_label(label.clone())
                    .tooltip(switch_tooltip(enabled))
                    .on_click({
                        let view = view.clone();
                        move |enabled: &bool, _: &mut Window, cx: &mut App| {
                            view.update(cx, |view, cx| {
                                view.save_cli_config_value(path.clone(), Value::Bool(*enabled), cx);
                            });
                        }
                    }),
            );
        } else if setting.editable {
            let path = setting.path.clone();
            header = header.child(
                desktop_ghost_button(format!("config-edit-{path}"))
                    .label(rust_i18n::t!("app.configuration.edit").to_string())
                    .accessibility_label(
                        rust_i18n::t!("app.configuration.edit_target", target = setting.path.as_str()).to_string(),
                    )
                    .small()
                    .desktop_disabled(!can_edit)
                    .on_click({
                        let view = view.clone();
                        move |_, window: &mut Window, cx: &mut App| {
                            view.update(cx, |view, cx| view.open_cli_config_editor(path.clone(), window, cx));
                        }
                    }),
            );
        } else {
            header = header.child(
                Tag::secondary()
                    .outline()
                    .small_floor()
                    .child(rust_i18n::t!("app.configuration.reference_only").to_string()),
            );
        }
        let meta = configuration::config_setting_meta(setting);
        let mut row = div()
            .id(format!("config-row-{}", setting.path))
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .child(header);
        if let Some(description) = setting.description.as_ref() {
            row = row.child(row_description(description.clone(), colors));
        }
        row = row.child(div().text_xs().text_color(colors.muted_foreground).child(meta));
        let path = setting.path.clone();
        row.context_menu(move |menu, _, _| {
            menu.menu("Copy setting path", Box::new(configuration::CopyConfigPath { path: path.clone().into() }))
                .menu("Copy value", Box::new(configuration::CopyConfigValue { path: path.clone().into() }))
        })
        .into_any_element()
    }

    /// Writer, omission, and reset notes trailing the configuration list.
    /// Reset stays a terminal command: the desktop protocol exposes no
    /// destructive layer reset, so the page documents the CLI instead.
    fn render_config_page_footer_content(
        cli: &CliConfigurationProps,
        server_version: Option<&str>,
        colors: &gpui_kit::component::theme::ThemeColor,
    ) -> AnyElement {
        let mut notes = vec![rust_i18n::t!("app.configuration.save_note").to_string()];
        if let Some(version) = server_version {
            notes.insert(0, rust_i18n::t!("app.configuration.current_version", version = version).to_string());
        }
        if cli.has_snapshot {
            if cli.omitted_sensitive > 0 {
                notes.push(rust_i18n::t!("app.configuration.credential_note").to_string());
            }
            if cli.omitted_large > 0 || cli.omitted_limit > 0 {
                notes.push(rust_i18n::t!("app.configuration.omitted_large_note").to_string());
            }
            if cli.read_only_count > 0 {
                notes.push(rust_i18n::t!("app.configuration.read_only_note", count = cli.read_only_count).to_string());
            }
        }
        // No rule above the notes: the trailing air (gap_2 under the list
        // card, gap_4 on the curated page) owns the boundary, matching the
        // Kit footer rhythm.
        let mut footer = div().id("cli-config-footer").test_support().w_full().flex().flex_col().gap_1();
        for note in notes {
            footer = footer.child(div().text_xs().text_color(colors.muted_foreground).child(note));
        }
        footer = footer.child(
            div()
                .id("config-reset-hint")
                .test_support()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(rust_i18n::t!("app.configuration.reset_hint").to_string()),
        );
        footer.into_any_element()
    }

    pub(super) fn render_cli_configuration_content(
        props: &CliConfigurationProps,
        view: Entity<Self>,
        cx: &mut App,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let mut group =
            settings_group_box(rust_i18n::t!("app.configuration.cli_configuration").to_string(), &cx.theme().colors);
        group = group.intro(div().text_sm().child(if props.has_snapshot {
            rust_i18n::t!(
                "app.configuration.editable_summary",
                editable = props.editable_count,
                count = props.setting_count
            )
            .to_string()
        } else if props.has_workspace {
            rust_i18n::t!("app.configuration.loading").to_string()
        } else {
            rust_i18n::t!("app.configuration.choose_workspace").to_string()
        }));

        let target_buttons = [
            protocol::ConfigTarget::User,
            protocol::ConfigTarget::Workspace,
            protocol::ConfigTarget::Project,
        ]
        .into_iter()
        .fold(div().flex().flex_wrap().items_center().gap_2(), |row, target| {
            let selected = props.target == target;
            let label = config_target_label(target);
            let accessibility = write_target_accessibility_label(&label, selected);
            row.child(
                desktop_ghost_button(match target {
                    protocol::ConfigTarget::User => "config-target-user",
                    protocol::ConfigTarget::Workspace => "config-target-workspace",
                    protocol::ConfigTarget::Project => "config-target-project",
                })
                .label(label)
                .accessibility_label(accessibility)
                .desktop_selected(selected, &colors)
                .small()
                .desktop_disabled(!props.can_edit)
                .on_click({
                    let view = view.clone();
                    move |_, _: &mut Window, cx: &mut App| {
                        view.update(cx, |view, cx| view.set_cli_config_target(target, cx));
                    }
                }),
            )
        });

        group = group.intro(target_buttons).intro(
            div().flex().child(
                desktop_secondary_button("browse-cli-config")
                    .label(rust_i18n::t!("app.configuration.browse_all").to_string())
                    .accessibility_label(rust_i18n::t!("app.configuration.browse_all_label").to_string())
                    .desktop_disabled(!props.has_snapshot || !props.can_edit)
                    .on_click({
                        let view = view.clone();
                        move |_, window: &mut Window, cx: &mut App| {
                            view.update(cx, |view, cx| view.open_cli_config_palette(window, cx));
                        }
                    }),
            ),
        );

        let mut note = rust_i18n::t!("app.configuration.save_note").to_string();
        if props.has_snapshot {
            if props.omitted_sensitive > 0 {
                note.push(' ');
                note.push_str(rust_i18n::t!("app.configuration.credential_note").as_ref());
            }
            if props.omitted_large > 0 || props.omitted_limit > 0 {
                note.push(' ');
                note.push_str(rust_i18n::t!("app.configuration.omitted_large_note").as_ref());
            }
            let read_only = props.read_only_count;
            if read_only > 0 {
                note.push(' ');
                note.push_str(rust_i18n::t!("app.configuration.read_only_note", count = read_only).as_ref());
            }
        }
        group = group.footer(note);
        accessible_group_box(
            "cli-configuration-group",
            rust_i18n::t!("app.configuration.cli_configuration").to_string(),
            group,
        )
    }

    pub(super) fn render_cli_config_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = self.config_page.config_editor.as_ref() else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors;
        let format_hint = match editor.kind {
            ConfigValueKind::Boolean => rust_i18n::t!("app.configuration.format_boolean").to_string(),
            ConfigValueKind::String => rust_i18n::t!("app.configuration.format_text").to_string(),
            ConfigValueKind::Integer => rust_i18n::t!("app.configuration.format_integer").to_string(),
            ConfigValueKind::Float => rust_i18n::t!("app.configuration.format_float").to_string(),
            ConfigValueKind::Array => rust_i18n::t!("app.configuration.format_array").to_string(),
            ConfigValueKind::Object => rust_i18n::t!("app.configuration.format_object").to_string(),
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            // The scrim covers the settings panel, so it takes its corners.
            .rounded_xl()
            .bg(modal_scrim(&colors))
            // Scrim dismissal, guarded for edited values; the press stops
            // here so the settings gutter never sees it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.request_config_editor_dismiss(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id("cli-config-editor")
                    .lock_scroll_axis()
                    .test_support()
                    // Card presses stop here so the scrim only sees true
                    // outside presses.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .role(gpui_kit::Role::Dialog)
                    .aria_label(
                        rust_i18n::t!("app.configuration.edit_title_for", path = editor.path.as_str()).to_string(),
                    )
                    .w(px(620.))
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_5()
                    .rounded_xl()
                    .bg(colors.secondary)
                    .shadow_lg()
                    .track_focus(&self.config_page.config_editor_focus)
                    .child(
                        DialogHeader::new()
                            .child(DialogTitle::new().child(rust_i18n::t!("app.configuration.edit_title").to_string()))
                            .child(DialogDescription::new().child(editor.path.clone())),
                    )
                    .child(div().text_xs().text_color(colors.muted_foreground).child(
                        if editor.option_select.is_some() {
                            rust_i18n::t!("app.configuration.choose_one_value").to_string()
                        } else {
                            format_hint
                        },
                    ))
                    .when_some(editor.option_select.as_ref(), |dialog, state| {
                        dialog.child(
                            Select::new(state)
                                .id("cli-config-option-select")
                                .placeholder(rust_i18n::t!("app.configuration.choose_value").to_string())
                                .accessibility_label(
                                    rust_i18n::t!("app.configuration.value_for", target = editor.path.as_str())
                                        .to_string(),
                                )
                                .menu_max_h(px(320.))
                                .w_full(),
                        )
                    })
                    .when(editor.option_select.is_none(), |dialog| {
                        dialog.child(
                            Textarea::new(&self.config_page.config_value_input)
                                .aria_label(
                                    rust_i18n::t!("app.configuration.value_for", target = editor.path.as_str())
                                        .to_string(),
                                )
                                .cursor_text()
                                .bg(colors.popover)
                                .rounded_md()
                                .px_3()
                                .py_2()
                                .w_full(),
                        )
                    })
                    .when_some(self.config_page.config_editor_error.as_ref(), |dialog, error| {
                        dialog.child(
                            div()
                                .id("cli-config-save-error")
                                .test_support()
                                .role(gpui_kit::Role::Alert)
                                .aria_label(error.clone())
                                .text_sm()
                                .text_color(colors.danger)
                                .child(error.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap_2()
                            .child(config_editor_copy_group(&editor.path, cx))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        desktop_secondary_button("cancel-cli-config-edit")
                                            .label(rust_i18n::t!(i18n::CONFIGURATION_CANCEL).to_string())
                                            .on_click(cx.listener(|view, _, window, cx| {
                                                view.close_cli_config_editor(window, cx)
                                            })),
                                    )
                                    .child(
                                        desktop_primary_button("save-cli-config-edit")
                                            .desktop_disabled(
                                                self.config_page.config_write_pending || !self.can_edit_cli_settings(),
                                            )
                                            .label(if self.config_page.config_write_pending {
                                                rust_i18n::t!("app.configuration.saving").to_string()
                                            } else {
                                                rust_i18n::t!("app.configuration.save_reload").to_string()
                                            })
                                            .on_click(cx.listener(|view, _, window, cx| {
                                                view.submit_cli_config_edit(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .focus_trap("cli-config-editor-trap", &self.config_page.config_editor_focus),
            )
            .navigation_fade("cli-config-editor-fade", true, false, cx.theme())
            .into_any_element()
    }
}

fn write_target_accessibility_label(label: &str, selected: bool) -> String {
    let suffix = if selected {
        rust_i18n::t!("app.configuration.selected_suffix").to_string()
    } else {
        String::new()
    };
    rust_i18n::t!("app.configuration.write_target_label", label = label, suffix = suffix).to_string()
}

fn switch_tooltip(enabled: bool) -> String {
    if enabled {
        rust_i18n::t!("app.configuration.turn_off").to_string()
    } else {
        rust_i18n::t!("app.configuration.turn_on").to_string()
    }
}

mod curated_overview;
