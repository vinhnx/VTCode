//! Root body element: resize/drop handling, focus and key context, and
//! every window-level action binding.

use super::*;
use crate::desktop::markdown::{OpenFileLink, OpenWebLink, TypeInTerminal};

impl DesktopView {
    pub(super) fn root_body(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        navigation_visible: bool,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> Div {
        div()
            .size_full()
            .flex()
            // One tinted sheet for the rail, toolbar, and gutters: each of them
            // stays unpainted over it, so the chrome has no seams.
            .bg(if self.effective_translucent_sidebar() && navigation_visible {
                themes::translucent_chrome_surface(&colors)
            } else {
                colors.background
            })
            // The resize drag ends on the body to catch releases outside
            // the sidebar.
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
            .on_action(cx.listener(|view, _: &ToggleSidebar, window, cx| {
                if view.preferences.navigation_visible() {
                    // Visible means the sidebar lane is mounted. In Zen an
                    // explicit open wins over the hiding, so a second press
                    // closes it again instead of pinning a hidden sidebar.
                    // Wide-viewport peeks pin first. Compact viewports toggle
                    // the transient peek without changing the saved preference.
                    let compact = compact_viewport(window);
                    if view.pane_layout.zen_hides_sidebar() {
                        view.pane_layout.open_sidebar();
                        if compact {
                            view.pane_layout.navigation_peek = true;
                        }
                    } else if compact {
                        view.pane_layout.navigation_peek = !view.pane_layout.navigation_peek;
                    } else if view.pane_layout.peek_visible(false) {
                        let _ = view.pane_layout.toggle_pinned();
                    } else if view.pane_layout.zen_mode || view.pane_layout.sidebar_open {
                        view.pane_layout.close_sidebar();
                    } else {
                        view.pane_layout.open_sidebar();
                    }
                } else {
                    view.preferences.navigation_visible = Some(true);
                    if compact_viewport(window) {
                        if view.pane_layout.zen_mode {
                            view.pane_layout.zen_sidebar_open = true;
                        }
                        view.pane_layout.navigation_peek = true;
                    } else {
                        view.pane_layout.open_sidebar();
                    }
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
            .on_action(cx.listener(|view, _: &ToggleSidePane, window, cx| view.toggle_side_pane(window, cx)))
            .on_action(cx.listener(|view, _: &OpenOverviewPane, window, cx| {
                view.open_side_pane_tab(SidePaneTab::Overview, window, cx);
            }))
            .on_action(cx.listener(|view, _: &OpenActivityPane, window, cx| {
                view.open_side_pane_tab(SidePaneTab::Activity, window, cx);
            }))
            .on_action(cx.listener(|view, _: &ToggleTerminal, window, cx| view.toggle_terminal(window, cx)))
            .on_action(cx.listener(|view, _: &AddTerminalSelection, window, cx| {
                view.add_terminal_selection(window, cx);
            }))
            .on_action(cx.listener(|view, _: &OpenFilesPane, window, cx| {
                view.open_side_pane_tab(SidePaneTab::Files, window, cx);
            }))
            .on_action(cx.listener(|view, code: &TypeInTerminal, window, cx| {
                view.type_in_terminal(&code.command, window, cx);
            }))
            .on_action(cx.listener(|view, link: &OpenFileLink, window, cx| view.open_file_link(link, window, cx)))
            .on_action(cx.listener(|view, link: &OpenWebLink, window, cx| view.open_web_link(&link.url, window, cx)))
            .on_action(cx.listener(|view, _: &ToggleStatusBar, _, cx| view.toggle_status_bar(cx)))
            .on_action(cx.listener(|view, _: &ReloadCliSettings, _, cx| view.reload_cli_settings(cx)))
            .on_action(cx.listener(|view, _: &SyncCliTheme, _, cx| view.sync_theme_to_cli(cx)))
            .on_action(cx.listener(|view, _: &FocusComposer, window, cx| view.activate_composer(window, cx)))
            .when(self.workspace.is_some(), |body| {
                body.on_action(cx.listener(|view, _: &RefreshWorkspace, window, cx| {
                    if matches!(view.side_pane.active, Some(SidePaneTab::Files | SidePaneTab::File(_)))
                        && view.side_pane_placement(window) != SidePanePlacement::Hidden
                    {
                        view.refresh_files(None, cx);
                    } else {
                        view.refresh_changes(cx);
                    }
                }))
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
            .when(self.session_change_allowed(None), |body| {
                body.on_action(cx.listener(|view, _: &OpenModelPicker, window, cx| view.open_model_palette(window, cx)))
                    .on_action(
                        cx.listener(|view, _: &OpenEffortPicker, window, cx| view.open_model_options(window, cx)),
                    )
            })
            .on_action(cx.listener(|view, _: &CloseWindow, window, cx| view.request_close_window(window, cx)))
            .on_action(cx.listener(|_, _: &MinimizeWindow, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &ZoomWindow, window, _| window.zoom_window()))
            .on_action(cx.listener(|_, _: &ToggleFullScreen, window, _| window.toggle_fullscreen()))
    }
}
