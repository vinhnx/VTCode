//! Root layout: navigation sidebar, conversation workspace, inspector, and overlays.
use std::cell::RefCell;

use super::sidebar_organization_ui::SidebarChange;
use super::*;
use gpui_kit::Div;

/// Record `title` as applied to the native window and report whether a call is
/// needed. Keeping the guard in one place means a frame rendered for any other
/// reason (a backend event, a fade, a resize) cannot re-issue the native call.
fn title_needs_update(applied: &RefCell<Option<String>>, title: &str) -> bool {
    let unchanged = applied.borrow().as_deref() == Some(title);
    if unchanged {
        return false;
    }
    *applied.borrow_mut() = Some(title.to_owned());
    true
}

impl DesktopView {
    /// Display title for a session id: the stored title when present and
    /// non-blank. Shared by the native window title and thread rows.
    pub(super) fn session_title(&self, session_id: &str) -> Option<&str> {
        self.session_list
            .sessions
            .iter()
            .find(|session| session.session_id.as_str() == session_id)
            .and_then(|session| session.title.as_deref())
            .filter(|title| !title.trim().is_empty())
    }

    /// Native window title: the selected thread title, or the app name when
    /// no thread is selected or its title is blank.
    pub(super) fn window_title(&self) -> &str {
        self.selected_session_id
            .as_deref()
            .and_then(|id| self.session_title(id))
            .unwrap_or(app::NAME)
    }

    /// Use one horizontal inset and width cap for the composer and its empty state.
    pub(super) fn conversation_content_column(&self, content: Div) -> Div {
        div()
            .w_full()
            .flex()
            .justify_center()
            .px_3()
            .child(content.w_full().min_w_0().max_w(px(self.content_width())))
    }

    /// Pixel width of the conversation column, mirroring the flex footprint
    /// this module lays out below. A control that a Kit `Popover` wraps cannot
    /// rely on percentage `max_w` (the popup container has no definite width),
    /// so the welcome chip uses this value as an explicit cap.
    pub(super) fn conversation_column_width(&self, window: &Window) -> f32 {
        // All Kit spacing here is rem-based; fixed pixels would drift with
        // the user's text-size setting.
        let rem = window.rem_size().as_f32();
        let workspace_padding = 2. * rem; // workspace-surface `p_4`
        let pane_padding = if self.pane_layout.zen_mode { 0. } else { 1.5 * rem }; // pane-root `p_3` (Zen uses `p_0`)
        let content_padding = 1.5 * rem; // centering wrapper `px_3`
        let gap = 0.75 * rem; // root row `gap_3` and terminal dock's content-side `px_3`

        let navigation_visible = self.preferences.navigation_visible() && !self.pane_layout.zen_mode;
        let navigation_footprint = if !navigation_visible {
            0.
        } else if (self.pane_layout.sidebar_open || self.pane_layout.navigation_peek) && !compact_viewport(window) {
            self.pane_layout.sidebar_width + NAVIGATION_RAIL_WIDTH + SIDEBAR_RESIZE_SLOP
        } else {
            NAVIGATION_RAIL_WIDTH
        };
        let inspector_visible = self.inspector.inspector_open
            && self.workspace.is_some()
            && (!self.pane_layout.zen_mode || self.pane_layout.zen_inspector_revealed);
        let inspector_footprint = if inspector_visible {
            self.pane_layout.inspector_width + gap
        } else {
            0.
        };
        let terminal_position = self.preferences.terminal_position();
        let side_terminal = self.terminal_panel.terminal_visible
            && matches!(terminal_position, preferences::TerminalPosition::Left | preferences::TerminalPosition::Right);
        let terminal_footprint = if side_terminal {
            self.preferences.terminal_panel_width() + if self.pane_layout.zen_mode { 0. } else { gap }
        } else {
            0.
        };
        let pane = window.viewport_size().width
            - px(navigation_footprint)
            - px(inspector_footprint)
            - px(terminal_footprint)
            - px(workspace_padding)
            - px(pane_padding);
        (pane - px(content_padding)).min(px(self.content_width())).as_f32()
    }

