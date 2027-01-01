//! Window chrome: thread header and toolbar. The sidebar lives in the
//! sibling `sidebar` module; pane resizing in `resize`.

use super::*;

/// Leading padding of a title bar that starts at `bar_left` in the window.
///
/// macOS puts its window buttons over the leading edge, so content waits for
/// `TRAFFIC_LIGHTS_CLEARANCE`. Linux and Windows draw them inside Kit's bar,
/// which makes room for them itself, and full screen hides them.
fn title_bar_leading_inset(bar_left: f32, window_buttons_lead: bool, inset: Pixels) -> Pixels {
    if window_buttons_lead {
        px(TRAFFIC_LIGHTS_CLEARANCE - bar_left).max(inset)
    } else {
        inset
    }
}

impl DesktopView {
    /// The band behind the toolbar and the side pane's header, which form one
    /// row. It is chrome, not content: in translucent mode it stays empty
    /// over the root body's chrome glass instead of painting a second band
    /// (see `toolbar_chrome`).
    pub(super) fn toolbar_surface(&self, cx: &App) -> gpui_kit::Hsla {
        themes::toolbar_chrome(self.effective_translucent_sidebar(), &cx.theme().colors).band
    }

    /// Thread identity inside the title bar, shown while
    /// [`Self::thread_header_visible`]: the title with its actions beside it.
    /// Multi-tab windows use the switch strip instead, so this never repeats it.
    fn render_thread_header(&self, theme: &Theme) -> impl IntoElement {
        let title_fallback = rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string();
        let title = self
            .session_list
            .sessions
            .iter()
            .find(|session| Some(session.session_id.as_str()) == self.selected_session_id.as_deref())
            .and_then(|session| session.title.as_deref())
            .unwrap_or(&title_fallback);
        let running = self
            .selected_session_id
            .as_deref()
            .is_some_and(|session_id| self.is_session_running(session_id));
        let pin_target = self
            .session_list
            .sessions
            .iter()
            .find(|session| Some(session.session_id.as_str()) == self.selected_session_id.as_deref());
        let pinned = pin_target.is_some_and(|session| {
            self.preferences
                .pinned
                .is_thread_pinned(&session.workspace, &session.session_id)
        });
        let pin_label = if pinned { "Unpin thread" } else { "Pin thread" };
        div()
            .id("thread-header")
            .test_support()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .when(running, |header| {
                header
                    .role(gpui_kit::Role::Group)
                    .aria_label(rust_i18n::t!(i18n::SESSION_RUNNING_THREAD_LABEL, thread = title).to_string())
                    .child(running_indicator("thread-header-running", &theme.colors))
                    // The background action left the composer run
                    // cluster; the thread header is its pointer home —
                    // beside the marker naming the running state.
                    .when(self.foreground_command_running(), |header| {
                        header.child(
                            desktop_ghost_button("background-exec")
                                .icon(IconName::ChevronsDown)
                                .small()
                                .accessibility_label(rust_i18n::t!("app.composer.background_operation").to_string())
                                .tooltip(rust_i18n::t!("app.composer.background_operation_tooltip").to_string())
                                .desktop_disabled(self.activity.background_pending)
                                .dispatches_desktop_action(BackgroundOperation, self.focus_handle.clone()),
                        )
                    })
            })
            .child(
                div()
                    .id("thread-title")
                    .test_support()
                    .min_w_0()
                    .text_sm()
                    .font_semibold()
                    .truncate()
                    .child(title.to_string()),
            )
            .child(
                desktop_ghost_button("thread-header-pin")
                    .icon(IconName::Pin)
                    .small()
                    .desktop_selected(pinned, &theme.colors)
                    .accessibility_label(pin_label)
                    .tooltip(pin_label)
                    .desktop_disabled(pin_target.is_none())
                    .dispatches_desktop_action(TogglePinnedThread, self.focus_handle.clone()),
            )
            .child(
                desktop_ghost_button("thread-header-new")
                    .icon(IconName::Plus)
                    .small()
                    .accessibility_label(rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string())
                    .tooltip_with_action(
                        rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string(),
                        &NewSession,
                        Some(key_context::DESKTOP),
                    )
                    .desktop_disabled(!self.new_thread_available())
                    .dispatches_desktop_action(NewSession, self.focus_handle.clone()),
            )
            .child(
                desktop_ghost_button("thread-header-cli")
                    .icon(IconName::Terminal)
                    .small()
                    .accessibility_label(rust_i18n::t!(i18n::SETTINGS_CONNECTIONS_TERMINAL).to_string())
                    .tooltip(rust_i18n::t!(i18n::SETTINGS_CONNECTIONS_TERMINAL).to_string())
                    .desktop_disabled(self.selected_session_id.is_none())
                    .dispatches_desktop_action(OpenCliHandoff, self.focus_handle.clone()),
            )
    }

