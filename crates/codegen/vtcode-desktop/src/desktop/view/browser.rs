//! Full-window thread browser: workspace-grouped triage over cached sessions.

use super::session_nav::step_highlight_order;
use super::*;
use crate::desktop::pinned::PinnedState;
use crate::desktop::sidebar_organization::{SidebarOrganization, ThreadSort};
use gpui_kit::component::menu::ContextMenuExt;

/// Section identity shared with the sidebar's thread list.
#[derive(Debug, PartialEq)]
enum BrowserGroup {
    Pinned,
    Workspace(String),
    All,
}

/// One flattened browser row. Group headers stay interleaved with their
/// sessions so a single uniform virtual list renders the whole browser.
#[derive(Debug, PartialEq)]
enum BrowserRow {
    Group { label: BrowserGroup, count: usize },
    Session { index: usize, ordinal: usize },
}

/// Flatten sessions into browser rows: current workspace first, remaining
/// groups alphabetical, then the shared pin/sort choice and recency. Pure
/// over borrowed sessions so unit tests pin the order without a window.
fn browser_rows(
    sessions: &[SessionSummary],
    current_workspace: Option<&str>,
    organization: &SidebarOrganization,
    pins: &PinnedState,
) -> Vec<BrowserRow> {
    let mut order: Vec<usize> = (0..sessions.len()).collect();
    order.sort_by(|&a, &b| {
        // Indices originate from `0..sessions.len()`, so both lookups hold.
        let (Some(a_session), Some(b_session)) = (sessions.get(a), sessions.get(b)) else {
            return std::cmp::Ordering::Equal;
        };
        let pin_order = if organization.sort == ThreadSort::ManualOrder {
            pins.thread_pin_index(&a_session.workspace, &a_session.session_id)
                .cmp(&pins.thread_pin_index(&b_session.workspace, &b_session.session_id))
        } else {
            std::cmp::Ordering::Equal
        };
        current_group_first(a_session.workspace.as_str(), b_session.workspace.as_str(), current_workspace)
            .then(a_session.workspace.cmp(&b_session.workspace))
            .then(pin_order)
            .then(recency_order(a_session.updated_at, b_session.updated_at))
            .then(a_session.session_id.cmp(&b_session.session_id))
    });
    let mut rows = Vec::with_capacity(order.len() + 1);
    let mut group: Option<&str> = None;
    let mut group_header = 0;
    for (ordinal, &index) in order.iter().enumerate() {
        let Some(session) = sessions.get(index) else {
            continue;
        };
        if group != Some(session.workspace.as_str()) {
            group = Some(session.workspace.as_str());
            group_header = rows.len();
            rows.push(BrowserRow::Group {
                label: BrowserGroup::Workspace(session.workspace.clone()),
                count: 0,
            });
        }
        if let Some(BrowserRow::Group { count, .. }) = rows.get_mut(group_header) {
            *count += 1;
        }
        rows.push(BrowserRow::Session { index, ordinal });
    }
    rows
}

