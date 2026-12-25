//! Workspace sidebar: thread, project, and filter sections.
//! Extracted from `chrome.rs` so the thread/chrome surfaces stay focused.

use super::sidebar_organization_ui::SectionMenuKind;
use super::*;
use gpui_kit::component::menu::ContextMenuExt;

/// Thread rows that stay visible however much the sections above them grow.
const MIN_VISIBLE_THREAD_ROWS: f32 = 3.;

impl DesktopView {
    pub(super) fn render_sidebar(&mut self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let tag_filter = self.render_tag_filter(cx);
        let tag_section = self.render_tag_section(cx);
        let pinned_menu = self.render_section_menu("sidebar-menu-pinned", SectionMenuKind::Pinned);
        let pinned_section = self.render_pinned_section(Some(pinned_menu), cx);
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
        let sidebar_fill = if self.effective_translucent_sidebar() && !self.pane_layout.peeking() {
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
            .w(px(width))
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
                    .child(div().flex().items_center().gap_1().child(workspace_picker)),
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
                        .accessibility_label(rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string())
                        // The rows' own label, so its icon and text share their spine.
                        .child(navigation_label(
                            rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string(),
                            IconName::Plus,
                            false,
                            theme.colors.primary,
                        ))
                        .flex_1()
                        .justify_start()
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

        // On a short window these sections scroll, so the threads and the
        // status line below them stay on screen.
        let mut sections = div()
            .id("sidebar-sections")
            .flex()
            .flex_col()
            .w_full()
            .min_h_0()
            .flex_shrink_1()
            .gap_3()
            .overflow_y_scroll();
        if let Some(filter_chips) = self.render_sidebar_filter_chips(cx) {
            sections = sections.child(filter_chips);
        }
        sections = sections.child(pinned_section);
        let projects_menu = self.render_section_menu("sidebar-menu-projects", SectionMenuKind::Projects);
        let projects_header = sidebar_section_header(
            "projects-section-header",
            projects_section,
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(tag_filter)
                    .child(projects_menu)
                    .into_any_element(),
            ),
            &theme.colors,
        );
        sections = sections.child(projects_header);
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
            sections = sections.child(div().w_full().child(recent_workspace_list(
                &click,
                &pin,
                &is_pinned,
                "workspace",
                &inline_projects(&recent, current.as_deref()),
                current.as_deref(),
                rows_disabled,
                cx,
            )));
            let hidden = recent.len().saturating_sub(MAX_INLINE_PROJECT_ROWS);
            if hidden > 0 {
                let more_projects = rust_i18n::t!("app.workspace.more_projects", count = hidden).to_string();
                sections = sections.child(
                    div().w_full().flex().child(workspace_picker_popover(
                        "sidebar-projects-popover",
                        WorkspacePickerSurface::SidebarProjects,
                        self.workspace_selection.workspace_picker_popover
                            == Some(WorkspacePickerSurface::SidebarProjects),
                        desktop_ghost_button("more-projects")
                            .label(more_projects.clone())
                            // The label alone reads "5 more…"; say what of.
                            .accessibility_label(format!(
                                "{}: {more_projects}",
                                rust_i18n::t!("app.workspace.projects")
                            ))
                            .text_color(theme.colors.muted_foreground)
                            .desktop_disabled(picker_disabled),
                        view.clone(),
                        recent.clone(),
                        current.clone(),
                        picker_disabled,
                    )),
                );
            }
        }