    /// Back/Forward pair shared by the normal toolbar and the zen floating
    /// chrome. IDs, labels, pending cues, disabled state, and actions stay
    /// identical so switching modes never changes their behavior.
    fn render_navigation_buttons(&self) -> impl IntoElement {
        let pending_direction = self.pending_navigation_direction();
        let pending_back = pending_direction == Some(NavigationDirection::Back);
        let pending_forward = pending_direction == Some(NavigationDirection::Forward);
        div()
            .flex()
            .items_center()
            // One pair, spaced like its toolbar neighbors in both modes.
            .gap_1()
            .child(
                desktop_ghost_button("navigate-back")
                    .accessibility_label(if pending_back {
                        rust_i18n::t!("app.navigation.back_navigating").to_string()
                    } else {
                        rust_i18n::t!("app.navigation.back").to_string()
                    })
                    .icon(IconName::ArrowLeft)
                    .small()
                    .loading(pending_back)
                    .tooltip_with_action(
                        rust_i18n::t!("app.navigation.back").to_string(),
                        &NavigateBack,
                        Some(key_context::DESKTOP),
                    )
                    .desktop_disabled(!self.route_back_available() && !self.can_navigate_back() && !pending_back)
                    .dispatches_desktop_action(NavigateBack, self.focus_handle.clone()),
            )
            .child(
                desktop_ghost_button("navigate-forward")
                    .accessibility_label(if pending_forward {
                        rust_i18n::t!("app.navigation.forward_navigating").to_string()
                    } else {
                        rust_i18n::t!("app.navigation.forward").to_string()
                    })
                    .icon(IconName::ArrowRight)
                    .small()
                    .loading(pending_forward)
                    .tooltip_with_action(
                        rust_i18n::t!("app.navigation.forward").to_string(),
                        &NavigateForward,
                        Some(key_context::DESKTOP),
                    )
                    .desktop_disabled(
                        !self.routes.route_history.can_forward() && !self.can_navigate_forward() && !pending_forward,
                    )
                    .dispatches_desktop_action(NavigateForward, self.focus_handle.clone()),
            )
    }