    fn render_workspace_route(
        &mut self,
        window: &mut Window,
        route_changed: bool,
        inspector_visible: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        // One identity row: several tabs get the switch strip, while zero or one
        // tab gets the compact header for a thread with content or a selection
        // (a lone tab would only repeat the window title). The header carries
        // the conversation-column new-thread action the hidden strip would
        // otherwise take with it. Threads with neither stay on the welcome or
        // pending states, which own their own calls to action.
        let multi_tab = self.session_list.open_tabs.len() > 1;
        let conversation = div()
            .id("conversation-column")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(multi_tab && !self.pane_layout.zen_mode, |column| column.child(self.render_thread_tabs(cx)))
            .when(
                !multi_tab
                    && (!self.transcript.is_empty() || self.selected_session_id.is_some())
                    && !self.pane_layout.zen_mode
                    && !self.pending_blank_transition(),
                |column| column.child(self.render_thread_header(cx.theme())),
            )
            .when(self.release_notes_banner_visible(), |column| column.child(self.render_release_notes_banner(cx)))
            .when(self.should_show_trust_banner(), |column| column.child(self.render_trust_banner(cx)))
            .when(self.should_render_forced_trust_panel(), |column| column.child(self.render_trust_wizard(cx)))
            .when(self.pending_navigation.is_some() && !self.pending_blank_transition(), |column| {
                column.child(self.render_navigation_loading(cx))
            })
            .child(self.render_transcript(route_changed, window, cx))
            .child(self.render_composer(window, cx));
        let workspace = workspace_surface("workspace-surface", colors.background)
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.navigation.conversation_workspace").to_string())
            .relative()
            .flex_1()
            .rounded_xl()
            // Zen is the distraction-free surface: the card runs edge to edge,
            // so square corners meet the title bar and window sides flush.
            .when(self.pane_layout.zen_mode, |card| card.rounded_none())
            .child(conversation);
        // The inspector is a separated card beside the workspace surface,
        // not nested in it: the row gap matches the pane padding so the
        // two cards float on the chrome with one even rhythm.
        let inspector = inspector_visible.then(|| {
            div()
                .relative()
                .h_full()
                .flex_shrink_0()
                .child(self.render_inspector(window, cx))
                .child(self.render_resize_handle(ResizeEdge::Inspector, cx))
        });
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .gap_3()
            .child(workspace)
            .children(inspector)
            .into_any_element()
    }

    /// Chrome dock framing the terminal card. The relative wrapper anchors
    /// the absolute drag handle (kit `inside()` edges hug the wrapper, like
    /// the sidebar/inspector docks), and the pads float the card on the
    /// chrome with the workspace rhythm: the bottom dock leaves its top pad
    /// to the pane-root, side docks leave the content-side pad to it, so the
    /// card keeps 12px chrome on every side. Zen drops the pads for a flush
    /// band. Only one dock mounts at a time, so the shared id stays unique.
    fn render_terminal_dock(
        &mut self,
        position: preferences::TerminalPosition,
        navigation_visible: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.theme().colors;
        let zen = self.pane_layout.zen_mode;
        let dock = div()
            .id("terminal-dock")
            .test_support()
            .relative()
            .when(!self.effective_translucent_sidebar() || !navigation_visible, |dock| {
                dock.bg(chrome_background(&colors))
            });
        match position {
            preferences::TerminalPosition::Bottom => dock
                .px_3()
                .pb_3()
                .flex_shrink_0()
                // Handle last in every arm: the absolute edge paints and
                // hit-tests above the opaque panel, like the other docks.
                .child(self.render_terminal_panel(cx))
                .child(self.render_resize_handle(ResizeEdge::Terminal, cx)),
            preferences::TerminalPosition::Left => dock
                .pl_3()
                .py_3()
                .h_full()
                .flex_shrink_0()
                .child(self.render_terminal_panel(cx))
                .child(self.render_resize_handle(ResizeEdge::TerminalLeft, cx)),
            preferences::TerminalPosition::Right => dock
                .pr_3()
                .py_3()
                .h_full()
                .flex_shrink_0()
                .child(self.render_terminal_panel(cx))
                .child(self.render_resize_handle(ResizeEdge::TerminalRight, cx)),
        }
        .when(zen, |dock| dock.p_0())
        // The dock mounts through ToggleTerminal (and remounts when the
        // position preference moves it between slots), so a stable id
        // replays the fade exactly on those appearances.
        .navigation_fade("terminal-dock-fade", true, false, cx.theme())
    }
}

