use super::*;

/// Actions that can move out of an icon track into a single `...` overflow.
/// One mapping drives every overflow trigger, so labels, state labels, and
/// enable state share a single source across the rail and the toolbar.
#[derive(Clone, Copy)]
enum NavMenuAction {
    NewThread,
    CloseThread,
    ToggleNavigation,
    ToggleZen,
    SearchCommands,
    ToggleStatusBar,
    Settings,
}

impl NavMenuAction {
    /// State-bearing labels keep the old rail/tooltips' accessible state in
    /// menu form, where there is no pressed/highlighted treatment to read it.
    fn label(self, view: &DesktopView) -> String {
        match self {
            Self::NewThread => rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string(),
            Self::CloseThread => rust_i18n::t!(i18n::NAVIGATION_CLOSE_THREAD).to_string(),
            Self::ToggleNavigation if !view.preferences.navigation_visible() => {
                rust_i18n::t!("app.navigation.show_navigation").to_string()
            }
            Self::ToggleNavigation => rust_i18n::t!(i18n::NAVIGATION_TOGGLE_NAVIGATION).to_string(),
            Self::ToggleZen => rust_i18n::t!("app.navigation.toggle_zen_mode").to_string(),
            Self::SearchCommands => rust_i18n::t!(i18n::NAVIGATION_SEARCH_COMMANDS).to_string(),
            Self::ToggleStatusBar => rust_i18n::t!("app.navigation.toggle_status_bar").to_string(),
            Self::Settings => rust_i18n::t!("app.navigation.settings_menu").to_string(),
        }
    }

    fn action(self) -> Box<dyn gpui_kit::Action> {
        match self {
            Self::NewThread => Box::new(NewSession),
            Self::CloseThread => Box::new(CloseSession),
            Self::ToggleNavigation => Box::new(ToggleSidebar),
            Self::ToggleZen => Box::new(ToggleZenMode),
            Self::SearchCommands => Box::new(OpenCommandPalette),
            Self::ToggleStatusBar => Box::new(ToggleStatusBar),
            Self::Settings => Box::new(OpenSettings),
        }
    }

    fn disabled(self, view: &DesktopView) -> bool {
        match self {
            Self::NewThread => !view.new_thread_available(),
            Self::CloseThread => !view.close_thread_available(),
            _ => false,
        }
    }
}

impl DesktopView {
    /// Single `...` trigger for a capped nav track. Taking the item list as
    /// data keeps the rail and toolbar overflows consistent by construction.
    fn render_nav_overflow(&self, id: &'static str, label: String, small: bool, items: &[NavMenuAction]) -> AnyElement {
        let items: Vec<NavMenuAction> = items.to_vec();
        let entries: Vec<(String, bool)> = items.iter().map(|item| (item.label(self), item.disabled(self))).collect();
        desktop_ghost_button(id)
            .icon(IconName::Ellipsis)
            .when(small, |button| button.small())
            .accessibility_label(label.as_str())
            .tooltip(label)
            .dropdown_menu(move |menu, _, _| {
                items.iter().zip(entries.iter()).fold(menu, |menu, (item, (label, disabled))| {
                    menu.menu_with_disabled(label.as_str(), item.action(), *disabled)
                })
            })
            .into_any_element()
    }

    pub(super) fn render_browse_threads_button(&self, cx: &mut Context<Self>) -> Button {
        let colors = cx.theme().colors;
        let label = rust_i18n::t!(i18n::BROWSER_BROWSE_THREADS).to_string();
        desktop_ghost_button("nav-browse-threads")
            .icon(IconName::ListTree)
            .rounded_lg()
            .desktop_selected(self.current_route() == Route::Browser, &colors)
            .accessibility_label(label.clone())
            .tooltip_with_action(label, &OpenThreadBrowser, Some(key_context::DESKTOP))
            .dispatches_desktop_action(OpenThreadBrowser, self.focus_handle.clone())
    }

    /// New-thread shortcut in Zen's floating chrome. The normal-mode rail
    /// pins it next to Home; Zen keeps the same action and availability gate.
    pub(super) fn render_new_thread_button(&self) -> Button {
        let label = rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string();
        desktop_ghost_button("nav-new-thread")
            .icon(IconName::Plus)
            .small()
            .rounded_lg()
            .accessibility_label(label.clone())
            .tooltip_with_action(label, &NewSession, Some(key_context::DESKTOP))
            .desktop_disabled(!self.new_thread_available())
            .dispatches_desktop_action(NewSession, self.focus_handle.clone())
    }

    /// The House button returns to the main workspace landing page from any
    /// route. It lives in the normal-mode rail; Zen keeps Home reachable
    /// through the command palette instead of the floating chrome.
    pub(super) fn render_go_home_button(&self, compact: bool, cx: &mut Context<Self>) -> Button {
        let label = rust_i18n::t!("app.navigation.workspace_fallback").to_string();
        let pinned = !compact && self.pane_layout.sidebar_open && !self.pane_layout.navigation_peek;
        let pin_label = rust_i18n::t!(if pinned {
            "app.workspace.unpin_sidebar"
        } else {
            "app.workspace.pin_sidebar"
        })
        .to_string();
        let colors = cx.theme().colors;
        desktop_ghost_button("nav-home")
            .track_focus(&self.pane_layout.home_focus)
            .icon(IconName::House)
            .rounded_lg()
            .accessibility_label(format!("{label} · {pin_label}"))
            .tooltip_with_action(format!("{label} · {pin_label}"), &GoHome, Some(key_context::DESKTOP))
            .desktop_selected(pinned, &colors)
            .on_click(cx.listener(|view, _, window, cx| {
                let compact = compact_viewport(window);
                if !compact {
                    let _ = view.pane_layout.toggle_pinned();
                }
                view.go_home(window, cx);
                if compact {
                    view.pane_layout.navigation_peek = true;
                }
                cx.notify();
            }))
    }