    pub(super) fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let toolbar_surface = self.toolbar_surface(cx);
        // The navigation already covers part of the clearance, so the bar adds
        // only what is left. Kit's own padding assumes a bar at the window edge.
        let bar_left = if self.preferences.navigation_on_right() {
            0.
        } else {
            window.viewport_size().width.as_f32() - self.main_column_width(window)
        };
        let window_buttons_lead = cfg!(target_os = "macos") && !window.is_fullscreen();
        let leading_inset =
            title_bar_leading_inset(bar_left, window_buttons_lead, gpui_kit::rems(0.75).to_pixels(window.rem_size()));
        // Zen drops the toolbar entirely (see `render_zen_floating_chrome`),
        // so this bar only renders in normal mode. The navigation pair is
        // shared with the zen floating chrome via `render_navigation_buttons`.
        let workspace = self
            .workspace
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map_or_else(|| rust_i18n::t!("app.navigation.workspace_fallback").to_string(), str::to_string);
        // Title-bar budgets follow the main column, not the viewport: the bar
        // lives beside the navigation and the side pane, so either starves it.
        let show_details = self.conversation_width(window) >= MAIN_COLUMN_DETAILS_BREAKPOINT;
        // The leading cluster shares the trailing toolbar's compact size, so the
        // whole title bar is one band: same frame, same center line.
        TitleBar::new()
            .w_full()
            .h(px(TOOLBAR_HEIGHT))
            .pl(leading_inset)
            .pr_3()
            .border_b_0()
            .bg(toolbar_surface)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(self.render_navigation_buttons())
                    .map(|row| {
                        if self.thread_header_visible() {
                            return row.child(self.render_thread_header(theme));
                        }
                        row.child(
                            div()
                                .id("title-bar-workspace")
                                .test_support()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .child(workspace),
                        )
                    }),
            )
            .child(self.render_header_actions(show_details, window, cx))
            .into_any_element()
    }

    /// Window-drag strip for windowed zen mode: the toolbar (and Kit
    /// TitleBar's `start_window_move` drag) is hidden, while
    /// `app_owns_titlebar_drag` disables native AppKit dragging for the
    /// whole window — without this strip the window cannot be moved at
    /// all. The strip owns the traffic-light zone
    /// (`ZEN_DRAG_STRIP_HEIGHT`), so route pages add no padding of their
    /// own; double-click keeps the native zoom behavior. Transparent by
    /// design: it is window chrome, not content.
    pub(super) fn render_zen_drag_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        self.window_drag_region(div().id("zen-drag-strip").w_full().h(px(ZEN_DRAG_STRIP_HEIGHT)).flex_shrink_0(), cx)
            .into_any_element()
    }

    /// Make `region` move the window, as Kit's `TitleBar` does. Chrome that
    /// sits in the title-bar band without being part of it needs this:
    /// `app_owns_titlebar_drag` turns native dragging off everywhere.
    pub(super) fn window_drag_region(
        &self,
        region: gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + ParentElement + use<> {
        region
            // Before `test_support()`: `on_double_click` is implemented for
            // `Stateful` only (same ordering as Kit TitleBar).
            .on_double_click(|_, window, _| window.titlebar_double_click())
            .test_support()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, _| {
                this.pane_layout.zen_drag_armed = false;
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, _| {
                    this.pane_layout.zen_drag_armed = true;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    this.pane_layout.zen_drag_armed = false;
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                // Fail closed: only a held left button may start the native
                // drag. A press released off-strip (or lost to a focus
                // change) never disarms — `on_mouse_up` only fires while
                // hovered — so a bare hover must heal the stuck arm instead
                // of grabbing the window with no button held. The arm is
                // consumed exactly once, on every move over the strip.
                let armed = std::mem::replace(&mut this.pane_layout.zen_drag_armed, false);
                if !event.dragging() || !armed {
                    return;
                }
                // Native-only: the headless test platform leaves
                // `start_window_move` unimplemented (as with `zoom_window`
                // in bootstrap), so guard the call the same way.
                #[cfg(not(test))]
                window.start_window_move();
                #[cfg(test)]
                let _ = window;
            }))
    }

    /// Floating zen chrome: New thread, Back/Forward, plus the zen exit,
    /// pinned to the main column's top-right corner and painted after the
    /// content so it floats above the edge-to-edge zen surface. The group is
    /// right-anchored and the toggle is its trailing child, so arrows
    /// appearing/disappearing never move the toggle. Workspace and Browse
    /// threads stay in the normal-mode rail and the command palette in Zen.
    ///
    /// The insets reproduce the docked slot exactly: the title bar's `pr_3`
    /// (12px) plus the small toolbar's `p_1` (4px), minus the pill's 1px
    /// border; vertically the 48px toolbar centers its 32px band, leaving
    /// 12px above the 24px button. The zen chrome UI integration test in
    /// `view/tests/zen_chrome.rs` guards this alignment if either changes.
    pub(super) fn render_zen_floating_chrome(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        const FLOATING_TOP_INSET: f32 = 11.;
        const FLOATING_TRAILING_INSET: f32 = 15.;

        let colors = cx.theme().colors;
        div()
            .absolute()
            .top(px(FLOATING_TOP_INSET))
            .right(px(FLOATING_TRAILING_INSET))
            .flex()
            .items_center()
            .gap_1()
            .rounded_full()
            .bg(colors.popover)
            .border_1()
            .border_color(themes::soft_edge_color(&colors))
            .shadow_md()
            // The rail and its mark are hidden in Zen; the chrome carries it.
            .child(div().pl(px(2.)).child(brand_seal("zen-brand-mark", 20., &colors)))
            .child(self.render_new_thread_button())
            .child(self.render_navigation_buttons())
            // The trust CTA stays reachable in Zen even though the status bar
            // and most chrome are hidden there. The zen toggle remains last.
            .when(self.should_show_trust_chip(), |row| row.child(self.render_trust_chip(cx)))
            .child(self.render_side_pane_toggle(window))
            .child(zen_mode_toggle(true, None, &self.focus_handle))
    }

    /// Trailing header actions for the normal-mode toolbar. The zen toggle is
    /// always last, so it keeps one trailing slot. The toolbar forces the
    /// compact size on `.child()` controls, while `.content()` items carry
    /// their own size.
    fn render_header_actions(&self, show_details: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Build the chip before borrowing the theme: it needs a mutable context
        // for its click listener, while the toolbar keeps a theme borrow.
        let trust_chip = self.should_show_trust_chip().then(|| self.render_trust_chip(cx));
        let theme = cx.theme();
        let mut group = ToolbarGroup::new("header-actions-group")
            .label(rust_i18n::t!("app.navigation.workspace_actions").to_string())
            .gap_1();
        group = group.child(
            desktop_ghost_button("search-commands")
                .accessibility_label(rust_i18n::t!(i18n::NAVIGATION_SEARCH_COMMANDS).to_string())
                .icon(IconName::Search)
                .tooltip_with_action(
                    rust_i18n::t!(i18n::NAVIGATION_SEARCH_COMMANDS).to_string(),
                    &OpenCommandPalette,
                    Some(key_context::DESKTOP),
                )
                .dispatches_desktop_action(OpenCommandPalette, self.focus_handle.clone()),
        );
        // Cross-route safety CTA: unlike the inline banner and wizard, the
        // chip survives dismissal, thread changes, and route changes.
        if let Some(chip) = trust_chip {
            group = group.child(chip);
        }
        // Redundant with the composer model pill: first to go when the main
        // column narrows.
        if show_details {
            if let Some(speed) = self.session_options().and_then(|options| options.speed.as_ref()) {
                group = group.content(
                    Tag::custom(
                        theme.colors.secondary,
                        theme.colors.foreground,
                        themes::soft_edge_color(&theme.colors),
                    )
                    .small_floor()
                    .child(speed.clone()),
                );
            }
        }
        group = group.content(
            self.render_chrome_menu("header-overflow", rust_i18n::t!("app.navigation.window_actions").to_string()),
        );
        group = group.child(self.render_side_pane_toggle(window));
        // Share the toolbar's surface derivation with the band fill so the
        // quiet entry icon is always calibrated to the surface it paints on,
        // including the translucent window-vibrancy case modeled by the rail.
        let faded = themes::toolbar_chrome(self.effective_translucent_sidebar(), &theme.colors).icon_tone;
        // The toolbar only renders outside zen mode; the toggle always offers entry here.
        group = group.child(zen_mode_toggle(false, Some(faded), &self.focus_handle));
        Toolbar::new("header-toolbar").small().child(group)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_leading_window_buttons_add_title_bar_clearance() {
        // Linux, Windows, and full screen: the normal inset wherever the bar starts.
        assert_eq!(title_bar_leading_inset(0., false, px(12.)), px(12.));
        assert_eq!(title_bar_leading_inset(49., false, px(12.)), px(12.));
        // macOS: up to x = 88, less what the navigation already covers.
        assert_eq!(title_bar_leading_inset(0., true, px(12.)), px(88.));
        assert_eq!(title_bar_leading_inset(49., true, px(12.)), px(39.));
        assert_eq!(title_bar_leading_inset(319., true, px(12.)), px(12.));
    }
}