impl Render for DesktopView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The native title is window state, not render work: on macOS
        // `set_title` rebuilds the Window-menu entry and relocates the traffic
        // lights, so calling it on every redraw is continuous native work even
        // when the title has not changed. Keyed state is window-scoped and
        // keeps the cache out of the already-large DesktopView struct.
        let applied_title = window.use_keyed_state("native-window-title", cx, |_, _| RefCell::new(None::<String>));
        let title = self.window_title();
        if title_needs_update(applied_title.read(cx), title) {
            window.set_window_title(title);
        }
        let colors = cx.theme().colors;
        let inspector_visible = self.inspector.inspector_open
            && self.workspace.is_some()
            && (!self.pane_layout.zen_mode || self.pane_layout.zen_inspector_revealed);
        let navigation_visible = self.preferences.navigation_visible() && !self.pane_layout.zen_mode;
        let navigation_on_right = self.preferences.navigation_on_right();
        // Compact layout: a narrow viewport yields the sidebar to its rail
        // on every route so the main column (and its title bar) stays
        // usable. The preference is untouched, so the sidebar returns when
        // the panel closes or the window widens.
        let narrow_panel = compact_viewport(window);
        let route = self.current_route();
        // A trigger can disappear while its popover is open (route change,
        // sidebar collapse, Zen toggle, workspace switch, session load). Kit
        // drops the unmounted popover without announcing the close, so retire
        // the flag here or the picker springs back open when the trigger
        // mounts again. The conditions are deliberately coarse: they only
        // clear on definite unmount, never on a transient render state.
        if let Some(surface) = self.workspace_selection.workspace_picker_popover {
            let mounted = match surface {
                // The sidebar mounts beside every route, so the picker must
                // work there too; only a hidden sidebar retires its flag.
                WorkspacePickerSurface::Sidebar => {
                    navigation_visible
                        && (self.pane_layout.sidebar_open || self.pane_layout.navigation_peek)
                        && !narrow_panel
                }
                WorkspacePickerSurface::Welcome => route == Route::Workspace && self.welcome_workspace_chip_visible(),
                WorkspacePickerSurface::Composer => {
                    route == Route::Workspace
                        && self.pane_layout.zen_mode
                        && self.workspace.is_none()
                        && !self.workspace_selection.workspace_selection_pending
                }
            };
            if !mounted {
                self.workspace_selection.workspace_picker_popover = None;
            }
        }
        let route_changed =
            self.routes
                .route_motion
                .update(route, route == Route::Workspace, false, cx.background_executor().now());
        if route_changed && route == Route::Settings {
            self.settings_page.settings_motion = NavigationMotion::default();
        }
        if !inspector_visible || route != Route::Workspace || route_changed {
            self.routes.inspector_motion = NavigationMotion::default();
        }
        // Route panels embed in the content slot beneath the persistent
        // toolbar: chrome stays mounted and the panel inherits the pane
        // rhythm instead of taking over the window.
        let center: AnyElement = match route {
            Route::Workspace if self.inspector.output_viewer.is_some() => self.render_output_viewer(cx),
            Route::Workspace if self.inspector.subagents.viewer.is_some() => self.render_subagent_viewer(cx),
            Route::Workspace => self.render_workspace_route(window, route_changed, inspector_visible, cx),
            Route::Settings => self.render_settings_page(window, cx),
            Route::Browser => self.render_thread_browser(window, cx),
            Route::Review => self.render_change_review(window, cx),
        };
        let center = if route == Route::Workspace {
            center
        } else {
            self.routes
                .route_motion
                .fade(div().flex_1().min_w_0().min_h_0().h_full().flex().child(center), false, window, cx)
                .into_any_element()
        };
        let content = div()
            .id("pane-root")
            .test_support()
            .p_3()
            // Fullscreen hides the native traffic lights and titlebar, so the
            // chrome-side rhythm reads as a dead band; hug the panes to the
            // toolbar there while windowed mode keeps the breathing room.
            .when(window.is_fullscreen(), |pane| pane.pt_0())
            // Zen is distraction-free: the conversation spans the window edge
            // to edge beneath the title bar, with no chrome rhythm inset.
            .when(self.pane_layout.zen_mode, |pane| pane.p_0())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .when(!self.effective_translucent_sidebar() || !navigation_visible, |pane| {
                pane.bg(chrome_background(&colors))
            })
            .child(center);
        // Navigation sits beside this column instead of below the toolbar,
        // so the sidebar spans the full window height. Zen drops the toolbar
        // entirely: the drag strip takes its place above the edge-to-edge
        // content (a fullscreen window cannot move, so nothing renders
        // there) and the zen toggle floats above it, painted after the
        // content.
        let top_chrome = if self.pane_layout.zen_mode {
            (!window.is_fullscreen()).then(|| self.render_zen_drag_strip(cx))
        } else {
            Some(self.render_toolbar(window, cx))
        };
        let terminal_position = self.preferences.terminal_position();
        let terminal_bottom =
            self.terminal_panel.terminal_visible && terminal_position == preferences::TerminalPosition::Bottom;
        let terminal_left =
            self.terminal_panel.terminal_visible && terminal_position == preferences::TerminalPosition::Left;
        let terminal_right =
            self.terminal_panel.terminal_visible && terminal_position == preferences::TerminalPosition::Right;
        let content_row = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .when(terminal_left, |row| {
                row.child(self.render_terminal_dock(preferences::TerminalPosition::Left, navigation_visible, cx))
            })
            .child(content)
            .when(terminal_right, |row| {
                row.child(self.render_terminal_dock(preferences::TerminalPosition::Right, navigation_visible, cx))
            });
        let main = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .children(top_chrome)
            .child(content_row)
            .when(terminal_bottom, |main| {
                main.child(self.render_terminal_dock(preferences::TerminalPosition::Bottom, navigation_visible, cx))
            })
            .when(self.preferences.show_status_bar && !self.pane_layout.zen_mode, |main| {
                main.child(self.render_status_bar(cx))
            })
            .when(self.pane_layout.zen_mode, |main| main.child(self.render_zen_floating_chrome(cx)));
        let mut body = div()
            .size_full()
            .flex()
            .when(!self.effective_translucent_sidebar() || !navigation_visible, |body| body.bg(colors.background))
            // The sidebar and inspector are siblings now, so the resize drag
            // ends on the body to catch releases over either pane.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.pane_layout.resizing.take().is_some() {
                        this.save_preferences();
                        cx.notify();
                    }
                }),
            )
            // Whole-window drop target for external files (Finder → composer
            // attachments). Gated on a workspace being open: a drop without
            // one would no-op, so the affordance must not advertise it.
            // Internal drags carry other payload types and never match.
            .when(self.workspace.is_some(), |body| {
                body.on_drop(
                    cx.listener(|view, paths: &ExternalPaths, _, cx| view.attach_dropped_files(paths.paths(), cx)),
                )
            })
            .text_color(colors.foreground)
            .track_focus(&self.focus_handle)
            .when(!self.capture_suppresses_bindings(window), |body| body.key_context(key_context::DESKTOP))
            .when(self.new_thread_available(), |body| {
                body.on_action(cx.listener(|view, _: &NewSession, window, cx| {
                    view.close_active_route(window, cx);
                    let _ = view.create_session_from_ui(window, cx);
                }))
            })
            .when(self.selected_session_id.is_some() && self.new_thread_available(), |body| {
                body.on_action(cx.listener(|view, _: &CloseSession, window, cx| {
                    view.close_active_route(window, cx);
                    let _ = view.close_session_from_ui(window, cx);
                }))
            })
            .when(self.selected_session_id.is_some(), |body| {
                body.on_action(cx.listener(|view, _: &OpenCliHandoff, _, cx| {
                    view.open_cli_handoff(cx);
                }))
            })
            .when(
                self.submissions.retained_submission.is_none()
                    && self.workspace_switch_idle()
                    && !self.workspace_selection.workspace_picker_open,
                |body| {
                    body.on_action(
                        cx.listener(|view, _: &ChooseWorkspace, window, cx| view.choose_workspace(window, cx)),
                    )
                },
            )
            .on_action(cx.listener(|view, _: &ToggleSidebar, _, cx| {
                if view.preferences.navigation_visible() {
                    let _ = view.pane_layout.toggle_pinned();
                } else {
                    view.preferences.navigation_visible = Some(true);
                    view.pane_layout.sidebar_open = true;
                    view.pane_layout.navigation_peek = false;
                    view.save_preferences();
                }
                cx.notify();
            }))
            .on_action(
                cx.listener(|view, _: &SidebarFilterAll, _, cx| {
                    view.apply_sidebar_change(SidebarChange::FilterAll, cx)
                }),
            )
            .on_action(cx.listener(|view, _: &SidebarFilterPinned, _, cx| {
                view.apply_sidebar_change(SidebarChange::FilterPinned, cx)
            }))
            .on_action(cx.listener(|view, _: &SidebarFilterCurrentWorkspace, _, cx| {
                view.apply_sidebar_change(SidebarChange::FilterCurrentWorkspace, cx)
            }))
            .on_action(cx.listener(|view, _: &SidebarFilterActiveTags, _, cx| {
                view.apply_sidebar_change(SidebarChange::FilterActiveTags, cx)
            }))
            .on_action(cx.listener(|view, _: &SidebarGroupPinnedFirst, _, cx| {
                view.apply_sidebar_change(SidebarChange::GroupPinnedFirst, cx)
            }))
            .on_action(cx.listener(|view, _: &SidebarGroupByProject, _, cx| {
                view.apply_sidebar_change(SidebarChange::GroupByProject, cx)
            }))
            .on_action(
                cx.listener(|view, _: &SidebarGroupFlat, _, cx| {
                    view.apply_sidebar_change(SidebarChange::GroupFlat, cx)
                }),
            )
            .on_action(cx.listener(|view, _: &SidebarSortLastUpdated, _, cx| {
                view.apply_sidebar_change(SidebarChange::SortLastUpdated, cx)
            }))
            .on_action(cx.listener(|view, _: &SidebarSortManualOrder, _, cx| {
                view.apply_sidebar_change(SidebarChange::SortManualOrder, cx)
            }))
            .on_action(cx.listener(|view, _: &SidebarClearFilters, _, cx| {
                view.apply_sidebar_change(SidebarChange::ClearFilters, cx)
            }))
            .on_action(
                cx.listener(|view, _: &SidebarNewSection, window, cx| view.open_custom_section_dialog(window, cx)),
            )
            .on_action(cx.listener(|view, action: &SidebarRemoveSection, _, cx| {
                view.remove_custom_section(action.section_id.clone(), cx)
            }))
            .on_action(cx.listener(|view, _: &ToggleTerminal, window, cx| {
                view.toggle_terminal(window, cx);
            }))
            .on_action(cx.listener(|view, _: &NavigateBack, window, cx| {
                // Route steps win while a panel owns the content slot; session
                // history resumes once the route cursor cannot move.
                if !view.go_route_back(window, cx) {
                    view.navigate_back(cx);
                }
            }))
            .on_action(cx.listener(|view, _: &NavigateForward, window, cx| {
                if !view.go_route_forward(window, cx) {
                    view.navigate_forward(cx);
                }
            }))
            // Physical mouse back/forward buttons share the keyboard's route-
            // first navigation, but only while the workspace owns the input.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|view, _, window, cx| {
                    if view.mouse_navigation_allowed() {
                        window.dispatch_action(Box::new(NavigateBack), cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|view, _, window, cx| {
                    if view.mouse_navigation_allowed() {
                        window.dispatch_action(Box::new(NavigateForward), cx);
                    }
                }),
            )
            .on_action(cx.listener(|view, _: &ToggleZenMode, window, cx| view.toggle_zen_mode(window, cx)))
            .on_action(cx.listener(|view, _: &ToggleStatusBar, _, cx| view.toggle_status_bar(cx)))
            .on_action(cx.listener(|view, _: &ReloadCliSettings, window, cx| {
                view.reload_cli_settings_from_ui(window, cx);
            }))
            .on_action(cx.listener(|view, _: &SyncCliTheme, _, cx| view.sync_theme_to_cli(cx)))
            .on_action(cx.listener(|view, _: &FocusComposer, window, cx| view.activate_composer(window, cx)))
            .when(self.workspace.is_some(), |body| {
                body.on_action(cx.listener(|view, _: &ToggleInspector, _, cx| view.toggle_inspector(cx)))
                    .on_action(cx.listener(|view, _: &OpenUtilities, window, cx| {
                        view.close_active_route(window, cx);
                        view.open_utilities(cx);
                    }))
                    .on_action(cx.listener(|view, _: &OpenWorkspaceFiles, window, cx| {
                        view.focus_workspace_files(window, cx);
                    }))
                    .on_action(cx.listener(|view, _: &RefreshWorkspace, _, cx| view.refresh_workspace_view(cx)))
            })
            .when(self.backend.is_some() && self.service_info.is_some(), |body| {
                body.on_action(cx.listener(|view, _: &OpenWorkspaceReview, window, cx| {
                    view.open_workspace_review(window, cx);
                }))
            })
            .when(self.running, |body| body.on_action(cx.listener(|view, _: &CancelRun, _, cx| view.cancel_turn(cx))))
            .when(self.running, |body| {
                body.on_action(
                    cx.listener(|view, _: &BackgroundOperation, _, cx| view.background_foreground_session(cx)),
                )
            })
            .on_action(cx.listener(|view, _: &DismissOverlay, window, cx| view.dismiss_overlay(window, cx)))
            .on_action(cx.listener(|view, _: &OpenCommandPalette, window, cx| view.open_command_palette(window, cx)))
            .on_action(cx.listener(|view, _: &OpenThreadBrowser, window, cx| view.open_thread_browser(window, cx)))
            .on_action(cx.listener(|view, _: &GoHome, window, cx| view.go_home(window, cx)))
            .on_action(cx.listener(|view, _: &OpenConversationSearch, window, cx| {
                if let Some(session_id) = view.selected_session_id.clone() {
                    view.open_conversation_search(session_id, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &OpenPromptHistory, window, cx| {
                view.on_prompt_history_shortcut(window, cx);
            }))
            .on_action(cx.listener(|view, _: &CycleHistoryScope, window, cx| view.cycle_history_scope(window, cx)))
            .on_action(cx.listener(|view, _: &CancelPromptHistory, window, cx| view.cancel_prompt_history(window, cx)))
            .on_action(cx.listener(|view, _: &TakeLatestQueued, window, cx| {
                if view.composer_panel.composer.read(cx).focus_handle(cx).is_focused(window) {
                    view.take_latest_queued(cx);
                } else {
                    // Idle outside the composer: Alt-Up must keep falling
                    // through to the terminal grid and other raw handlers.
                    cx.propagate();
                }
            }))
            .on_action(
                cx.listener(|view, _: &OpenSettingsSearch, window, cx| view.open_settings_search_palette(window, cx)),
            )
            .when(self.can_select_session_options(), |body| {
                body.on_action(cx.listener(|view, _: &OpenPermissions, window, cx| view.open_permissions(window, cx)))
                    .on_action(cx.listener(|view, _: &OpenModePicker, window, cx| view.open_modes(window, cx)))
            })
            .on_action(cx.listener(|view, _: &OnboardingReady, _, cx| view.complete_onboarding(cx)))
            .on_action(cx.listener(|view, _: &OpenAddContext, window, cx| view.open_add_context(window, cx)))
            .on_action(cx.listener(|view, _: &OpenSettings, window, cx| view.toggle_settings(window, cx)))
            .on_action(cx.listener(|view, _: &AboutApplication, window, cx| view.open_about(window, cx)))
            .on_action(cx.listener(|view, action: &tabs::CloseThreadTab, window, cx| {
                view.close_tab(&action.session_id, window, cx)
            }))
            .on_action(cx.listener(|view, action: &tabs::CloseOtherThreadTabs, window, cx| {
                view.close_other_tabs(&action.session_id, window, cx)
            }))
            .on_action(
                cx.listener(|view, action: &tabs::CopyThreadTitle, _, cx| {
                    view.copy_thread_title(&action.session_id, cx)
                }),
            )
            .on_action(cx.listener(|view, action: &tabs::DeleteThread, window, cx| {
                view.confirm_delete_thread(&action.session_id, window, cx)
            }))
            .on_action(cx.listener(|view, action: &tabs::ToggleThreadPin, _, cx| {
                view.toggle_pin_thread(&action.workspace, &action.session_id, cx)
            }))
            .on_action(cx.listener(|view, _: &TogglePinnedThread, _, cx| {
                let Some(session) = view
                    .session_list
                    .sessions
                    .iter()
                    .find(|session| Some(session.session_id.as_str()) == view.selected_session_id.as_deref())
                else {
                    return;
                };
                let workspace = session.workspace.clone();
                let session_id = session.session_id.clone();
                view.toggle_pin_thread(&workspace, &session_id, cx);
            }))
            .on_action(cx.listener(|view, action: &configuration::CopyConfigPath, _, cx| {
                view.copy_config_path(&action.path, cx)
            }))
            .on_action(cx.listener(|view, action: &configuration::CopyConfigValue, _, cx| {
                view.copy_config_value(&action.path, cx)
            }))
            .on_action(
                cx.listener(|view, action: &files_panel::CopyFilePath, _, cx| view.copy_file_path(&action.path, cx)),
            )
            .on_action(cx.listener(|view, action: &files_panel::OpenFilePath, window, cx| {
                view.open_file_preview(action.path.to_string(), window, cx)
            }))
            .on_action(cx.listener(|view, action: &files_panel::RevealFilePath, window, cx| {
                view.reveal_file_in_finder(&action.path, window, cx)
            }))
            .on_action(cx.listener(|view, action: &files_panel::RenameFilePath, window, cx| {
                view.open_file_rename(action.path.to_string(), window, cx)
            }))
            .on_action(cx.listener(|view, action: &files_panel::DeleteFilePath, window, cx| {
                view.confirm_delete_file(&action.path, window, cx)
            }))
            .when(self.session_change_allowed(None), |body| {
                body.on_action(cx.listener(|view, _: &OpenModelPicker, window, cx| view.open_model_palette(window, cx)))
                    .on_action(
                        cx.listener(|view, _: &OpenEffortPicker, window, cx| view.open_model_options(window, cx)),
                    )
            })
            .on_action(cx.listener(|_, _: &CloseWindow, window, cx| menu_bar::close_or_hide(window, cx)))
            .on_action(cx.listener(|_, _: &MinimizeWindow, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &ZoomWindow, window, _| window.zoom_window()))
            .on_action(cx.listener(|_, _: &ToggleFullScreen, window, _| window.toggle_fullscreen()));
        if navigation_visible {
            let navigation = self.render_navigation(narrow_panel, cx);
            let sidebar = div().relative().h_full().flex_shrink_0();
            let sidebar = if navigation_on_right {
                sidebar
                    .when(self.pane_layout.sidebar_open && !narrow_panel, |sidebar| {
                        sidebar.child(self.render_resize_handle(ResizeEdge::Sidebar, cx))
                    })
                    .child(navigation)
            } else {
                sidebar
                    .child(navigation)
                    .when(self.pane_layout.sidebar_open && !narrow_panel, |sidebar| {
                        sidebar.child(self.render_resize_handle(ResizeEdge::Sidebar, cx))
                    })
            };
            if navigation_on_right {
                body = body.child(main).child(sidebar);
            } else {
                body = body.child(sidebar).child(main);
            }
        } else {
            body = body.child(main);
        }
        if self.workspace_files.file_preview.is_some() {
            body = body.child(self.render_file_preview(cx));
        }
        if self.about_panel.license_viewer.is_some() {
            body = body.child(self.render_license_viewer(cx));
        }
        // The changelog viewer paints above the license viewer (opening it
        // discards that layer) and below the palette popovers.
        if self.about_panel.changelog_open {
            body = body.child(self.render_changelog_viewer(cx));
        }
        if !(self.current_route() == Route::Settings && self.palette_panel.palette_kind == PaletteKind::SettingsSearch)
            && !self.palette_panel.palette_kind.is_composer_popup()
            && let Some(state) = self.palette_panel.palette.clone()
        {
            body = body.child(self.render_command_palette(state, window, cx));
        }
        if self.confirm_dialogs.full_access_confirm.is_some() {
            body = body.child(self.render_full_access_confirm(cx));
        }
        if self.trust_panel.workspace_trust_confirm.is_some() {
            body = body.child(self.render_trust_consent(cx));
        }
        if self.confirm_dialogs.running_confirm.is_some() {
            body = body.child(self.render_running_confirm(cx));
        }
        if self.confirm_dialogs.custom_section_dialog.is_some() {
            body = body.child(self.render_custom_section_dialog(cx));
        }
        if self.confirm_dialogs.skills_consent_open {
            body = body.child(self.render_skills_consent(cx));
        }
        if self.tag_panel.tag_manager_open {
            body = body.child(self.render_tag_manager(cx));
        }
        // Rename paints above the preview: it can repoint a previewing file.
        if self.workspace_files.file_rename.is_some() {
            body = body.child(self.render_file_rename(cx));
        }
        // About is the topmost modal: it opens from the application menu over
        // any route, so it paints last and Escape dismisses it first.
        if self.about_panel.about_open {
            body = body.child(self.render_about(cx));
        }
        // Drop affordance mounts above content but beneath the modals, and
        // only where a drop can actually attach.
        if self.workspace.is_some() {
            body = body.child(render_drop_overlay(cx));
        }
        body.into_any_element()
    }
}

/// Full-window drop affordance: fully transparent while idle, and while
/// external files hover the window the kit's `drag_over` refinement lifts it
/// to a scrim with an accent ring and a labeled pill, so the target is
/// explicit. Pure style — no state or listeners — and transparent hitboxes do
/// not block the body drop listener or button hover beneath it.
fn render_drop_overlay(cx: &Context<DesktopView>) -> AnyElement {
    let colors = cx.theme().colors;
    let scrim = colors.background.opacity(0.45);
    div()
        .id("drop-overlay")
        .test_support()
        .absolute()
        .inset_0()
        .opacity(0.)
        .drag_over::<ExternalPaths>(move |style, _, _, _| style.opacity(1.).bg(scrim))
        .flex()
        .items_center()
        .justify_center()
        .child(div().absolute().inset_2().rounded_lg().border_2().border_color(colors.primary))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .bg(colors.popover)
                .border_1()
                .border_color(themes::soft_edge_color(&colors))
                .shadow_md()
                .px_4()
                .py_2()
                .child(Icon::new(IconName::FileUp).small().text_color(colors.primary))
                .child(
                    div()
                        .text_sm()
                        .text_color(colors.foreground)
                        .child(rust_i18n::t!("app.files.drop_to_attach").to_string()),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_title_is_applied_once_until_it_changes() {
        let applied = RefCell::new(None::<String>);
        assert!(title_needs_update(&applied, "VT Code"), "first render applies the title");
        assert!(!title_needs_update(&applied, "VT Code"), "an unchanged title is a native no-op");
        assert!(title_needs_update(&applied, "Fix the login timeout"), "selecting a thread changes the title");
        assert!(!title_needs_update(&applied, "Fix the login timeout"));
        assert!(title_needs_update(&applied, "VT Code"), "returning to the app name is a change too");
        assert!(!title_needs_update(&applied, "VT Code"), "subsequent frames stay silent");
    }
}
