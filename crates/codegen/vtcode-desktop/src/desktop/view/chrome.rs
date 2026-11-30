//! Window chrome: sidebar, thread header, and toolbar. Pane resizing lives
//! in the sibling `resize` module.

use super::*;
use gpui_kit::component::menu::ContextMenuExt;

impl DesktopView {
    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let tag_filter = self.render_tag_filter(cx);
        let tag_section = self.render_tag_section(cx);
        let pinned_section = self.render_pinned_section(cx);
        let theme = cx.theme().clone();
        let workspace_section = rust_i18n::t!(i18n::WORKSPACE_SECTION).to_string();
        let projects_section = rust_i18n::t!("app.workspace.projects").to_string();
        let recent_threads_section = rust_i18n::t!("app.workspace.recent_threads").to_string();
        // The header opener and the inline Projects rows share one projection
        // and one click path through the shared picker builder.
        let view = cx.entity().downgrade();
        let recent = self.visible_recent_workspaces();
        let current = self.workspace.as_ref().map(|path| path.display().to_string());
        let picker_disabled = self.workspace_selection.workspace_picker_open
            || !self.workspace_switch_idle()
            || self.submissions.retained_submission.is_some();
        let workspace_trigger = desktop_ghost_button("choose-workspace")
            .tooltip_with_action(
                rust_i18n::t!(i18n::WORKSPACE_CHOOSE).to_string(),
                &ChooseWorkspace,
                Some(key_context::DESKTOP),
            )
            .label(if self.workspace_selection.workspace_selection_pending {
                rust_i18n::t!("app.workspace.checking").to_string()
            } else if self.workspace.is_some() {
                rust_i18n::t!("app.workspace.change").to_string()
            } else {
                rust_i18n::t!("app.workspace.open").to_string()
            })
            .desktop_disabled(picker_disabled);
        let workspace_picker = workspace_picker_popover(
            "sidebar-workspace-popover",
            WorkspacePickerSurface::Sidebar,
            self.workspace_selection.workspace_picker_popover == Some(WorkspacePickerSurface::Sidebar),
            workspace_trigger,
            view.clone(),
            recent.clone(),
            current.clone(),
            picker_disabled,
        );
        let sidebar_fill = if self.effective_translucent_sidebar() {
            themes::translucent_sidebar_surface(&theme.colors)
        } else {
            themes::navigation_surfaces(theme.colors.background, theme.colors.secondary, theme.colors.foreground).panel
        };
        let mut sidebar = workspace_surface("project-thread-sidebar", sidebar_fill)
            .test_support()
            // Clicking anywhere in a hover peek pins it before the row's own
            // action runs. Kit buttons bubble clicks, so this also covers rows.
            .on_click(cx.listener(|view: &mut Self, _, _, cx| {
                if view.pane_layout.pin_peek() {
                    cx.notify();
                }
            }))
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.navigation.sidebar_label").to_string())
            .w(px(self.pane_layout.sidebar_width))
            .min_w(px(MIN_PANE_WIDTH))
            .flex_col()
            .when(!self.preferences.navigation_on_right(), |sidebar| sidebar.pt(px(TOOLBAR_HEIGHT)))
            .rounded_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(eyebrow_label(workspace_section, &theme.colors))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(workspace_picker)
                            .child(self.render_organize_button(cx)),
                    ),
            );

        let workspace_label = self
            .workspace
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| rust_i18n::t!("app.workspace.project_placeholder").to_string());
        sidebar = sidebar.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Icon::new(IconName::FolderGit2).text_color(theme.colors.primary))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_sm()
                        .font_semibold()
                        .truncate()
                        .child(workspace_label),
                ),
        );

        sidebar = sidebar.child(
            div()
                .flex()
                .w_full()
                .gap_2()
                .child(
                    desktop_ghost_button("new-session")
                        .tooltip_with_action(
                            rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string(),
                            &NewSession,
                            Some(key_context::DESKTOP),
                        )
                        .label(rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string())
                        .icon(IconName::Plus)
                        .flex_1()
                        .desktop_disabled(!self.new_thread_available())
                        .dispatches_desktop_action(NewSession, self.focus_handle.clone()),
                )
                .child(
                    desktop_ghost_button("close-session")
                        .tooltip_with_action(
                            rust_i18n::t!("app.navigation.close_session").to_string(),
                            &CloseSession,
                            Some(key_context::DESKTOP),
                        )
                        .icon(IconName::X)
                        .accessibility_label(rust_i18n::t!(i18n::NAVIGATION_CLOSE_THREAD).to_string())
                        .desktop_disabled(self.selected_session_id.is_none() || !self.new_thread_available())
                        .dispatches_desktop_action(CloseSession, self.focus_handle.clone()),
                ),
        );

        if let Some(filter_chips) = self.render_sidebar_filter_chips(cx) {
            sidebar = sidebar.child(filter_chips);
        }
        sidebar = sidebar.child(pinned_section);
        sidebar = sidebar.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(eyebrow_label(projects_section, &theme.colors))
                .child(tag_filter),
        );
        if !recent.is_empty() {
            let rows_disabled = !self.workspace_switch_idle() || self.submissions.retained_submission.is_some();
            // The inline rows render under `DesktopView`, so mutate the
            // listener's own state instead of re-entering through `update`.
            let click: WorkspaceRowClick<DesktopView> =
                Rc::new(|view, path, window, cx| view.select_workspace_from_ui(path, window, cx));
            let pin: WorkspaceRowPin<DesktopView> =
                Rc::new(|view, path, _window, cx| view.toggle_pin_workspace(&path, cx));
            let pinned_paths = self.preferences.pinned.workspaces.clone();
            let is_pinned = |path: &str| pinned_paths.iter().any(|candidate| candidate == path);
            sidebar = sidebar.child(div().w_full().child(recent_workspace_list(
                &click,
                &pin,
                &is_pinned,
                "workspace",
                &recent,
                current.as_deref(),
                rows_disabled,
                cx,
            )));
        }

        sidebar = sidebar.child(tag_section);

        // Derive the thread order once per frame. With an active filter or a
        // pin the projection allocates, and the virtual list below would
        // otherwise rebuild it for every visible row and every aria count.
        // This is a frame-local snapshot, never a cached second session list.
        let session_rows = Rc::new(self.context_sessions().into_owned());
        let session_count = session_rows.len();
        let filtered_empty = session_count == 0
            && self
                .preferences
                .sidebar_organization
                .has_filters(!self.preferences.workspace_tags.effective_active().is_empty());
        let section_rows =
            Rc::new(sidebar_rows(&session_rows, &self.preferences.pinned, &self.preferences.sidebar_organization));
        sidebar = sidebar.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(eyebrow_label(recent_threads_section, &theme.colors))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.colors.muted_foreground)
                        .child(session_count.to_string()),
                ),
        );
        let session_row_height = scale_row_height_for_ui_font(SESSION_ROW_HEIGHT, cx.theme().font_size);
        let session_sizes = self.session_list.session_row_sizes.get(section_rows.len(), session_row_height);
        let session_primary = theme.colors.primary;
        sidebar = sidebar
            .child(
                div()
                    .id("session-list")
                    .test_support()
                    .track_focus(&self.session_list.session_focus)
                    .when(session_rows.is_empty(), |el| el.tab_stop(false))
                    .key_context(key_context::SESSIONS)
                    .on_action(cx.listener(|view, _: &SessionPrevious, _, cx| view.move_session_focus(false, cx)))
                    .on_action(cx.listener(|view, _: &SessionNext, _, cx| view.move_session_focus(true, cx)))
                    .on_action(cx.listener(|view, _: &SessionFirst, _, cx| view.move_session_focus_edge(true, cx)))
                    .on_action(cx.listener(|view, _: &SessionLast, _, cx| view.move_session_focus_edge(false, cx)))
                    .on_action(cx.listener(|view, _: &OpenSelectedSession, window, cx| {
                        view.activate_focused_session(window, cx)
                    }))
                    .on_action(cx.listener(|view, _: &DeleteHighlightedSession, window, cx| {
                        view.delete_highlighted_session(window, cx)
                    }))
                    .role(gpui_kit::Role::List)
                    .aria_label(rust_i18n::t!("app.workspace.recent_threads").to_string())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_virtual_list(
                            cx.entity(),
                            "session-virtual-list",
                            session_sizes,
                            move |view, visible_range, _, cx| {
                                visible_range
                                    .filter_map(|row_index| {
                                        let row = section_rows.get(row_index)?;
                                        let SidebarRow::Session { index, ordinal } = row else {
                                            let (label, count) = match row {
                                                SidebarRow::PinnedSection { count, .. } => {
                                                    (rust_i18n::t!("app.workspace.pinned_section").to_string(), *count)
                                                }
                                                SidebarRow::RecentSection { count, .. } => (
                                                    rust_i18n::t!("app.workspace.section_all_threads").to_string(),
                                                    *count,
                                                ),
                                                SidebarRow::ProjectSection { workspace, count, .. } => {
                                                    (workspace_short_name(workspace).to_string(), *count)
                                                }
                                                // The `let ... else` above already returned for session rows.
                                                SidebarRow::Session { .. } => return None,
                                            };
                                            return Some(thread_section_header(
                                                row.element_id().into(),
                                                label,
                                                count,
                                                px(session_row_height),
                                                &cx.theme().colors,
                                            ));
                                        };
                                        let session = session_rows.get(*index)?;
                                        let session_id = session.session_id.clone();
                                        let menu_id = session_id.clone();
                                        let workspace = session.workspace.clone();
                                        let menu_workspace = workspace.clone();
                                        let pinned = view.preferences.pinned.is_thread_pinned(&workspace, &session_id);
                                        let tabbed = view.session_list.open_tabs.iter().any(|tab| tab == &session_id);
                                        let selected = view.selected_session_id.as_deref() == Some(&session_id);
                                        let label = session_display_title(&session_id, session.title.as_deref());
                                        let running = view.is_session_running(&session_id);
                                        let enabled = view.load_session_available(&session_id);
                                        let keyboard_focused = view.session_list.keyboard_focused_session.as_deref()
                                            == Some(session_id.as_str());
                                        Some(
                                            div()
                                                .id(format!("session-row-{session_id}"))
                                                .test_support()
                                                .role(gpui_kit::Role::ListItem)
                                                .when(keyboard_focused, |row| row.aria_active_descendant())
                                                .aria_label(label.clone())
                                                .aria_position_in_set(*ordinal + 1)
                                                .aria_size_of_set(session_count)
                                                .aria_selected(selected)
                                                .h(px(session_row_height))
                                                .w_full()
                                                // Absolutely positioned so the highlight never reflows the
                                                // row; mirrors the transcript focus rail.
                                                .when(keyboard_focused, |row| {
                                                    row.child(
                                                        div()
                                                            .id(format!("session-focus-rail-{session_id}"))
                                                            .test_support()
                                                            .absolute()
                                                            .left_0()
                                                            .top_0()
                                                            .bottom_0()
                                                            .w(px(2.))
                                                            .bg(cx.theme().colors.accent),
                                                    )
                                                })
                                                .child(
                                                    desktop_ghost_button(format!("session-{session_id}"))
                                                        .accessibility_label(if running {
                                                            rust_i18n::t!(
                                                                i18n::SESSION_RUNNING_THREAD_LABEL,
                                                                thread = label.as_str()
                                                            )
                                                            .to_string()
                                                        } else if selected {
                                                            rust_i18n::t!(
                                                                "app.navigation.current_thread_label",
                                                                thread = label
                                                            )
                                                            .to_string()
                                                        } else {
                                                            label.clone()
                                                        })
                                                        .child(navigation_label(
                                                            label,
                                                            IconName::MessagesSquare,
                                                            selected,
                                                            session_primary,
                                                        ))
                                                        .when(running, |button| {
                                                            button.child(running_indicator(
                                                                format!("session-running-{session_id}"),
                                                                &cx.theme().colors,
                                                            ))
                                                        })
                                                        .toggled(selected)
                                                        // Single-tab-stop list: arrows drive the shared
                                                        // highlight, so rows stay out of Tab order.
                                                        .tab_stop(false)
                                                        .desktop_disabled(!enabled)
                                                        .w_full()
                                                        .justify_start()
                                                        .when(selected, |button| {
                                                            button
                                                                .bg(cx.theme().colors.secondary)
                                                                .text_color(cx.theme().colors.foreground)
                                                        })
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            let _ =
                                                                this.open_session_row(session_id.clone(), window, cx);
                                                        })),
                                                )
                                                .context_menu(move |menu, _, _| {
                                                    tabs::session_row_menu(
                                                        menu,
                                                        &menu_id,
                                                        &menu_workspace,
                                                        tabbed,
                                                        pinned,
                                                    )
                                                })
                                                .into_any_element(),
                                        )
                                    })
                                    .collect()
                            },
                        )
                        .track_scroll(&self.session_list.session_scroll),
                    )
                    .when(filtered_empty, |element| {
                        element.child(
                            empty_state(
                                rust_i18n::t!("app.workspace.no_threads_match").to_string(),
                                rust_i18n::t!("app.workspace.no_threads_match_description").to_string(),
                                IconName::ListFilter,
                            )
                            .into_any_element(),
                        )
                    })
                    .child(Scrollbar::vertical(&self.session_list.session_scroll)),
            )
            .when(self.session_list.session_list_has_older, |bar| {
                bar.child(self.render_session_list_more("session-list-more", cx))
            });

        let status = if self.ui_progress_active && !self.running && self.interaction_panel.interaction.is_none() {
            rust_i18n::t!("app.service.running").to_string()
        } else {
            self.status.clone()
        };
        let status_tone = theme.colors.muted_foreground;
        sidebar.child(
            div().mt_auto().pt_3().text_xs().text_color(status_tone).child(
                div()
                    .id("sidebar-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(status.clone())
                    .when(self.global_loading_active(), |row| {
                        row.child(shimmer_label("sidebar-status-loading", status.clone(), status_tone, cx))
                    })
                    .when(!self.global_loading_active(), |row| row.child(status.clone())),
            ),
        )
    }

    /// Compact identity row for the zero/single-tab case with content or a
    /// selection: one quiet title line plus the conversation-column new-thread
    /// action. Multi-tab windows use the switch strip instead, so this row
    /// never repeats it.
    pub(super) fn render_thread_header(&self, theme: &Theme) -> impl IntoElement {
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
        // Centered on the conversation spine: the title shares the transcript
        // and composer column instead of hugging the workspace edge. The
        // edge inset lives on the outer wrapper (mirroring the scroller's
        // row wrapper), so the title starts on the spine.
        div().w_full().flex().justify_center().px_3().child(
            div()
                .id("thread-header")
                .test_support()
                .w_full()
                .max_w(px(self.content_width()))
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .py_1()
                .when(running, |header| {
                    header
                        .role(gpui_kit::Role::Group)
                        .aria_label(rust_i18n::t!(i18n::SESSION_RUNNING_THREAD_LABEL, thread = title).to_string())
                        .child(running_indicator("thread-header-running", &theme.colors))
                        // The background action left the composer run
                        // cluster; the thread header is its pointer home —
                        // beside the marker naming the running state.
                        .child(
                            desktop_ghost_button("background-exec")
                                .icon(IconName::ChevronsDown)
                                .small()
                                .accessibility_label(rust_i18n::t!("app.composer.background_operation").to_string())
                                .tooltip(rust_i18n::t!("app.composer.background_operation_tooltip").to_string())
                                .dispatches_desktop_action(BackgroundOperation, self.focus_handle.clone()),
                        )
                })
                .child(
                    div()
                        .id("thread-title")
                        .test_support()
                        .min_w_0()
                        .flex_1()
                        .text_sm()
                        .font_semibold()
                        .truncate()
                        .child(title.to_string()),
                )
                .child(
                    desktop_ghost_button("thread-header-pin")
                        .icon(IconName::Pin)
                        .small()
                        .toggled(pinned)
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
                .fade_in("thread-header-fade", theme),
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
            .gap_3()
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
        let workspace_foreground = theme.colors.foreground;
        // The toolbar is chrome, not content: in translucent mode it floats
        // fully transparent on the window vibrancy instead of painting a
        // band over it (see `toolbar_chrome`).
        let toolbar_surface = themes::toolbar_chrome(
            self.effective_translucent_sidebar(),
            theme.colors.background,
            theme.colors.secondary,
            theme.colors.foreground,
        )
        .band;
        // Fullscreen hides the traffic lights, so the leading cluster hugs the
        // window edge; windowed mode keeps the 80px light clearance. The kit
        // adds its own fullscreen pl_3 on the inner bar, which stacks here.
        let leading_inset = |bar: TitleBar| {
            if window.is_fullscreen() { bar.pl_3() } else { bar }
        };
        // Zen drops the toolbar entirely (see `render_zen_floating_chrome`),
        // so this bar only renders in normal mode. The navigation pair is
        // shared with the zen floating chrome via `render_navigation_buttons`.
        let navigation_visible = self.preferences.navigation_visible();
        let workspace = self
            .workspace
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map_or_else(|| rust_i18n::t!("app.navigation.workspace_fallback").to_string(), str::to_string);
        // Title-bar budgets follow the main column, not the viewport: the bar
        // lives beside the navigation, so a wide sidebar starves it first.
        // Mirrors the root layout's expanded predicate exactly.
        let expanded = navigation_visible
            && (self.pane_layout.sidebar_open || self.pane_layout.navigation_peek)
            && !compact_viewport(window);
        let sidebar_footprint = if !navigation_visible {
            0.
        } else if expanded {
            self.pane_layout.sidebar_width + NAVIGATION_RAIL_WIDTH + SIDEBAR_RESIZE_SLOP
        } else {
            NAVIGATION_RAIL_WIDTH
        };
        let main_width = window.viewport_size().width - px(sidebar_footprint);
        let show_details = main_width >= px(MAIN_COLUMN_DETAILS_BREAKPOINT);
        // The leading cluster shares the trailing toolbar's compact size, so the
        // whole title bar is one band: same frame, same center line.
        leading_inset(
            TitleBar::new()
                .w_full()
                .h(px(TOOLBAR_HEIGHT))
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
                        .child(div().text_sm().font_semibold().child(app::NAME))
                        .when(show_details, |row| {
                            row.child(
                                div()
                                    .id("title-bar-workspace")
                                    .test_support()
                                    .min_w_0()
                                    .max_w(px(WORKSPACE_LABEL_MAX_WIDTH))
                                    .truncate()
                                    .text_sm()
                                    .text_color(workspace_foreground)
                                    .child(format!("/ {workspace}")),
                            )
                        }),
                )
                .child(self.render_header_actions(show_details, cx)),
        )
        .fade_in("title-bar-fade", cx.theme())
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
        div()
            .id("zen-drag-strip")
            .w_full()
            .h(px(ZEN_DRAG_STRIP_HEIGHT))
            .flex_shrink_0()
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
            .into_any_element()
    }

    /// Floating zen chrome: New thread, Utilities, Back/Forward, plus the zen
    /// exit, pinned to the main column's top-right corner and painted after
    /// the content so it floats above the edge-to-edge zen surface. The group
    /// is right-anchored and the toggle is its trailing child, so arrows
    /// appearing/disappearing never move the toggle. Workspace and Browse
    /// threads stay in the normal-mode rail and the command palette in Zen.
    ///
    /// The insets reproduce the docked slot exactly: the title bar's `pr_3`
    /// (12px) plus the small toolbar's `p_1` (4px), minus the pill's 1px
    /// border; vertically the 48px toolbar centers its 32px band, leaving
    /// 12px above the 24px button. The zen chrome UI integration test in
    /// `view/tests/zen_chrome.rs` guards this alignment if either changes.
    pub(super) fn render_zen_floating_chrome(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
            .fade_in("zen-toggle-float", cx.theme())
            .child(self.render_new_thread_button())
            .child(self.render_utilities_button(cx))
            .child(self.render_navigation_buttons())
            // The trust CTA stays reachable in Zen even though the status bar
            // and most chrome are hidden there. The zen toggle remains last.
            .when(self.should_show_trust_chip(), |row| row.child(self.render_trust_chip(cx)))
            .child(zen_mode_toggle(true, None, &self.focus_handle))
    }

    /// Trailing header actions for the normal-mode toolbar. The zen toggle is
    /// always last, so it keeps one trailing slot. The toolbar forces the
    /// compact size on `.child()` controls, while `.content()` items carry
    /// their own size.
    fn render_header_actions(&self, show_details: bool, cx: &mut Context<Self>) -> impl IntoElement {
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
        // column narrows, together with the workspace suffix.
        if show_details {
            if let Some(speed) = self.session_options().and_then(|options| options.speed.as_ref()) {
                group = group.content(
                    Tag::custom(
                        theme.colors.secondary,
                        theme.colors.foreground,
                        themes::soft_edge_color(&theme.colors),
                    )
                    .small()
                    .child(speed.clone()),
                );
            }
        }
        group = group.content(
            self.render_chrome_menu("header-overflow", rust_i18n::t!("app.navigation.window_actions").to_string()),
        );
        // Share the toolbar's surface derivation with the band fill so the
        // quiet entry icon is always calibrated to the surface it paints on,
        // including the translucent window-vibrancy case modeled by the rail.
        let faded = themes::toolbar_chrome(
            self.effective_translucent_sidebar(),
            theme.colors.background,
            theme.colors.secondary,
            theme.colors.foreground,
        )
        .icon_tone;
        // The toolbar only renders outside zen mode; the toggle always offers entry here.
        group = group.child(zen_mode_toggle(false, Some(faded), &self.focus_handle));
        Toolbar::new("header-toolbar").small().child(group)
    }
}
