use super::*;
use crate::desktop::localization::UiLanguage;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SettingsTab {
    VtCode,
    Appearance,
    Accessibility,
    Shortcuts,
    Connections,
    LocalModels,
    Notifications,
    Storage,
    ComputerUse,
    About,
}

/// One entry in the settings navigation: the ten tabs plus the CLI
/// configuration page. This is the single ordering source for the navigation,
/// keyboard cycling, and index-to-page dispatch, so a reorder cannot desync one
/// from another. About is deliberately last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsPage {
    Tab(SettingsTab),
    Configuration,
}

/// Runs of related pages. Each run opens with exactly one non-page element (a
/// heading, or a rule before About), which [`SettingsPage::nav_child_index`]
/// relies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SettingsSection {
    /// How this app looks, sounds, and stores data.
    App,
    /// What the agent can reach and how it runs.
    Agent,
    About,
}

impl SettingsPage {
    pub(super) const ALL: [Self; 11] = [
        Self::Tab(SettingsTab::VtCode),
        Self::Tab(SettingsTab::Appearance),
        Self::Tab(SettingsTab::Accessibility),
        Self::Tab(SettingsTab::Shortcuts),
        Self::Tab(SettingsTab::Notifications),
        Self::Tab(SettingsTab::Storage),
        Self::Tab(SettingsTab::Connections),
        Self::Tab(SettingsTab::ComputerUse),
        Self::Tab(SettingsTab::LocalModels),
        Self::Configuration,
        Self::Tab(SettingsTab::About),
    ];

    const fn section(self) -> SettingsSection {
        match self {
            Self::Tab(
                SettingsTab::VtCode
                | SettingsTab::Appearance
                | SettingsTab::Accessibility
                | SettingsTab::Shortcuts
                | SettingsTab::Notifications
                | SettingsTab::Storage,
            ) => SettingsSection::App,
            Self::Tab(SettingsTab::Connections | SettingsTab::ComputerUse | SettingsTab::LocalModels)
            | Self::Configuration => SettingsSection::Agent,
            Self::Tab(SettingsTab::About) => SettingsSection::About,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Tab(tab) => tab.label(),
            Self::Configuration => rust_i18n::t!("app.configuration.page_title").to_string(),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Tab(tab) => tab.icon().map_or_else(vtcode_nav_mark, Icon::new),
            Self::Configuration => Icon::new(IconName::Settings2),
        }
    }

    /// Stable suffix for this page's element ids.
    fn slug(self) -> String {
        match self {
            Self::Tab(tab) => format!("{tab:?}").to_lowercase(),
            Self::Configuration => "configuration".to_owned(),
        }
    }

    /// Position among the navigation list's children, where each section's
    /// opening element takes a place of its own.
    fn nav_child_index(self, page_index: usize) -> usize {
        page_index + self.section() as usize + 1
    }
}

mod tabs;
impl DesktopView {
    pub(super) fn open_settings_search_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_palette_kind(PaletteKind::SettingsSearch, window, cx) {
            return;
        }

