//! Subagents tab in the Utilities pane and its read-only transcript viewer.
//!
//! Rows come from the service's `session/subagents` notification, which
//! forwards the CLI local-agents list unchanged, so the desktop and terminal
//! show one view. Transcripts page through `session/subagent/history`; the
//! service checks the child belongs to the selected session.
//!
//! The viewer follows the child: every [`VIEWER_FOLLOW_INTERVAL`] it
//! re-reads the newest page if the child's row changed since the last read,
//! plus once more on the next tick, since the child's archive checkpoint
//! trails its live events by up to one interval. A read loads the whole
//! archive on the service, so an unchanged row is never re-read. The row's
//! live preview, built from the child's thread events, is shown as a footer
//! and so covers a tool call still running.

use super::*;

/// Most transcript messages the viewer retains (three service pages).
const MAX_VIEWER_MESSAGES: usize = 3 * protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES;
/// Preview lines shown per subagent row.
const ROW_PREVIEW_LINES: usize = 3;
/// Preview lines in the viewer's live-activity footer.
const VIEWER_ACTIVITY_LINES: usize = 6;
/// How often an open viewer re-reads a live child's newest page; matches the
/// child's archive checkpoint interval.
pub(super) const VIEWER_FOLLOW_INTERVAL: Duration = Duration::from_secs(2);

/// Sub-tab selected inside the Utilities pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum UtilitiesTab {
    #[default]
    Overview,
    Subagents,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageKind {
    Newest,
    Earlier,
    /// Background re-read of the newest page while following a live child.
    Follow,
}

/// The row fields that move as a child makes progress.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RowProgress {
    state: protocol::SubagentRunState,
    updated_at_ms: i64,
    preview: String,
}

impl RowProgress {
    fn of(entry: &protocol::SubagentSummary) -> Self {
        Self {
            state: entry.state,
            updated_at_ms: entry.updated_at_ms,
            preview: entry.preview.clone(),
        }
    }
}

/// Read-only view of one child transcript.
pub(super) struct SubagentViewer {
    child_session_id: String,
    title: gpui_kit::SharedString,
    messages: Vec<SessionHistoryMessage>,
    start_index: usize,
    has_earlier: bool,
    pending: Option<(String, PageKind)>,
    error: Option<String>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    scroll: ScrollHandle,
    /// Showing only the newest page. Loading earlier messages pauses
    /// following, since a newest-page read would replace them; Refresh resumes.
    follows_newest: bool,
    /// The row as of the last read; a different row means new progress.
    read_row: Option<RowProgress>,
    /// A change was read on the previous tick; read once more for the
    /// archive checkpoint that trails it.
    trailing_read: bool,
    /// Follow ticker; dropped, and so cancelled, with the viewer.
    _follow_task: Task<()>,
}

#[cfg(test)]
impl SubagentViewer {
    pub(super) fn pending_request_id(&self) -> Option<String> {
        self.pending.as_ref().map(|(id, _)| id.clone())
    }
}

/// Subagent list and viewer state, owned by the inspector.
#[derive(Default)]
pub(super) struct SubagentsState {
    pub(super) utilities_tab: UtilitiesTab,
    entries: Vec<protocol::SubagentSummary>,
    truncated: bool,
    pub(super) viewer: Option<SubagentViewer>,
}

impl SubagentsState {
    /// Forget everything tied to the previous session.
    pub(super) fn reset(&mut self) {
        self.entries.clear();
        self.truncated = false;
        self.viewer = None;
    }

    #[cfg(test)]
    pub(super) fn entries(&self) -> &[protocol::SubagentSummary] {
        &self.entries
    }

    #[cfg(test)]
    pub(super) fn viewer_messages(&self) -> Option<Vec<(String, String)>> {
        self.viewer.as_ref().map(|viewer| {
            viewer
                .messages
                .iter()
                .map(|message| (message.role.clone(), message.text.clone()))
                .collect()
        })
    }
}