        sidebar = sidebar.child(sections.child(tag_section));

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
        let section_context = SidebarSectionContext {
            pins: &self.preferences.pinned,
            tags: &self.preferences.workspace_tags,
            current_workspace: self.workspace.as_ref().and_then(|path| path.to_str()),
        };
        let section_rows =
            Rc::new(sidebar_rows(&session_rows, &section_context, &self.preferences.sidebar_organization));
        let recents_menu = self.render_section_menu("sidebar-menu-recents", SectionMenuKind::Recents);
        let recents_header = sidebar_section_header(
            "recents-section-header",
            recent_threads_section,
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.colors.muted_foreground)
                            .child(session_count.to_string()),
                    )
                    .child(recents_menu)
                    .into_any_element(),
            ),
            &theme.colors,
        );
        sidebar = sidebar.child(
            div()
                .w_full()
                .border_t_1()
                .border_color(themes::soft_edge_color(&theme.colors))
                .pt_2()
                .child(recents_header),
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
                    .min_h(px(MIN_VISIBLE_THREAD_ROWS * session_row_height))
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
                                                SidebarRow::CustomSection { id, count, .. } => {
                                                    let label = view
                                                        .preferences
                                                        .sidebar_organization
                                                        .custom_sections
                                                        .iter()
                                                        .find(|section| section.id == *id)
                                                        .map(|section| section.label.clone())
                                                        .unwrap_or_else(|| {
                                                            rust_i18n::t!("app.workspace.section_all_threads")
                                                                .to_string()
                                                        });
                                                    (label, *count)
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
                                        let attention = session.needs_attention;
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
                                                        .accessibility_label(session_row_accessibility_label(
                                                            &label, running, attention, selected,
                                                        ))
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
                                                        .when_some(attention.filter(|_| !running), |button, kind| {
                                                            button.child(attention_indicator(
                                                                format!("session-attention-{session_id}"),
                                                                kind,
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
                    .when(session_count == 0 && !filtered_empty, |element| {
                        element.children(self.render_thread_list_placeholder(cx))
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
            div()
                .mt_auto()
                .pt_3()
                .border_t_1()
                .border_color(themes::soft_edge_color(&theme.colors))
                .text_xs()
                .text_color(status_tone)
                .child(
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
}

impl DesktopView {
    /// One quiet line where the threads would be, so an empty list is never
    /// mistaken for one that is still loading. A failed list says neither: the
    /// error banner already names the failure.
    fn render_thread_list_placeholder(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let list = &self.session_list;
        let tone = cx.theme().colors.muted_foreground;
        let line = if self.workspace.is_none() || list.session_list_received {
            div()
                .id("thread-list-empty")
                .test_support()
                .child(rust_i18n::t!("app.workspace.threads_empty").to_string())
                .into_any_element()
        } else if list.session_list_failed || self.backend.is_none() {
            return None;
        } else {
            shimmer_label("thread-list-loading", rust_i18n::t!("app.workspace.threads_loading").to_string(), tone, cx)
        };
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .px(themes::layout::padding::ROW_INSET)
                .py_2()
                .text_sm()
                .text_color(tone)
                .child(line)
                .into_any_element(),
        )
    }
}

/// Screen-reader name for a sidebar thread row. A running turn outranks an
/// attention marker, which outranks the current-thread hint.
pub(super) fn session_row_accessibility_label(
    label: &str,
    running: bool,
    attention: Option<protocol::SessionAttentionKind>,
    selected: bool,
) -> String {
    if running {
        return rust_i18n::t!(i18n::SESSION_RUNNING_THREAD_LABEL, thread = label).to_string();
    }
    match attention {
        Some(protocol::SessionAttentionKind::AwaitingInput) => {
            rust_i18n::t!("app.navigation.thread_needs_input_label", thread = label).to_string()
        }
        Some(protocol::SessionAttentionKind::Blocked) => {
            rust_i18n::t!("app.navigation.thread_blocked_label", thread = label).to_string()
        }
        Some(protocol::SessionAttentionKind::Failed) => {
            rust_i18n::t!("app.navigation.thread_failed_label", thread = label).to_string()
        }
        None if selected => rust_i18n::t!("app.navigation.current_thread_label", thread = label).to_string(),
        None => label.to_owned(),
    }
}

/// Attention badge for a thread row. The icon shape carries the meaning, so
/// it never relies on color alone; failures use the danger color.
fn attention_indicator(
    id: impl Into<gpui_kit::ElementId>,
    kind: protocol::SessionAttentionKind,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    let (icon, color) = match kind {
        protocol::SessionAttentionKind::AwaitingInput => (IconName::Bell, colors.warning),
        protocol::SessionAttentionKind::Blocked => (IconName::TriangleAlert, colors.warning),
        protocol::SessionAttentionKind::Failed => (IconName::CircleX, colors.danger),
    };
    div()
        .id(id)
        .test_support()
        .flex_shrink_0()
        .child(Icon::new(icon).xsmall().text_color(color))
        .into_any_element()
}