        let settings = SettingsTab::ALL
            .into_iter()
            .map(|tab| {
                let mut entry = command(tab.label(), PaletteAction::SelectSettingsTab(tab));
                entry.keywords = tab.search_keywords().iter().map(|keyword| (*keyword).to_owned()).collect();
                if tab == SettingsTab::VtCode {
                    entry.keywords.push(rust_i18n::t!(i18n::LICENSES_TITLE).to_string());
                }
                entry
            })
            .collect();
        let mut groups = vec![(rust_i18n::t!("app.settings.search.group_settings").to_string(), settings)];
        if let Some(snapshot) = self.config_page.cli_config_settings.as_ref() {
            let config_group = rust_i18n::t!("app.settings.search.group_cli_config").to_string();
            groups.extend(
                configuration::config_palette_groups(snapshot)
                    .into_iter()
                    .map(|(section, entries)| (format!("{config_group} · {section}"), entries)),
            );
        }
        self.show_palette(PaletteKind::SettingsSearch, groups, window, cx);
    }

    /// Unified full-screen settings: grouped navigation on the left, the
    /// selected page on the right. Below the shared breakpoint the navigation
    /// stacks above the page and shares the height.
    /// The dialog identity stays `Settings` in every language so reopening
    /// and assistive technology see one stable surface.
    pub(super) fn render_settings_page(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let title = rust_i18n::t!(i18n::SETTINGS_TITLE).to_string();
        let narrow = Self::settings_stack_vertically(window);
        let content = if self.palette_panel.palette_kind == PaletteKind::SettingsSearch
            && let Some(state) = self.palette_panel.palette.clone()
        {
            self.render_command_palette(state, window, cx)
        } else {
            let content = self.render_settings_content(narrow, window, cx);
            self.render_settings_section_motion(content, window, cx)
        };
        let heading = div()
            .id("settings-title")
            .test_support()
            .child(panel_title(title.clone(), &colors));
        // The X joins Escape, the bottom gutter, and toolbar Back as pointer
        // dismissal. All four share the same guard, so a staged edit still
        // prompts before close.
        let dismiss = desktop_dismiss_button("settings-dismiss", rust_i18n::t!("app.settings.close").to_string())
            .small()
            .on_click(cx.listener(|view, _, window, cx| {
                view.request_panel_dismiss(window, cx);
            }));
        dismissable_route_page_with_layout(
            div()
                .id("settings-panel")
                .test_support()
                .track_focus(&self.settings_page.settings_focus)
                // A press on the page background focuses the panel itself. A
                // focused control inside keeps its own arrow keys.
                .when(self.settings_page.settings_focus.is_focused(window), |panel| {
                    self.settings_page_keys(panel, window, cx)
                })
                .role(gpui_kit::Role::Dialog)
                .aria_label(title)
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .bg(colors.secondary)
                .text_sm()
                // The embedded search has no scrim: any other press inside
                // the panel dismisses it. The palette and its toggle button
                // keep their own mouse-downs, so neither ever dismisses it.
                // Inner presses stop here so the gutter only sees true
                // background presses.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| {
                        if view.palette_panel.palette.is_some()
                            && view.palette_panel.palette_kind == PaletteKind::SettingsSearch
                        {
                            view.close_palette(window, cx);
                        }
                        cx.stop_propagation();
                    }),
                )
                .map(|panel| {
                    if narrow {
                        panel
                            // The shared header row insets at `px_3`; one extra
                            // step lands the title on the `px_4` body spine.
                            .child(panel_header(div().pl_1().child(heading), dismiss))
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap_4()
                                    .px_4()
                                    .pb_4()
                                    .child(self.render_settings_navigation(None, window, cx))
                                    .child(pane_divider("settings-pane-divider", false, &colors))
                                    .child(
                                        // Stacked, the page gets twice the room of the list.
                                        div()
                                            .flex_1()
                                            .flex_grow(2.)
                                            .min_w_0()
                                            .min_h_0()
                                            .flex()
                                            .flex_col()
                                            .w_full()
                                            .child(content),
                                    ),
                            )
                    } else {
                        panel.child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .flex()
                                .child(self.render_settings_navigation(Some(heading.into_any_element()), window, cx))
                                .child(pane_divider("settings-pane-divider", true, &colors))
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_w_0()
                                        .min_h_0()
                                        .flex()
                                        .flex_col()
                                        .px_6()
                                        // No bottom inset: rows scroll to the edge.
                                        .pt_4()
                                        .child(content)
                                        // Last, so it stays above the page it closes.
                                        .child(div().absolute().top_3().right_3().child(dismiss)),
                                ),
                        )
                    }
                })
                .map(|panel| root_render::canvas::canvas_frame(panel, cx))
                .when(self.config_page.config_editor.is_some(), |panel| panel.child(self.render_cli_config_editor(cx))),
            cx,
            RoutePageLayout::FullWidth,
        )
        .into_any_element()
    }

    /// Fade between pages; [`Self::settings_page_index`] is the fade's key.
    fn render_settings_section_motion(
        &mut self,
        content: AnyElement,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let page_index = self.settings_page_index();
        let changed =
            self.settings_page
                .settings_motion
                .update(page_index, false, false, cx.background_executor().now());
        if changed {
            // Pages share one scroller; each opens at its top.
            self.settings_page.settings_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.settings_page
            .settings_motion
            .fade(div().flex_1().min_h_0().min_w_0().flex().flex_col().child(content), true, window, cx)
            .into_any_element()
    }

    /// Bind the keys that move between Settings pages to `surface`.
    fn settings_page_keys<E: InteractiveElement + FluentBuilder>(
        &self,
        surface: E,
        window: &Window,
        cx: &Context<Self>,
    ) -> E {
        surface
            .when(!self.capture_suppresses_bindings(window), |surface| surface.key_context(key_context::SETTINGS))
            .on_action(cx.listener(|view, _: &NextSettingsTab, window, cx| view.cycle_settings_tab(true, window, cx)))
            .on_action(
                cx.listener(|view, _: &PreviousSettingsTab, window, cx| view.cycle_settings_tab(false, window, cx)),
            )
            .on_action(
                cx.listener(|view, _: &OpenSettingsSearch, window, cx| view.open_settings_search_palette(window, cx)),
            )
            .on_action(cx.listener(|view, _: &OpenSettings, window, cx| view.toggle_settings(window, cx)))
            .on_action(cx.listener(|view, _: &FirstSettingsTab, window, cx| {
                view.select_settings_page_from_keyboard(0, window, cx)
            }))
            .on_action(cx.listener(|view, _: &LastSettingsTab, window, cx| {
                view.select_settings_page_from_keyboard(SettingsTab::PAGE_COUNT - 1, window, cx)
            }))
    }

    /// Settings navigation: shared search plus one button per page, in
    /// [`SettingsPage::ALL`] order under its section headings. `heading` is the
    /// surface title, which leads this column when it stands beside the page.
    fn render_settings_navigation(
        &self,
        heading: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let selected = self.settings_page_index();
        let beside_page = heading.is_some();
        let mut items = Vec::with_capacity(SettingsPage::ALL.len() + 3);
        let mut section = None;
        for (index, page) in SettingsPage::ALL.into_iter().enumerate() {
            if section != Some(page.section()) {
                section = Some(page.section());
                items.push(settings_section_opening(page.section(), &colors));
            }
            let active = index == selected;
            let slug = page.slug();
            // The open Configuration row lists its groups beneath it. Only that
            // page shows them, so they never shift another page's row index.
            let groups = (active && beside_page && self.config_page.config_page_open)
                .then(|| self.render_config_groups(true, cx))
                .flatten();
            items.push(
                desktop_ghost_button(format!("settings-nav-{slug}"))
                    .accessibility_label(page.label())
                    .child(nav_entry_content(
                        format!("settings-nav-label-{slug}"),
                        // The selected page is the one row at full strength.
                        page.icon().when(!active, |icon| icon.text_color(themes::muted_text(&colors))),
                        format!("settings-nav-icon-{slug}"),
                        page.label(),
                    ))
                    // One filled row marks the place: the open group, if any.
                    .map(|row| {
                        if groups.is_some() {
                            row.toggled(true)
                        } else {
                            row.desktop_selected(active, &colors)
                        }
                    })
                    .when(active, |row| row.font_medium())
                    .text_sm()
                    .px_2()
                    .rounded_lg()
                    .w_full()
                    .flex_shrink_0()
                    .justify_start()
                    .press_when_clipped(!self.modal_open())
                    .on_click(cx.listener(move |view, _, window, cx| view.select_settings_page(index, window, cx)))
                    .into_any_element(),
            );
            items.extend(groups);
        }
        let nav_scroll = &self.settings_page.settings_nav_scroll;
        div()
            .id("settings-navigation")
            .test_support()
            .track_focus(&self.settings_page.settings_navigation_focus)
            .map(|nav| self.settings_page_keys(nav, window, cx))
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.settings.categories").to_string())
            .aria_description(rust_i18n::t!("app.settings.categories_navigation_hint").to_string())
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_3()
            .when(beside_page, |nav| {
                nav.h_full()
                    .w(themes::layout::settings::NAV_WIDTH)
                    .max_w(gpui_kit::relative(themes::layout::settings::NAV_MAX_SHARE))
                    .px_3()
                    .pt_4()
                    .pb_4()
            })
            .when(!beside_page, |nav| nav.w_full().flex_1().min_h(themes::layout::settings::NAV_STACKED_MIN_HEIGHT))
            // Title, search glyph, headings, and page glyphs share one `px_2` spine.
            .children(heading.map(|heading| div().px_2().child(heading)))
            .child(
                desktop_secondary_button("settings-filter-search")
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(themes::muted_text(&colors))
                            .child(Icon::new(IconName::Search).size(nav_entry_icon_size()).flex_shrink_0())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(rust_i18n::t!("app.settings.search.button").to_string()),
                            ),
                    )
                    .accessibility_label(rust_i18n::t!("app.settings.search.button").to_string())
                    .tooltip_with_action(
                        rust_i18n::t!(i18n::SETTINGS_SEARCH_TITLE).to_string(),
                        &OpenSettingsSearch,
                        Some(key_context::DESKTOP),
                    )
                    .text_sm()
                    .px_2()
                    .rounded_lg()
                    .w_full()
                    .justify_start()
                    // Keep the press: the panel dismisses the search on any
                    // other mouse-down, so the click below toggles cleanly.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .dispatches_desktop_action(OpenSettingsSearch, self.focus_handle.clone()),
            )
            .child(
                // The rows are direct children of the scroller, so keyboard
                // selection can reveal one by its index.
                div()
                    .id("settings-nav-list")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .lock_scroll_axis()
                    .test_support()
                    .track_scroll(nav_scroll)
                    .overflow_y_scroll()
                    // Rows first: the scrollbar is a child too, and would
                    // otherwise shift every index.
                    .children(items)
                    .vertical_scrollbar(nav_scroll),
            )
            .into_any_element()
    }

    /// The selected page. Beside the navigation, its title stays put above the
    /// scrolling rows; stacked, the title scrolls away to leave room for them.
    fn render_settings_content(&self, narrow: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let label = SettingsPage::ALL
            .get(self.settings_page_index())
            .map(|page| page.label())
            .unwrap_or_default();
        let title = div()
            .id("settings-page-title")
            .test_support()
            .role(gpui_kit::Role::Heading)
            .aria_label(label.clone())
            .child(content_page_title(label, &colors));
        // Pages are prose and rows, which get hard to scan when a
        // label and its control drift apart, so the column is capped and sits
        // in the middle of a wide pane.
        let column = || {
            div()
                .w_full()
                .min_w_0()
                .max_w(themes::layout::settings::PAGE_MAX_WIDTH)
                .mx_auto()
        };
        if self.config_page.config_page_open {
            let page = self.render_cli_config_page(!narrow, cx);
            if narrow {
                return page;
            }
            // The page keeps its own toolbar above its scroller, so it fills
            // the same capped column instead of sharing the scroller below.
            return column()
                .id("settings-page-column")
                .test_support()
                .h_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_6()
                .child(title)
                .child(page)
                .into_any_element();
        }
        let page = match self.settings_page.settings_tab {
            SettingsTab::VtCode => self.render_vtcode_settings(cx),
            SettingsTab::Appearance => self.render_appearance_settings(cx),
            SettingsTab::Accessibility => self.render_accessibility_settings(cx),
            SettingsTab::Shortcuts => div()
                .id("keyboard-settings")
                .test_support()
                .child(self.render_shortcuts(window, cx))
                .into_any_element(),
            SettingsTab::Connections => self.render_connections_settings(cx),
            SettingsTab::LocalModels => self.render_local_models_settings(cx),
            SettingsTab::Notifications => self.render_notification_settings(cx),
            SettingsTab::Storage => self.render_storage_settings(cx),
            SettingsTab::ComputerUse => self.render_computer_use_settings(cx),
            SettingsTab::About => self.render_about_settings(cx),
        };
        let rows = column().id("settings-page-column").test_support().flex().flex_col().gap_4();
        let scroll = &self.settings_page.settings_scroll;
        if narrow {
            return scroll_column("settings-content", scroll, rows.child(title).child(page)).into_any_element();
        }
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_6()
            // The same trailing gutter as the scroller below, so both columns
            // center on one axis.
            .child(div().flex_shrink_0().pr_2().child(column().child(title)))
            .child(scroll_column("settings-content", scroll, rows.pb_8().child(page)))
            .into_any_element()
    }

    pub(super) fn set_ui_language(&mut self, language: UiLanguage, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences.ui_language() == language {
            return;
        }

        self.preferences.set_ui_language(language);
        super::super::localization::set_language(language);
        menu_bar::set_native_menus(cx, self.menus_show_exit_full_screen);
        let placeholder = rust_i18n::t!(i18n::COMPOSER_INPUT_PLACEHOLDER).to_string();
        self.composer_panel
            .composer
            .update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
        // Command rows cache their rendered labels. Drop that projection so a
        // subsequently opened palette reads the newly selected locale.
        self.clear_palette_state();
        self.preferences.save();
        cx.notify();
    }

    pub(super) fn set_file_open_destination(
        &mut self,
        destination: preferences::FileOpenDestination,
        cx: &mut Context<Self>,
    ) {
        // An explicit selection always persists, even when it matches the
        // effective default, so the saved file records the user's choice.
        self.preferences.set_file_open_destination(destination);
        self.preferences.save();
        cx.notify();
    }

    pub(super) fn set_navigation_on_right(&mut self, on_right: bool, cx: &mut Context<Self>) {
        if self.preferences.navigation_on_right() == on_right {
            return;
        }

        self.preferences.navigation_on_right = Some(on_right);
        self.save_preferences();
        cx.notify();
    }

    pub(super) fn set_navigation_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.preferences.navigation_visible() == visible {
            return;
        }

        self.preferences.navigation_visible = Some(visible);
        self.pane_layout.navigation_peek = false;
        self.save_preferences();
        cx.notify();
    }

    /// Whether the navigation stacks above the page instead of beside it.
    fn settings_stack_vertically(window: &Window) -> bool {
        window.viewport_size().width < px(NARROW_PANEL_BREAKPOINT)
    }

    /// Focus the settings navigation, where the page-switching keys live.
    pub(super) fn focus_settings_selection(&self, window: &mut Window, cx: &mut App) {
        self.settings_page.settings_navigation_focus.focus(window, cx);
    }

    pub(super) fn settings_page_index(&self) -> usize {
        let current = if self.config_page.config_page_open {
            SettingsPage::Configuration
        } else {
            SettingsPage::Tab(self.settings_page.settings_tab)
        };
        SettingsPage::ALL.iter().position(|page| *page == current).unwrap_or_default()
    }

    fn select_settings_page(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.update_settings_page(index, false, window, cx);
    }

    fn select_settings_page_from_keyboard(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.update_settings_page(index, true, window, cx);
    }

    fn update_settings_page(&mut self, index: usize, reveal: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = SettingsPage::ALL.get(index).copied() else {
            return;
        };
        if page == SettingsPage::Configuration {
            self.config_page.config_page_open = true;
            if reveal {
                self.settings_page
                    .settings_nav_scroll
                    .scroll_to_item(page.nav_child_index(index));
            }
            self.focus_settings_selection(window, cx);
            cx.notify();
            return;
        }
        let SettingsPage::Tab(tab) = page else {
            return;
        };
        self.select_settings_tab(tab);
        self.on_settings_tab_selected(tab, cx);
        if reveal {
            self.settings_page
                .settings_nav_scroll
                .scroll_to_item(page.nav_child_index(index));
        }
        self.focus_settings_selection(window, cx);
        cx.notify();
    }

    /// Per-tab first-open work shared by every path that lands on a tab
    /// (nav selection, palette, settings links): login-item state, the
    /// storage summary, and the About update check. Each request is
    /// pending/snapshot-gated, so repeat selection costs nothing.
    fn on_settings_tab_selected(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        if tab == SettingsTab::VtCode {
            self.refresh_login_item_status(cx);
        }
        if tab == SettingsTab::Storage {
            self.maybe_request_storage_summary(cx);
        }
        // The About page reads the cached release notes; ask for a status
        // only when launch never delivered one.
        if tab == SettingsTab::About {
            self.maybe_request_update_status();
        }
    }

    /// Land on `tab` from outside the settings surface (palette command,
    /// settings link): select it, run its first-open work, open the page,
    /// and focus the selection.
    pub(super) fn open_settings_tab(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        self.select_settings_tab(tab);
        self.on_settings_tab_selected(tab, cx);
        self.open_settings(window, cx);
        self.focus_settings_selection(window, cx);
        cx.notify();
    }

    fn cycle_settings_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = SettingsTab::PAGE_COUNT;
        let current = self.settings_page_index();
        let index = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        self.select_settings_page_from_keyboard(index, window, cx);
    }
}