fn state_label(state: protocol::SubagentRunState, exit_code: Option<i32>) -> String {
    use protocol::SubagentRunState as State;
    match state {
        State::Queued => "Queued".into(),
        State::Starting => "Starting".into(),
        State::Running => "Running".into(),
        State::Waiting => "Waiting".into(),
        State::Completed => "Completed".into(),
        State::Failed => "Failed".into(),
        State::Closed => "Closed".into(),
        State::Stopped => "Stopped".into(),
        State::Error => "Error".into(),
        State::Exited => exit_code.map_or_else(|| "Exited".into(), |code| format!("Exited ({code})")),
        State::Unknown => "Unknown".into(),
    }
}

fn kind_label(kind: protocol::SubagentKind) -> &'static str {
    match kind {
        protocol::SubagentKind::Delegated => "Subagent",
        protocol::SubagentKind::Background => "Background",
        protocol::SubagentKind::ExecSession => "Command",
    }
}

/// Last `lines` non-empty lines of a preview.
fn preview_tail(preview: &str, lines: usize) -> String {
    let tail = preview
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>();
    let skip = tail.len().saturating_sub(lines);
    tail.into_iter().skip(skip).collect::<Vec<_>>().join("\n")
}

/// Most child links one `agent` row offers (the `send_input` target cap).
const MAX_AGENT_ROW_LINKS: usize = 16;

/// Child agent ids an `agent`-family invocation addressed: `id` then `ids`,
/// deduplicated in order and bounded. Empty for every other item, so a
/// non-invocation re-projection never clears links it cannot see.
pub(super) fn agent_call_targets(details: &vtcode_exec_events::ThreadItemDetails) -> Vec<gpui_kit::SharedString> {
    use vtcode_commons::tool_types::tool_names;
    let vtcode_exec_events::ThreadItemDetails::ToolInvocation(tool) = details else {
        return Vec::new();
    };
    let name = vtcode_commons::tool_headlines::strip_mcp_prefix(&tool.tool_name);
    let family = [
        tool_names::AGENT,
        tool_names::SEND_INPUT,
        tool_names::WAIT_AGENT,
        tool_names::RESUME_AGENT,
        tool_names::CLOSE_AGENT,
    ];
    let Some(args) = tool.arguments.as_ref().filter(|_| family.contains(&name)) else {
        return Vec::new();
    };
    let single = args.get("id").and_then(Value::as_str).into_iter();
    let many = args
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut targets = Vec::<gpui_kit::SharedString>::new();
    for id in single.chain(many).map(str::trim).filter(|id| !id.is_empty()) {
        if targets.len() == MAX_AGENT_ROW_LINKS {
            break;
        }
        if !targets.iter().any(|known| known.as_ref() == id) {
            targets.push(id.to_owned().into());
        }
    }
    targets
}

/// Messages the viewer shows: visible user and assistant turns.
fn visible_message(message: &SessionHistoryMessage) -> bool {
    !message.hidden && matches!(message.role.as_str(), "user" | "assistant")
}

impl DesktopView {
    /// Apply a `session/subagents` notification for the selected session.
    pub(super) fn handle_subagents_changed(
        &mut self,
        changed: protocol::SubagentsChanged,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected_session_id.as_deref() != Some(changed.session_id.as_str()) {
            return false;
        }
        let state = &mut self.inspector.subagents;
        if state.entries == changed.entries && state.truncated == changed.truncated {
            return false;
        }
        state.entries = changed.entries;
        state.truncated = changed.truncated;
        cx.notify();
        true
    }

    pub(super) fn set_utilities_tab(&mut self, tab: UtilitiesTab, cx: &mut Context<Self>) {
        if self.inspector.subagents.utilities_tab != tab {
            self.inspector.subagents.utilities_tab = tab;
            cx.notify();
        }
    }

