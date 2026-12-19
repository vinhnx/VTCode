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

/// One entry in the unified settings navigation: the ten tabs plus the CLI
/// configuration page. This is the single ordering source for the Kit sidebar,
/// the legacy nav, keyboard cycling, and index→page dispatch, so a reorder
/// cannot desync one surface from another. About is deliberately last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsPage {
    Tab(SettingsTab),
    Configuration,
}

impl SettingsPage {
    pub(super) const ALL: [Self; 11] = [
        Self::Tab(SettingsTab::VtCode),
        Self::Tab(SettingsTab::Appearance),
        Self::Tab(SettingsTab::Accessibility),
        Self::Tab(SettingsTab::Shortcuts),
        Self::Tab(SettingsTab::Connections),
        Self::Tab(SettingsTab::Notifications),
        Self::Tab(SettingsTab::Storage),
        Self::Tab(SettingsTab::ComputerUse),
        Self::Tab(SettingsTab::LocalModels),
        Self::Configuration,
        Self::Tab(SettingsTab::About),
    ];

    pub(super) const CONFIG_INDEX: usize = 9;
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

    /// Unified full-screen settings: left navigation over the nine tabs
    /// plus the CLI configuration entry, right content for the selection.
    /// The dialog identity stays `Settings` in every language so reopening
    /// and assistive technology see one stable surface.
    pub(super) fn render_settings_page(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let title = rust_i18n::t!(i18n::SETTINGS_TITLE).to_string();
        let content = self.render_settings_content(window, cx);
        // Compact layout below the shared breakpoint (see
        // NARROW_PANEL_BREAKPOINT): the nav stacks above the content and
        // shares the height, mirroring the config rail breakpoint.
        let narrow = Self::settings_use_legacy_layout(window);
        let content = if narrow
            && !(self.palette_panel.palette_kind == PaletteKind::SettingsSearch && self.palette_panel.palette.is_some())
        {
            self.render_settings_section_motion(self.settings_page_index(), content, window, cx)
        } else {
            content
        };
        dismissable_route_page_with_layout(
            div()
                .id("settings-panel")
                .test_support()
                .track_focus(&self.settings_page.settings_focus)
                .role(gpui_kit::Role::Dialog)
                .aria_label(title.clone())
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .rounded_xl()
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
                // Wide viewports host the Kit container instead of the
                // legacy navigation, so the panel carries the settings key
                // context and tab actions the nav owns in narrow mode.
                .when(!narrow && !self.capture_suppresses_bindings(window), |panel| {
                    panel.key_context(key_context::SETTINGS)
                })
                .when(!narrow, |panel| {
                    panel
                        .on_action(cx.listener(|view, _: &NextSettingsTab, window, cx| {
                            view.run_settings_panel_action(window, cx, |view, window, cx| {
                                view.cycle_settings_tab(true, window, cx)
                            })
                        }))
                        .on_action(cx.listener(|view, _: &PreviousSettingsTab, window, cx| {
                            view.run_settings_panel_action(window, cx, |view, window, cx| {
                                view.cycle_settings_tab(false, window, cx)
                            })
                        }))
                        .on_action(cx.listener(|view, _: &OpenSettingsSearch, window, cx| {
                            view.run_settings_panel_action(window, cx, |view, window, cx| {
                                view.open_settings_search_palette(window, cx)
                            })
                        }))
                        .on_action(cx.listener(|view, _: &OpenSettings, window, cx| {
                            view.run_settings_panel_action(window, cx, |view, window, cx| {
                                view.toggle_settings(window, cx)
                            })
                        }))
                        .on_action(cx.listener(|view, _: &FirstSettingsTab, window, cx| {
                            view.run_settings_panel_action(window, cx, |view, window, cx| {
                                view.select_settings_page_from_keyboard(0, window, cx)
                            })
                        }))
                        .on_action(cx.listener(|view, _: &LastSettingsTab, window, cx| {
                            view.run_settings_panel_action(window, cx, |view, window, cx| {
                                view.select_settings_page_from_keyboard(SettingsTab::PAGE_COUNT - 1, window, cx)
                            })
                        }))
                        // Bailout for Kit-sidebar focus: Kit 1.0 moves focus
                        // to its menu on sidebar clicks, which the action
                        // gate above refuses. Arrow/Home/End keys no deeper
                        // handler consumed (Kit leaves flat-row Left/Right
                        // unconsumed; sliders, segmented choices and text
                        // inputs stop their own arrows) cycle pages here, so
                        // the keyboard contract survives sidebar focus
                        // without hijacking editing controls.
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            if view.settings_page.settings_focus.is_focused(window) || window.default_prevented() {
                                return;
                            }
                            match event.keystroke.key.as_str() {
                                "right" | "down" => view.cycle_settings_tab(true, window, cx),
                                "left" | "up" => view.cycle_settings_tab(false, window, cx),
                                "home" => view.select_settings_page_from_keyboard(0, window, cx),
                                "end" => {
                                    view.select_settings_page_from_keyboard(SettingsTab::PAGE_COUNT - 1, window, cx)
                                }
                                _ => return,
                            }
                            window.prevent_default();
                            cx.stop_propagation();
                        }))
                })
                .child(panel_header(
                    div()
                        // The shared header row insets at `px_3`; one extra
                        // step lands the title on the `px_4` body spine.
                        .pl_1()
                        .child(div().id("settings-title").test_support().child(panel_title(title, &colors))),
                    // The header X joins Escape, the bottom gutter, and
                    // toolbar Back as pointer dismissal. All four share the
                    // same guard, so a staged edit still prompts before close.
                    desktop_dismiss_button("settings-dismiss", rust_i18n::t!("app.settings.close").to_string())
                        .small()
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.request_panel_dismiss(window, cx);
                        })),
                ))
                .child(if narrow {
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        // Two gaps flank the divider at one panel step each, so
                        // the nav/content separation reads at major-region
                        // scale (33px total) while the hairline owns the
                        // boundary alone. The same gap stacks nav above
                        // content in narrow mode.
                        .gap_4()
                        .px_4()
                        .pb_4()
                        .child(self.render_settings_navigation(window, cx, narrow))
                        .child(pane_divider("settings-pane-divider", !narrow, &colors))
                        .child(div().flex_1().min_w_0().min_h_0().flex().flex_col().w_full().child(content))
                        .into_any_element()
                } else {
                    // Wide viewports host the Kit container, which owns its
                    // sidebar and search; the panel keeps the title row and
                    // dismissal above it.
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .px_4()
                        .pb_4()
                        .child(content)
                        .into_any_element()
                })
                .when(self.config_page.config_editor.is_some(), |panel| panel.child(self.render_cli_config_editor(cx))),
            cx,
            RoutePageLayout::FullWidth,
        )
        .into_any_element()
    }

    /// Left navigation: shared search plus one button per settings page,
    /// grouped into desktop tabs and the CLI configuration entry.
    /// Buttons keep Kit Button keyboard handling; the panel fill is
    /// `secondary`, so selection uses the shared stronger interaction fill.
    fn render_settings_navigation(&self, window: &Window, cx: &mut Context<Self>, narrow: bool) -> AnyElement {
        let colors = cx.theme().colors;
        let selected = self.settings_page_index();
        // Single ordered pass over `SettingsPage::ALL`: tabs, the CLI config
        // entry behind its divider/header, then About as the closing entry.
        // Building in page order keeps keyboard cycling, the Kit sidebar, and
        // this legacy rail on exactly the same index model.
        let mut items = Vec::with_capacity(SettingsPage::ALL.len() + 3);
        items.push(nav_group_header(
            "settings-nav-group-settings",
            rust_i18n::t!("app.settings.search.group_settings"),
            &colors,
        ));
        for (index, page) in SettingsPage::ALL.iter().enumerate() {
            if *page == SettingsPage::Configuration {
                items.push(
                    div()
                        .id("settings-nav-group-divider")
                        .test_support()
                        .w_full()
                        .child(row_divider(&colors))
                        .into_any_element(),
                );
                items.push(nav_group_header(
                    "settings-nav-group-cli-config",
                    rust_i18n::t!("app.settings.search.group_cli_config"),
                    &colors,
                ));
                let config_label = rust_i18n::t!("app.configuration.page_title").to_string();
                items.push(
                    desktop_ghost_button("settings-nav-configuration")
                        .accessibility_label(config_label.clone())
                        .child(nav_entry_content(
                            "settings-nav-label-configuration",
                            IconName::Settings2,
                            "settings-nav-icon-configuration",
                            config_label,
                        ))
                        .desktop_selected(selected == index, &colors)
                        .w_full()
                        .justify_start()
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.select_settings_page(SettingsTab::CONFIG_INDEX, window, cx);
                        }))
                        .into_any_element(),
                );
                continue;
            }
            let SettingsPage::Tab(tab) = page else {
                continue;
            };
            let active = index == selected;
            let icon = match tab.icon() {
                Some(name) => Icon::new(name),
                None => vtcode_nav_mark(),
            };
            items.push(
                desktop_ghost_button(format!("settings-nav-{tab:?}").to_lowercase())
                    .accessibility_label(tab.label())
                    .child(nav_entry_content(
                        format!("settings-nav-label-{tab:?}").to_lowercase(),
                        icon,
                        format!("settings-nav-icon-{tab:?}").to_lowercase(),
                        tab.label(),
                    ))
                    .desktop_selected(active, &colors)
                    .w_full()
                    .justify_start()
                    .on_click(cx.listener(move |view, _, window, cx| view.select_settings_page(index, window, cx)))
                    .into_any_element(),
            );
        }
        let entries = div().w_full().flex().flex_col().gap_1().children(items);
        div()
            .id("settings-navigation")
            .test_support()
            .track_focus(&self.settings_page.settings_navigation_focus)
            .when(!self.capture_suppresses_bindings(window), |nav| nav.key_context(key_context::SETTINGS))
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.settings.categories").to_string())
            .aria_description(rust_i18n::t!("app.settings.categories_navigation_hint").to_string())
            .w(px(240.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .when(narrow, |nav| nav.w_full().flex_1().min_h_0())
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
            .child(
                desktop_ghost_button("settings-filter-search")
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(IconName::Search))
                            .child(rust_i18n::t!("app.settings.search.button").to_string()),
                    )
                    .accessibility_label(rust_i18n::t!("app.settings.search.button").to_string())
                    .tooltip_with_action(
                        rust_i18n::t!(i18n::SETTINGS_SEARCH_TITLE).to_string(),
                        &OpenSettingsSearch,
                        Some(key_context::DESKTOP),
                    )
                    .small()
                    .w_full()
                    .justify_start()
                    .bg(colors.secondary)
                    .rounded_md()
                    // Keep the press: the panel dismisses the search on any
                    // other mouse-down, so the click below toggles cleanly.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .dispatches_desktop_action(OpenSettingsSearch, self.focus_handle.clone()),
            )
            .child(scroll_column("settings-nav-list", &self.settings_page.settings_nav_scroll, entries))
            .into_any_element()
    }

    /// Right content for the selected page. The settings search palette
    /// renders here while the navigation stays visible; selecting a tab
    /// clears the configuration page and vice versa.
    fn render_settings_content(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.palette_panel.palette_kind == PaletteKind::SettingsSearch
            && let Some(state) = self.palette_panel.palette.clone()
        {
            return self.render_command_palette(state, window, cx);
        }
        if !Self::settings_use_legacy_layout(window) {
            return self.render_settings_kit(cx);
        }
        if self.config_page.config_page_open {
            // Side-by-side rail and rows need room for both navigations plus
            // readable rows (settings nav 240 + chrome + config rail 240 +
            // ~320 row minimum); narrower windows stack the rail above.
            let wide = window.viewport_size().width >= px(configuration_render::CONFIG_WIDE_VIEWPORT);
            return self.render_cli_config_page(wide, cx);
        }
        let title = self.settings_page.settings_tab.label();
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
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .id("settings-page-title")
                    .test_support()
                    .role(gpui_kit::Role::Heading)
                    .aria_label(title.clone())
                    .child(content_page_title(title, &cx.theme().colors)),
            )
            .child(page);
        scroll_column("settings-content", &self.settings_page.settings_scroll, content).into_any_element()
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

    /// Legacy stacked layout (navigation above content) below the shared
    /// breakpoint; wide viewports host the Kit `Settings` container.
    fn settings_use_legacy_layout(window: &Window) -> bool {
        window.viewport_size().width < px(NARROW_PANEL_BREAKPOINT)
    }

    /// Focus the settings selection chrome: the legacy navigation in
    /// narrow stacked mode, the panel root under the Kit host.
    pub(super) fn focus_settings_selection(&self, window: &mut Window, cx: &mut App) {
        if Self::settings_use_legacy_layout(window) {
            self.settings_page.settings_navigation_focus.focus(window, cx);
        } else {
            self.settings_page.settings_focus.focus(window, cx);
        }
    }

    /// Run a panel-level settings action only from the panel root. The
    /// legacy navigation scoped its key context to itself; the panel-level
    /// replacement covers the hosted content too, so without this gate
    /// tab-cycle arrows would hijack sliders, inputs, and lists while a
    /// control holds focus. Matched actions stop propagation by default,
    /// so the gate re-propagates for focused controls. Kit-sidebar focus
    /// (Kit 1.0 focuses its menu on sidebar clicks, and VT cannot name
    /// that handle) is covered by the panel's key-down bailout instead.
    fn run_settings_panel_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        if self.settings_page.settings_focus.is_focused(window) {
            act(self, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// Navigation index of the visible page in [`SettingsPage::ALL`]. The
    /// config page wins while open (the view keeps a tab selected behind it),
    /// and About resolves to the trailing slot past the config entry.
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
                self.settings_page.settings_nav_scroll.scroll_to_item(index);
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
            self.settings_page.settings_nav_scroll.scroll_to_item(index);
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