/// Respect the shared grouping choice. The sidebar projection borrows the raw
/// list when no filter is active, so pinned-first mode re-derives its order
/// here: pinned threads in the chosen sort, then recency for the remainder.
fn visible_browser_rows(
    sessions: &[SessionSummary],
    current_workspace: Option<&str>,
    organization: &SidebarOrganization,
    pins: &PinnedState,
) -> Vec<BrowserRow> {
    match organization.grouping {
        ThreadGrouping::Flat => (0..sessions.len())
            .map(|index| BrowserRow::Session { index, ordinal: index })
            .collect(),
        ThreadGrouping::ByProject => browser_rows(sessions, current_workspace, organization, pins),
        ThreadGrouping::PinnedFirst => {
            let mut order: Vec<usize> = (0..sessions.len()).collect();
            order.sort_by(|&a, &b| {
                let (Some(left), Some(right)) = (sessions.get(a), sessions.get(b)) else {
                    return std::cmp::Ordering::Equal;
                };
                let left_pinned = pins.is_thread_pinned(&left.workspace, &left.session_id);
                let right_pinned = pins.is_thread_pinned(&right.workspace, &right.session_id);
                let pin_order = if organization.sort == ThreadSort::ManualOrder {
                    pins.thread_pin_index(&left.workspace, &left.session_id)
                        .cmp(&pins.thread_pin_index(&right.workspace, &right.session_id))
                } else {
                    std::cmp::Ordering::Equal
                };
                right_pinned
                    .cmp(&left_pinned)
                    .then(pin_order)
                    .then(recency_order(left.updated_at, right.updated_at))
                    .then(left.session_id.cmp(&right.session_id))
            });
            let pinned_count = order
                .iter()
                .take_while(|&&index| {
                    sessions
                        .get(index)
                        .is_some_and(|session| pins.is_thread_pinned(&session.workspace, &session.session_id))
                })
                .count();
            let mut rows = Vec::with_capacity(order.len() + 2);
            if pinned_count > 0 {
                rows.push(BrowserRow::Group { label: BrowserGroup::Pinned, count: pinned_count });
            }
            for (ordinal, &index) in order.iter().enumerate() {
                if ordinal == pinned_count {
                    rows.push(BrowserRow::Group {
                        label: BrowserGroup::All,
                        count: order.len() - pinned_count,
                    });
                }
                rows.push(BrowserRow::Session { index, ordinal });
            }
            rows
        }
    }
}

/// Session rows in visual order as `(virtual-list row, session id)`.
/// Group headers are omitted so keyboard movement skips them, while the row
/// index still counts them for scroll alignment. Pure so unit tests pin the
/// movement order without a window.
fn browser_session_order<'a>(
    sessions: &'a [SessionSummary],
    current_workspace: Option<&str>,
    organization: &SidebarOrganization,
    pins: &PinnedState,
) -> Vec<(usize, &'a str)> {
    visible_browser_rows(sessions, current_workspace, organization, pins)
        .into_iter()
        .enumerate()
        .filter_map(|(row, entry)| match entry {
            BrowserRow::Session { index, .. } => sessions.get(index).map(|session| (row, session.session_id.as_str())),
            BrowserRow::Group { .. } => None,
        })
        .collect()
}

fn current_group_first(a: &str, b: &str, current: Option<&str>) -> std::cmp::Ordering {
    match current {
        Some(workspace) => (a != workspace).cmp(&(b != workspace)),
        None => std::cmp::Ordering::Equal,
    }
}