/// What stands before the first page of `section`: its heading, or a rule before
/// About, which belongs to neither group.
fn settings_section_opening(section: SettingsSection, colors: &gpui_kit::component::theme::ThemeColor) -> AnyElement {
    let lane = div().flex_shrink_0().w_full();
    match section {
        SettingsSection::App => lane.pt_1().pb_1().child(nav_group_header(
            "settings-nav-group-app",
            rust_i18n::t!("app.settings.nav.group_app"),
            colors,
        )),
        SettingsSection::Agent => lane.pt_4().pb_1().child(nav_group_header(
            "settings-nav-group-agent",
            rust_i18n::t!("app.settings.nav.group_agent"),
            colors,
        )),
        SettingsSection::About => lane
            .py_2()
            .px_2()
            .child(div().id("settings-nav-group-divider").test_support().child(row_divider(colors))),
    }
    .into_any_element()
}

/// Kit-compatible switch handler: the `cx.listener` one-liner replacement
/// for plain boolean setters. The view handle updates outside render, so
/// the setter runs with full view context and no double-borrow.
pub(super) fn switch_action(
    view: &Entity<DesktopView>,
    set: fn(&mut DesktopView, bool, &mut Context<DesktopView>),
) -> impl Fn(&bool, &mut Window, &mut App) + use<> {
    let view = view.clone();
    move |checked: &bool, _: &mut Window, cx: &mut App| {
        view.update(cx, |view, cx| {
            set(view, *checked, cx);
        });
    }
}

#[cfg(test)]
mod tests;