    pub(super) fn render_utilities_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.inspector.subagents.utilities_tab;
        let live = self
            .inspector
            .subagents
            .entries
            .iter()
            .filter(|entry| entry.state.is_live())
            .count();
        let subagents_label = if live == 0 {
            "Subagents".to_string()
        } else {
            format!("Subagents ({live})")
        };
        div()
            .id("utilities-tabs")
            .test_support()
            .role(gpui_kit::Role::TabList)
            .flex()
            .gap_1()
            .pb_2()
            .child(
                desktop_ghost_button("utilities-tab-overview")
                    .label("Overview")
                    .small()
                    .toggled(active == UtilitiesTab::Overview)
                    .selected(active == UtilitiesTab::Overview)
                    .on_click(cx.listener(|view, _, _, cx| view.set_utilities_tab(UtilitiesTab::Overview, cx))),
            )
            .child(
                desktop_ghost_button("utilities-tab-subagents")
                    .label(subagents_label.clone())
                    .accessibility_label(subagents_label)
                    .small()
                    .toggled(active == UtilitiesTab::Subagents)
                    .selected(active == UtilitiesTab::Subagents)
                    .on_click(cx.listener(|view, _, _, cx| view.set_utilities_tab(UtilitiesTab::Subagents, cx))),
            )
            .into_any_element()
    }

    pub(super) fn render_subagents_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let state = &self.inspector.subagents;
        let mut list = div().id("subagents-list").test_support().flex().flex_col().gap_2();
        if state.entries.is_empty() {
            return list
                .child(
                    div()
                        .id("subagents-empty")
                        .test_support()
                        .py_2()
                        .text_sm()
                        .text_color(colors.muted_foreground)
                        .child("No subagents in this thread yet. Delegated agents, background subagents, and long-running commands appear here."),
                )
                .into_any_element();
        }
        for (index, entry) in state.entries.iter().enumerate() {
            let status = state_label(entry.state, entry.exit_code);
            let tone = match entry.state {
                protocol::SubagentRunState::Failed | protocol::SubagentRunState::Error => colors.danger,
                protocol::SubagentRunState::Completed => colors.success,
                _ => colors.muted_foreground,
            };
            let preview = preview_tail(&entry.preview, ROW_PREVIEW_LINES);
            let mut row = div()
                .id(gpui_kit::SharedString::from(format!("subagent-row-{index}")))
                .test_support()
                .role(gpui_kit::Role::Group)
                .aria_label(format!("{}: {status}", entry.display_label))
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_md()
                .bg(colors.secondary)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_medium()
                                .child(entry.display_label.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child(kind_label(entry.kind)),
                        )
                        // The label always names the state; tint is supplemental.
                        .child(div().text_xs().text_color(tone).child(status)),
                )
                .when_some(entry.summary.clone(), |row, summary| {
                    row.child(div().text_xs().text_color(colors.muted_foreground).child(summary))
                })
                .when(!preview.is_empty(), |row| {
                    row.child(
                        div()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(colors.muted_foreground)
                            .child(preview),
                    )
                });
            if let Some(child_session_id) = entry.session_id.clone() {
                let title: gpui_kit::SharedString = entry.display_label.clone().into();
                row = row.child(
                    desktop_ghost_button(gpui_kit::SharedString::from(format!("subagent-view-{index}")))
                        .label("View transcript")
                        .icon(IconName::File)
                        .small()
                        .accessibility_label(format!("View {} transcript", entry.display_label))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_subagent_viewer(child_session_id.clone(), title.clone(), window, cx);
                        })),
                );
            }
            list = list.child(row);
        }
        if state.truncated {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(format!("Showing the {} most recent entries.", protocol::MAX_SUBAGENT_ENTRIES)),
            );
        }
        list.into_any_element()
    }

    pub(super) fn open_subagent_viewer(
        &mut self,
        child_session_id: String,
        title: gpui_kit::SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window, cx);
        let read_row = self.subagent_entry(&child_session_id).map(RowProgress::of);
        let follow_task = cx.spawn(async move |weak_view, cx| {
            loop {
                cx.background_executor().timer(VIEWER_FOLLOW_INTERVAL).await;
                let open = weak_view
                    .update(cx, |view, cx| view.follow_subagent_viewer(cx))
                    .unwrap_or(false);
                if !open {
                    break;
                }
            }
        });
        self.inspector.subagents.viewer = Some(SubagentViewer {
            child_session_id,
            title,
            messages: Vec::new(),
            start_index: 0,
            has_earlier: false,
            pending: None,
            error: None,
            return_focus: window.focused(cx).filter(|focused| focused != &focus),
            focus,
            scroll: ScrollHandle::default(),
            follows_newest: true,
            read_row,
            trailing_read: false,
            _follow_task: follow_task,
        });
        // A manual read that cannot be sent reports it in the viewer.
        let _ = self.request_subagent_page(PageKind::Newest, cx);
    }

    /// Transcript links for the children an `agent` row addressed. Only
    /// children the live list still reports with a transcript get a link, so
    /// a restored row for a vanished child renders nothing rather than a
    /// broken affordance.
    pub(super) fn render_agent_target_links(
        &self,
        item_id: &str,
        targets: &[gpui_kit::SharedString],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let links = targets
            .iter()
            .filter_map(|target| {
                self.inspector
                    .subagents
                    .entries
                    .iter()
                    .find(|entry| entry.id == target.as_ref())
                    .and_then(|entry| Some((entry.session_id.clone()?, entry.display_label.clone())))
            })
            .enumerate()
            .map(|(index, (session_id, label))| {
                let title: gpui_kit::SharedString = label.clone().into();
                desktop_ghost_button(gpui_kit::SharedString::from(format!("agent-transcript-{item_id}-{index}")))
                    .label(format!("View {label}"))
                    .accessibility_label(format!("View {label} transcript"))
                    .small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_subagent_viewer(session_id.clone(), title.clone(), window, cx);
                    }))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        (!links.is_empty()).then(|| {
            div()
                .id(gpui_kit::SharedString::from(format!("agent-transcript-links-{item_id}")))
                .test_support()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(links)
                .into_any_element()
        })
    }

    /// The list row for a child session, when the service still reports it.
    fn subagent_entry(&self, child_session_id: &str) -> Option<&protocol::SubagentSummary> {
        self.inspector
            .subagents
            .entries
            .iter()
            .find(|entry| entry.session_id.as_deref() == Some(child_session_id))
    }

    /// One follow tick. Returns `false` once the viewer is closed so the
    /// ticker stops. Skips while a read is in flight or earlier pages are
    /// loaded; the change stays pending and is read on a later tick.
    fn follow_subagent_viewer(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(viewer) = self.inspector.subagents.viewer.as_ref() else {
            return false;
        };
        if viewer.pending.is_some() || !viewer.follows_newest {
            return true;
        }
        let row = self.subagent_entry(&viewer.child_session_id).map(RowProgress::of);
        let changed = row != viewer.read_row;
        if !changed && !viewer.trailing_read {
            return true;
        }
        // Only a read that was actually sent settles the change.
        if self.request_subagent_page(PageKind::Follow, cx)
            && let Some(viewer) = self.inspector.subagents.viewer.as_mut()
        {
            viewer.read_row = row;
            viewer.trailing_read = changed;
        }
        true
    }

    /// Send a page request; returns whether it was sent.
    fn request_subagent_page(&mut self, kind: PageKind, cx: &mut Context<Self>) -> bool {
        let Some(session_id) = self.selected_session_id.clone() else {
            return false;
        };
        let Some(viewer) = self.inspector.subagents.viewer.as_ref() else {
            return false;
        };
        // An earlier page asks only for what still fits under the viewer cap,
        // so merging it never trims rows and `start_index` stays exact.
        let (before_index, limit) = match kind {
            PageKind::Newest | PageKind::Follow => (None, protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES),
            PageKind::Earlier if viewer.has_earlier && viewer.messages.len() < MAX_VIEWER_MESSAGES => (
                Some(viewer.start_index),
                (MAX_VIEWER_MESSAGES - viewer.messages.len()).min(protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES),
            ),
            PageKind::Earlier => return false,
        };
        let request_id = uuid_like_id();
        let params = protocol::SubagentHistoryParams {
            session_id,
            child_session_id: viewer.child_session_id.clone(),
            request_id: request_id.clone(),
            before_index,
            limit,
        };
        let sent = serde_json::to_value(params)
            .ok()
            .is_some_and(|params| self.request(protocol::method::SUBAGENT_HISTORY, params));
        let row = self.subagent_entry(&viewer.child_session_id).map(RowProgress::of);
        if let Some(viewer) = self.inspector.subagents.viewer.as_mut() {
            if sent {
                viewer.pending = Some((request_id, kind));
                // A manual newest read covers the row's progress so far.
                if kind == PageKind::Newest {
                    viewer.read_row = row;
                    viewer.trailing_read = false;
                }
                // A background read keeps a visible error until it succeeds.
                if kind != PageKind::Follow {
                    viewer.error = None;
                }
            } else if kind != PageKind::Follow {
                viewer.error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
            }
        }
        // A background read changes nothing visible until its reply lands.
        if kind != PageKind::Follow {
            cx.notify();
        }
        sent
    }

    /// Apply a `session/subagent/history` page; stale or foreign pages drop.
    pub(super) fn apply_subagent_history(&mut self, result: Value, cx: &mut Context<Self>) {
        let Some(viewer) = self.inspector.subagents.viewer.as_mut() else {
            return;
        };
        let Some((request_id, kind)) = viewer.pending.as_ref() else {
            return;
        };
        // A reply that cannot be matched to the pending request is stale or
        // foreign; only the pending request's own reply may fail the viewer.
        let echoed_id = result.get("requestId").and_then(Value::as_str);
        if echoed_id.is_some_and(|id| id != request_id.as_str()) {
            return;
        }
        let Ok(page) = serde_json::from_value::<SessionHistoryPage>(result) else {
            viewer.pending = None;
            viewer.error = Some("The service returned an invalid transcript page.".into());
            cx.notify();
            return;
        };
        if *request_id != page.request_id || page.session_id != viewer.child_session_id {
            return;
        }
        let kind = *kind;
        viewer.pending = None;
        let visible = page.messages.into_iter().filter(visible_message);
        match kind {
            PageKind::Newest => {
                viewer.messages = visible.collect();
                viewer.scroll.set_offset(point(px(0.), px(0.)));
                viewer.follows_newest = true;
            }
            PageKind::Follow => {
                let messages = visible.collect::<Vec<_>>();
                let unchanged = messages == viewer.messages
                    && viewer.start_index == page.start_index
                    && viewer.has_earlier == page.has_earlier
                    && viewer.error.is_none();
                if unchanged {
                    return;
                }
                // Keep the reader's scroll position while the child runs.
                viewer.messages = messages;
                viewer.error = None;
            }
            PageKind::Earlier => {
                let mut combined = visible.collect::<Vec<_>>();
                combined.append(&mut viewer.messages);
                viewer.messages = combined;
                viewer.follows_newest = false;
            }
        }
        // Bounded requests keep this a no-op; if a service over-delivers,
        // drop the newest rows so `start_index` still names the oldest one.
        viewer.messages.truncate(MAX_VIEWER_MESSAGES);
        viewer.start_index = page.start_index;
        viewer.has_earlier = page.has_earlier;
        cx.notify();
    }

    pub(super) fn fail_subagent_history(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(viewer) = self.inspector.subagents.viewer.as_mut() {
            viewer.pending = None;
            viewer.error = Some(error);
            cx.notify();
        }
    }

    pub(super) fn close_subagent_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.inspector.subagents.viewer.take().and_then(|viewer| viewer.return_focus);
        self.restore_overlay_focus(focus, window, cx);
        cx.notify();
    }

    pub(super) fn render_subagent_viewer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(viewer) = self.inspector.subagents.viewer.as_ref() else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors;
        let loading = viewer.pending.as_ref().is_some_and(|(_, kind)| *kind != PageKind::Follow);
        let activity = self
            .subagent_entry(&viewer.child_session_id)
            .filter(|entry| entry.state.is_live())
            .map(|entry| preview_tail(&entry.preview, VIEWER_ACTIVITY_LINES))
            .filter(|tail| !tail.is_empty());
        let live = activity.is_some();
        let can_load_earlier = viewer.has_earlier && viewer.messages.len() < MAX_VIEWER_MESSAGES && !loading;
        let messages = viewer
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                let user = message.role == "user";
                let source: gpui_kit::SharedString = message.text.clone().into();
                let prepared = prepared_markdown(&source);
                div()
                    .id(gpui_kit::SharedString::from(format!("subagent-message-{index}")))
                    .test_support()
                    .aria_label(prepared.accessible_text.clone())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .when(user, |bubble| bubble.bg(colors.secondary))
                    .child(div().text_xs().text_color(colors.muted_foreground).child(if user {
                        "Message"
                    } else {
                        "Subagent"
                    }))
                    .child(render_markdown_with_style(
                        format!("subagent-message-text-{index}"),
                        prepared.markdown,
                        false,
                        markdown_style(cx),
                    ))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let empty = messages.is_empty() && !loading && viewer.error.is_none();
        div()
            .id("subagent-viewer")
            .test_support()
            .track_focus(&viewer.focus)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(div().flex_1().min_w_0().truncate().font_medium().child(viewer.title.clone()))
                    .child(
                        desktop_ghost_button("subagent-viewer-refresh")
                            .label("Refresh")
                            .small()
                            .desktop_disabled(loading)
                            .on_click(cx.listener(|view, _, _, cx| {
                                // A manual read that cannot be sent reports it in the viewer.
                                let _ = view.request_subagent_page(PageKind::Newest, cx);
                            })),
                    )
                    .child(
                        desktop_ghost_button("close-subagent-viewer")
                            .label("Close")
                            .small()
                            .on_click(cx.listener(|view, _, window, cx| view.close_subagent_viewer(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("subagent-viewer-readonly")
                    .test_support()
                    .px_3()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child("This chat is read-only. Message the subagent from the main thread."),
            )
            .when(viewer.has_earlier, |panel| {
                panel.child(
                    div().px_3().py_1().child(
                        desktop_ghost_button("subagent-viewer-earlier")
                            .label("Load earlier messages")
                            .small()
                            .desktop_disabled(!can_load_earlier)
                            .on_click(cx.listener(|view, _, _, cx| {
                                // A manual read that cannot be sent reports it in the viewer.
                                let _ = view.request_subagent_page(PageKind::Earlier, cx);
                            })),
                    ),
                )
            })
            .when(loading, |panel| {
                panel.child(
                    div()
                        .id("subagent-viewer-loading")
                        .test_support()
                        .px_3()
                        .text_sm()
                        .child("Loading transcript…"),
                )
            })
            .when_some(viewer.error.clone(), |panel, error| {
                panel.child(warning_alert("subagent-viewer-error", error, &colors))
            })
            .when(empty, |panel| {
                panel.child(div().px_3().text_sm().text_color(colors.muted_foreground).child(if live {
                    "No transcript has been saved yet. It appears here as the subagent runs."
                } else {
                    "No transcript has been saved yet. Refresh after the subagent makes progress."
                }))
            })
            .child(
                div()
                    .id("subagent-viewer-body")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&viewer.scroll)
                    .overflow_y_scroll()
                    .vertical_scrollbar(&viewer.scroll)
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(messages),
            )
            .when_some(activity, |panel, activity| {
                panel.child(
                    div()
                        .id("subagent-viewer-activity")
                        .test_support()
                        .aria_label(format!("Live activity: {activity}"))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(colors.border)
                        .child(div().text_xs().text_color(colors.muted_foreground).child("Live activity"))
                        .child(div().text_sm().whitespace_normal().child(activity)),
                )
            })
            .into_any_element()
    }
}