    pub(super) fn render_navigation(
        &mut self,
        narrow_panel: bool,
        sidebar_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let peeking = self.pane_layout.peek_visible(narrow_panel);
        let expanded = peeking || (self.pane_layout.sidebar_open && !narrow_panel);
        let navigation_on_right = self.preferences.navigation_on_right();
        let rail = div()
            .id("navigation-rail")
            .test_support()
            .w(px(NAVIGATION_RAIL_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .py_2()
            .when(!navigation_on_right, |rail| rail.pt(px(TOOLBAR_HEIGHT + LEFT_NAVIGATION_TOP_INSET)))
            .child(
                div()
                    .id("nav-home-hover")
                    .on_hover(cx.listener(|view, hovered: &bool, window, cx| {
                        let zen_exit_pointer = view.pane_layout.zen_exit_pointer.take();
                        if *hovered
                            && (!view.pane_layout.sidebar_open || compact_viewport(window))
                            && zen_exit_pointer != Some(window.mouse_position())
                        {
                            view.pane_layout.navigation_peek = true;
                            cx.notify();
                        }
                    }))
                    .child(self.render_go_home_button(narrow_panel, cx)),
            )
            .when(!expanded, |rail| {
                rail.child(
                    desktop_ghost_button("nav-new-thread")
                        .icon(IconName::Plus)
                        .rounded_lg()
                        .accessibility_label(rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string())
                        .tooltip_with_action(
                            rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string(),
                            &NewSession,
                            Some(key_context::DESKTOP),
                        )
                        .desktop_disabled(!self.new_thread_available())
                        .dispatches_desktop_action(NewSession, self.focus_handle.clone()),
                )
            })
            // The sidebar owns New thread while expanded; the empty slot holds
            // the lane so Browse threads never shifts when the rail expands.
            .when(expanded, |rail| rail.child(div().size_8()))
            .child(self.render_browse_threads_button(cx))
            // Three pinned icons above; everything else lives in one overflow.
            .child(self.render_nav_overflow(
                "nav-overflow",
                rust_i18n::t!("app.navigation.workspace_actions").to_string(),
                false,
                &[NavMenuAction::Settings],
            ))
            .child(div().flex_grow(1.0))
            // The rail is the window's outer edge on either side, so its foot
            // is the bottom corner whether the sidebar is open or not.
            .child(brand_seal("navigation-brand-mark", 24., &colors))
            .into_any_element();
        let navigation = div()
            .id("primary-navigation")
            .test_support()
            .track_focus(&self.pane_layout.navigation_focus)
            .role(gpui_kit::Role::Navigation)
            .aria_label(rust_i18n::t!("app.navigation.navigation_label").to_string())
            .aria_description(rust_i18n::t!("app.navigation.navigation_description").to_string())
            .h_full()
            .flex_shrink_0()
            .flex()
            // The preview sits flush with the rail: a gap would show the
            // conversation between them.
            .when(!peeking, |navigation| navigation.gap_1())
            .on_hover(cx.listener(|view, hovered: &bool, window, cx| {
                // A keyboard peek must survive the pointer leaving the rail:
                // focus is now the reason the panel is visible.
                let keyboard_peek = view.pane_layout.home_focus.is_focused(window)
                    || view.pane_layout.navigation_focus.contains_focused(window, cx);
                if !hovered && !keyboard_peek && view.pane_layout.navigation_peek {
                    view.pane_layout.navigation_peek = false;
                    cx.notify();
                }
            }));
        // The pinned sidebar is unpainted over the root body. A preview covers
        // the conversation, so it takes the raised popover fill and an edge.
        let radius = cx.theme().radius_lg;
        let sidebar = expanded.then(|| {
            let panel = div()
                .id("navigation-panel")
                .test_support()
                .relative()
                .h_full()
                .when(peeking, |panel| panel.bg(colors.popover).shadow_lg())
                .child(self.render_sidebar(sidebar_width, cx))
                // Drawn over the panel, so a preview and a docked sidebar keep
                // their rows on the same pixels.
                .when(peeking, |panel| {
                    let edge = div()
                        .absolute()
                        .inset_0()
                        .border_color(themes::hairline(colors.popover, colors.foreground))
                        .border_l_1();
                    panel.child(if navigation_on_right {
                        edge
                    } else {
                        edge.border_r_1().border_t_1().rounded_t(radius)
                    })
                })
                .when(peeking && !navigation_on_right, |panel| panel.rounded_t(radius));
            // On the left the title-bar band runs above the panel, so neither its
            // fill nor its edge ends behind the macOS window buttons.
            div()
                .h_full()
                .when(!navigation_on_right, |lane| lane.pt(px(TOOLBAR_HEIGHT)))
                .child(panel)
        });
        let navigation = if navigation_on_right {
            navigation.children(sidebar).child(rail)
        } else {
            navigation.child(rail).children(sidebar)
        };
        navigation.into_any_element()
    }
    pub(super) fn render_chrome_menu(&self, id: &'static str, label: String) -> AnyElement {
        self.render_nav_overflow(
            id,
            label,
            true,
            &[
                NavMenuAction::NewThread,
                NavMenuAction::CloseThread,
                NavMenuAction::ToggleNavigation,
                NavMenuAction::ToggleZen,
                NavMenuAction::SearchCommands,
                NavMenuAction::ToggleStatusBar,
                NavMenuAction::Settings,
            ],
        )
    }
}