fn recency_order(a: Option<u64>, b: Option<u64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

/// Locale-neutral compact age ("45s", "12m", "3h", "9d") for triage lanes.
/// Unknown timestamps yield no lane rather than a wrong one, and clock skew
/// saturates to zero instead of wrapping.
fn compact_age(updated_at: Option<u64>, now_secs: u64) -> Option<String> {
    let age = now_secs.saturating_sub(updated_at?);
    let (value, unit) = match age {
        0..60 => (age, "s"),
        60..3_600 => (age / 60, "m"),
        3_600..86_400 => (age / 3_600, "h"),
        _ => (age / 86_400, "d"),
    };
    Some(format!("{value}{unit}"))
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

impl DesktopView {
    /// Current workspace in the display form [`browser_rows`] groups by.
    /// Render and keyboard movement share this so the highlight can never
    /// drift from the painted row order.
    fn browser_current_workspace(&self) -> Option<String> {
        self.workspace.as_ref().map(|path| path.display().to_string())
    }

    /// Move the keyboard highlight across browser threads (Up/Down with the
    /// browser list focused). Steps session rows in visual order, skipping
    /// group headers; clamps at both ends and scrolls the row into view.
    pub(super) fn move_browser_session_focus(&mut self, down: bool, cx: &mut Context<Self>) {
        let next = {
            let current = self.browser_current_workspace();
            let filtered = self.context_sessions();
            let sessions = browser_session_order(
                &filtered,
                current.as_deref(),
                &self.preferences.sidebar_organization,
                &self.preferences.pinned,
            );
            let order: Vec<&str> = sessions.iter().map(|(_, id)| *id).collect();
            step_highlight_order(&order, self.session_list.keyboard_focused_session.as_deref(), down)
                .and_then(|position| sessions.get(position).map(|(row, id)| (*row, id.to_string())))
        };
        let Some((row, session_id)) = next else {
            return;
        };
        self.focus_browser_session_at(row, session_id, cx);
    }

    /// Jump the browser highlight to the first/last thread (Home/End).
    pub(super) fn move_browser_session_focus_edge(&mut self, first: bool, cx: &mut Context<Self>) {
        let next = {
            let current = self.browser_current_workspace();
            let filtered = self.context_sessions();
            let sessions = browser_session_order(
                &filtered,
                current.as_deref(),
                &self.preferences.sidebar_organization,
                &self.preferences.pinned,
            );
            (if first { sessions.first() } else { sessions.last() }).map(|(row, id)| (*row, id.to_string()))
        };
        let Some((row, session_id)) = next else {
            return;
        };
        self.focus_browser_session_at(row, session_id, cx);
    }

    fn focus_browser_session_at(&mut self, row: usize, session_id: String, cx: &mut Context<Self>) {
        self.session_list.keyboard_focused_session = Some(session_id);
        // Same Kit limitation as the sidebar: `scroll_to_item` pins to the
        // viewport top, so every step re-pins instead of revealing minimally.
        self.session_list
            .browser_scroll
            .scroll_to_item(row, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    }

    /// Full-window thread browser over the cached session list. Selecting a
    /// row loads the thread and dismisses the browser; Escape and backdrop
    /// click only dismiss.
    pub(super) fn render_thread_browser(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let title = rust_i18n::t!(i18n::BROWSER_BROWSE_THREADS).to_string();
        let row_height = scale_row_height_for_ui_font(SESSION_ROW_HEIGHT, cx.theme().font_size);
        let current = self.browser_current_workspace();
        let now = now_unix_secs();
        // One projection per render: the virtual callback needs a stable list
        // for its representative indices, and rebuilding a pinned (sorted)
        // projection per visible row would allocate on every frame.
        let sessions = Rc::new(self.context_sessions().into_owned());
        let session_count = sessions.len();
        let rows = visible_browser_rows(
            &sessions,
            current.as_deref(),
            &self.preferences.sidebar_organization,
            &self.preferences.pinned,
        );
        let sizes = self.session_list.browser_row_sizes.get(rows.len(), row_height);
        let (primary, foreground, muted, popover) =
            (colors.primary, colors.foreground, colors.muted_foreground, colors.popover);
        let row_colors = colors;
        let can_new_thread = self.new_thread_available();
        let can_close_thread = self.selected_session_id.is_some() && can_new_thread;
        let content = if sessions.is_empty() {
            empty_state(
                rust_i18n::t!("app.browser.empty_title").to_string(),
                rust_i18n::t!("app.browser.empty_description").to_string(),
                IconName::MessagesSquare,
            )
            .into_any_element()
        } else {
            div()
                .id("thread-browser-list")
                .test_support()
                .track_focus(&self.session_list.browser_list_focus)
                .key_context(key_context::SESSIONS)
                .on_action(cx.listener(|view, _: &SessionPrevious, _, cx| view.move_browser_session_focus(false, cx)))
                .on_action(cx.listener(|view, _: &SessionNext, _, cx| view.move_browser_session_focus(true, cx)))
                .on_action(cx.listener(|view, _: &SessionFirst, _, cx| view.move_browser_session_focus_edge(true, cx)))
                .on_action(cx.listener(|view, _: &SessionLast, _, cx| view.move_browser_session_focus_edge(false, cx)))
                .on_action(
                    cx.listener(|view, _: &OpenSelectedSession, window, cx| view.activate_focused_session(window, cx)),
                )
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
                        "thread-browser-virtual-list",
                        sizes,
                        move |view, visible_range, _, cx| {
                            visible_range
                                .filter_map(|row| match rows.get(row)? {
                                    BrowserRow::Group { label, count } => {
                                        let (id, name) = match label {
                                            BrowserGroup::Pinned => (
                                                "browser-group-pinned".into(),
                                                rust_i18n::t!("app.workspace.pinned_section").to_string(),
                                            ),
                                            BrowserGroup::Workspace(workspace) => (
                                                opaque_path_element_id("browser-group", workspace).into(),
                                                workspace_short_name(workspace).to_string(),
                                            ),
                                            BrowserGroup::All => (
                                                "browser-group-all".into(),
                                                rust_i18n::t!("app.workspace.section_all_threads").to_string(),
                                            ),
                                        };
                                        Some(thread_section_header(id, name, *count, px(row_height), &row_colors))
                                    }
                                    BrowserRow::Session { index, ordinal } => {
                                        let session = sessions.get(*index)?;
                                        let session_id = session.session_id.clone();
                                        let selected = view.selected_session_id.as_deref() == Some(session_id.as_str());
                                        let label = session_display_title(&session_id, session.title.as_deref());
                                        let size_bytes = session.size_bytes;
                                        let mut meta = compact_age(session.updated_at, now).unwrap_or_default();
                                        if size_bytes > 0 {
                                            if !meta.is_empty() {
                                                meta.push_str(" · ");
                                            }
                                            meta.push_str(storage::format_bytes(size_bytes).as_str());
                                        }
                                        let enabled = view.load_session_available(&session_id);
                                        let running = view.is_session_running(&session_id);
                                        let menu_id = session_id.clone();
                                        let workspace = session.workspace.clone();
                                        let menu_workspace = workspace.clone();
                                        let pinned = view.preferences.pinned.is_thread_pinned(&workspace, &session_id);
                                        let tabbed = view.session_list.open_tabs.iter().any(|tab| tab == &session_id);
                                        let keyboard_focused = view.session_list.keyboard_focused_session.as_deref()
                                            == Some(session_id.as_str());
                                        let accessible_label = if running {
                                            rust_i18n::t!(i18n::SESSION_RUNNING_THREAD_LABEL, thread = label.as_str())
                                                .to_string()
                                        } else if selected {
                                            rust_i18n::t!(
                                                "app.navigation.current_thread_label",
                                                thread = label.as_str()
                                            )
                                            .to_string()
                                        } else {
                                            label.clone()
                                        };
                                        Some(
                                            div()
                                                .id(format!("browser-session-row-{session_id}"))
                                                .test_support()
                                                .role(gpui_kit::Role::ListItem)
                                                .when(keyboard_focused, |row| row.aria_active_descendant())
                                                .aria_label(accessible_label.clone())
                                                .aria_position_in_set(ordinal + 1)
                                                .aria_size_of_set(session_count)
                                                .aria_selected(selected)
                                                .h(px(row_height))
                                                .w_full()
                                                // Absolutely positioned so the highlight never reflows the
                                                // row; mirrors the sidebar session list.
                                                .when(keyboard_focused, |row| {
                                                    row.child(
                                                        div()
                                                            .id(format!("browser-focus-rail-{session_id}"))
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
                                                    desktop_ghost_button(format!("browser-session-{session_id}"))
                                                        .accessibility_label(accessible_label)
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .flex()
                                                                .items_center()
                                                                .gap_2()
                                                                .child(
                                                                    Icon::new(IconName::MessagesSquare).text_color(
                                                                        if selected { primary } else { muted },
                                                                    ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_sm()
                                                                        .child(label),
                                                                )
                                                                .when(running, |row| {
                                                                    row.child(running_indicator(
                                                                        format!("browser-session-running-{session_id}"),
                                                                        &row_colors,
                                                                    ))
                                                                })
                                                                .when(!meta.is_empty(), |row| {
                                                                    row.child(
                                                                        div()
                                                                            .id(format!(
                                                                                "browser-session-meta-{session_id}"
                                                                            ))
                                                                            .test_support()
                                                                            .flex_shrink_0()
                                                                            .text_xs()
                                                                            .text_color(muted)
                                                                            .child(meta),
                                                                    )
                                                                }),
                                                        )
                                                        .toggled(selected)
                                                        // Single-tab-stop list: arrows drive the shared
                                                        // highlight, so rows stay out of Tab order.
                                                        .tab_stop(false)
                                                        .desktop_disabled(!enabled)
                                                        .w_full()
                                                        .justify_start()
                                                        // Popover, not secondary: the browser panel
                                                        // itself is secondary, which would swallow
                                                        // a same-token selection fill.
                                                        .when(selected, |button| {
                                                            button.bg(popover).text_color(foreground)
                                                        })
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            // Clicking anchors the keyboard highlight as
                                                            // position memory, like sidebar rows.
                                                            this.session_list.keyboard_focused_session =
                                                                Some(session_id.clone());
                                                            if this.load_session_from_ui(session_id.clone(), window, cx)
                                                            {
                                                                this.close_browser(window, cx);
                                                            }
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
                                    }
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .track_scroll(&self.session_list.browser_scroll),
                )
                .child(Scrollbar::vertical(&self.session_list.browser_scroll))
                .into_any_element()
        };
        dismissable_route_page(
            div()
                .id("thread-browser")
                .test_support()
                .track_focus(&self.session_list.browser_focus)
                .role(gpui_kit::Role::Dialog)
                .aria_label(title.clone())
                .size_full()
                .flex()
                .flex_col()
                .rounded_xl()
                .bg(colors.secondary)
                // Fullscreen Zen has no drag strip above the floating chrome.
                .when(self.pane_layout.zen_mode && window.is_fullscreen(), |panel| panel.pt_10())
                // Inner presses stop here so the gutter only sees true
                // background presses.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(panel_header(
                    panel_title(title, &colors),
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1()
                        .child(
                            desktop_ghost_button("browser-new-session")
                                .tooltip_with_action(
                                    rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string(),
                                    &NewSession,
                                    Some(key_context::DESKTOP),
                                )
                                .label(rust_i18n::t!(i18n::NAVIGATION_NEW_THREAD).to_string())
                                .icon(IconName::Plus)
                                .small()
                                .desktop_disabled(!can_new_thread)
                                .dispatches_desktop_action(NewSession, self.focus_handle.clone()),
                        )
                        .child(
                            desktop_ghost_button("browser-close-session")
                                .tooltip_with_action(
                                    rust_i18n::t!(i18n::NAVIGATION_CLOSE_THREAD).to_string(),
                                    &CloseSession,
                                    Some(key_context::DESKTOP),
                                )
                                .label(rust_i18n::t!(i18n::NAVIGATION_CLOSE_THREAD).to_string())
                                .small()
                                .desktop_disabled(!can_close_thread)
                                .dispatches_desktop_action(CloseSession, self.focus_handle.clone()),
                        )
                        .child(
                            desktop_dismiss_button("browser-dismiss", rust_i18n::t!("app.browser.close").to_string())
                                .small()
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.request_panel_dismiss(window, cx);
                                })),
                        ),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .px_3()
                        .pb_3()
                        .child(content)
                        .when(self.session_list.session_list_has_older, |panel| {
                            panel.child(self.render_session_list_more("browser-list-more", cx))
                        }),
                ),
            cx,
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(id: &str, workspace: &str, updated_at: Option<u64>) -> SessionSummary {
        SessionSummary {
            session_id: id.to_string(),
            title: None,
            workspace: workspace.to_string(),
            completed: false,
            resumable: true,
            size_bytes: 0,
            updated_at,
        }
    }

    fn org(grouping: ThreadGrouping) -> SidebarOrganization {
        SidebarOrganization { grouping, ..Default::default() }
    }

    #[test]
    fn rows_pin_current_workspace_first_then_sort_alphabetical() {
        let sessions = vec![
            summary("zeta-old", "/work/zeta", Some(3)),
            summary("alpha-old", "/work/alpha", Some(2)),
            summary("cur-old", "/work/current", Some(1)),
        ];
        let rows =
            browser_rows(&sessions, Some("/work/current"), &org(ThreadGrouping::ByProject), &PinnedState::default());
        let groups: Vec<&str> = rows
            .iter()
            .filter_map(|row| match row {
                BrowserRow::Group { label: BrowserGroup::Workspace(workspace), .. } => Some(workspace.as_str()),
                BrowserRow::Group { .. } => None,
                BrowserRow::Session { .. } => None,
            })
            .collect();
        assert_eq!(groups, vec!["/work/current", "/work/alpha", "/work/zeta"]);
    }

    #[test]
    fn flat_grouping_drops_browser_section_headers() {
        let sessions = vec![
            summary("zeta-old", "/work/zeta", Some(3)),
            summary("alpha-old", "/work/alpha", Some(2)),
            summary("cur-old", "/work/current", Some(1)),
        ];
        let rows =
            visible_browser_rows(&sessions, Some("/work/current"), &org(ThreadGrouping::Flat), &PinnedState::default());
        assert_eq!(rows.len(), sessions.len(), "one list has no header rows");
        assert!(rows.iter().all(|row| matches!(row, BrowserRow::Session { .. })));
        assert_eq!(
            browser_session_order(
                &sessions,
                Some("/work/current"),
                &org(ThreadGrouping::Flat),
                &PinnedState::default()
            )
            .len(),
            sessions.len(),
            "keyboard order skips nothing when there are no headers"
        );
    }

    #[test]
    fn pinned_first_grouping_follows_the_shared_projection_order() {
        // Sessions arrive in the sidebar projection's order: pinned first.
        let sessions = vec![
            summary("pin-new", "/work/alpha", Some(20)),
            summary("pin-old", "/work/alpha", Some(10)),
            summary("plain-new", "/work/beta", Some(30)),
            summary("plain-old", "/work/beta", Some(5)),
        ];
        let mut pins = PinnedState::default();
        assert!(pins.toggle_thread("/work/alpha", "pin-old"));
        assert!(pins.toggle_thread("/work/alpha", "pin-new"));
        let rows = visible_browser_rows(&sessions, None, &org(ThreadGrouping::PinnedFirst), &pins);
        assert_eq!(
            rows,
            vec![
                BrowserRow::Group { label: BrowserGroup::Pinned, count: 2 },
                BrowserRow::Session { index: 0, ordinal: 0 },
                BrowserRow::Session { index: 1, ordinal: 1 },
                BrowserRow::Group { label: BrowserGroup::All, count: 2 },
                BrowserRow::Session { index: 2, ordinal: 2 },
                BrowserRow::Session { index: 3, ordinal: 3 },
            ],
            "pinned threads lead in pin order inside the browser, like the sidebar"
        );
    }

    #[test]
    fn by_project_grouping_honors_the_shared_sort_inside_a_group() {
        let sessions = vec![
            summary("pinned-older", "/work/alpha", Some(20)),
            summary("pinned-newer", "/work/alpha", Some(10)),
        ];
        let mut pins = PinnedState::default();
        assert!(pins.toggle_thread("/work/alpha", "pinned-older"));
        assert!(pins.toggle_thread("/work/alpha", "pinned-newer"));
        let manual = SidebarOrganization {
            grouping: ThreadGrouping::ByProject,
            sort: ThreadSort::ManualOrder,
            ..Default::default()
        };
        let updated = SidebarOrganization {
            grouping: ThreadGrouping::ByProject,
            sort: ThreadSort::LastUpdated,
            ..Default::default()
        };
        let ids = |organization: &SidebarOrganization| -> Vec<&str> {
            browser_rows(&sessions, None, organization, &pins)
                .into_iter()
                .filter_map(|row| match row {
                    BrowserRow::Session { index, .. } => Some(sessions[index].session_id.as_str()),
                    BrowserRow::Group { .. } => None,
                })
                .collect()
        };
        assert_eq!(ids(&manual), ["pinned-newer", "pinned-older"]);
        assert_eq!(ids(&updated), ["pinned-older", "pinned-newer"]);
    }

    #[test]
    fn rows_sort_newest_first_with_unknown_timestamps_last() {
        let sessions = vec![
            summary("unknown", "/work/main", None),
            summary("old", "/work/main", Some(10)),
            summary("new", "/work/main", Some(30)),
        ];
        let rows = browser_rows(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
        let order: Vec<&str> = rows
            .iter()
            .filter_map(|row| match row {
                BrowserRow::Session { index, .. } => Some(sessions[*index].session_id.as_str()),
                BrowserRow::Group { .. } => None,
            })
            .collect();
        assert_eq!(order, vec!["new", "old", "unknown"]);
    }

    #[test]
    fn rows_break_recency_ties_by_session_id() {
        let sessions = vec![
            summary("b-id", "/work/main", Some(7)),
            summary("a-id", "/work/main", Some(7)),
        ];
        let rows = browser_rows(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
        let order: Vec<&str> = rows
            .iter()
            .filter_map(|row| match row {
                BrowserRow::Session { index, .. } => Some(sessions[*index].session_id.as_str()),
                BrowserRow::Group { .. } => None,
            })
            .collect();
        assert_eq!(order, vec!["a-id", "b-id"]);
    }

    #[test]
    fn rows_count_groups_and_number_sessions_across_them() {
        let sessions = vec![
            summary("a1", "/work/alpha", Some(2)),
            summary("b1", "/work/beta", Some(1)),
            summary("a2", "/work/alpha", Some(3)),
        ];
        let rows = browser_rows(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
        assert_eq!(
            rows,
            vec![
                BrowserRow::Group {
                    label: BrowserGroup::Workspace("/work/alpha".into()),
                    count: 2
                },
                BrowserRow::Session { index: 2, ordinal: 0 },
                BrowserRow::Session { index: 0, ordinal: 1 },
                BrowserRow::Group {
                    label: BrowserGroup::Workspace("/work/beta".into()),
                    count: 1
                },
                BrowserRow::Session { index: 1, ordinal: 2 },
            ]
        );
    }

    #[test]
    fn rows_stay_empty_without_sessions() {
        assert!(
            browser_rows(&[], Some("/work/current"), &org(ThreadGrouping::ByProject), &PinnedState::default())
                .is_empty()
        );
    }

    #[test]
    fn compact_age_steps_through_units_at_both_sides_of_each_boundary() {
        const NOW: u64 = 10_000_000;
        let cases = [
            (0, "0s"),
            (59, "59s"),
            (60, "1m"),
            (3_599, "59m"),
            (3_600, "1h"),
            (86_399, "23h"),
            (86_400, "1d"),
            (86_400 * 45, "45d"),
        ];
        for (age, expected) in cases {
            assert_eq!(compact_age(Some(NOW - age), NOW).as_deref(), Some(expected), "age {age}");
        }
    }

    #[test]
    fn compact_age_hides_unknown_timestamps_and_saturates_future_skew() {
        assert_eq!(compact_age(None, 1_000_000), None);
        assert_eq!(compact_age(Some(1_000_001), 1_000_000).as_deref(), Some("0s"));
    }

    #[test]
    fn session_order_skips_group_headers_but_keeps_row_indices() {
        // Asymmetric groups (2 vs 1) so a header/index slip cannot hide.
        let sessions = vec![
            summary("a-old", "/work/alpha", Some(10)),
            summary("b-only", "/work/beta", Some(20)),
            summary("a-new", "/work/alpha", Some(30)),
        ];
        let order = browser_session_order(&sessions, None, &org(ThreadGrouping::ByProject), &PinnedState::default());
        assert_eq!(order, vec![(1, "a-new"), (2, "a-old"), (4, "b-only")]);
    }

    #[test]
    fn session_order_pins_current_workspace_first() {
        let sessions = vec![
            summary("a-old", "/work/alpha", Some(10)),
            summary("b-only", "/work/beta", Some(20)),
            summary("a-new", "/work/alpha", Some(30)),
        ];
        let order = browser_session_order(
            &sessions,
            Some("/work/beta"),
            &org(ThreadGrouping::ByProject),
            &PinnedState::default(),
        );
        assert_eq!(order, vec![(1, "b-only"), (3, "a-new"), (4, "a-old")]);
    }

    #[test]
    fn session_order_stays_empty_without_sessions() {
        assert!(
            browser_session_order(&[], Some("/work/current"), &org(ThreadGrouping::Flat), &PinnedState::default())
                .is_empty()
        );
    }
}
