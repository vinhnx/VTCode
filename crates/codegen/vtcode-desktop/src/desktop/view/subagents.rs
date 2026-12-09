//! Subagents tab in the Utilities pane: one tab per subagent, each showing
//! the agent's status, collapsible details, and its read-only transcript.
//!
//! Tabs come from the service's `session/subagents` notification, which
//! forwards the CLI local-agents list unchanged, so the desktop and terminal
//! show one view. Transcripts page through `session/subagent/history`; the
//! service checks the child belongs to the selected session. Only the
//! selected tab's transcript is loaded, and only while the Subagents tab is
//! showing.
//!
//! The transcript follows the child: every [`VIEWER_FOLLOW_INTERVAL`] it
//! re-reads the newest page if the child's row changed since the last read,
//! plus once more on the next tick, since the child's archive checkpoint
//! trails its live events by up to one interval. A read loads the whole
//! archive on the service, so an unchanged row is never re-read. The row's
//! live preview, built from the child's thread events, is shown in the
//! details and so covers a tool call still running.

use super::*;

mod panel_render;

/// Most transcript messages the viewer retains (three service pages).
const MAX_VIEWER_MESSAGES: usize = 3 * protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES;
/// Preview lines in a tab's details.
const DETAILS_PREVIEW_LINES: usize = 6;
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

/// Read-only transcript of the selected tab's child.
pub(super) struct SubagentViewer {
    child_session_id: String,
    messages: Vec<SessionHistoryMessage>,
    start_index: usize,
    has_earlier: bool,
    pending: Option<(String, PageKind)>,
    error: Option<String>,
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

/// Subagent tabs and transcript state, owned by the inspector.
#[derive(Default)]
pub(super) struct SubagentsState {
    pub(super) utilities_tab: UtilitiesTab,
    entries: Vec<protocol::SubagentSummary>,
    truncated: bool,
    /// Entry id of the selected tab.
    selected: Option<String>,
    /// Details collapsed to one header line, giving the transcript the pane.
    /// Kept across tabs and sessions: it is a layout preference.
    details_collapsed: bool,
    pub(super) viewer: Option<SubagentViewer>,
}

impl SubagentsState {
    /// Forget everything tied to the previous session.
    pub(super) fn reset(&mut self) {
        self.entries.clear();
        self.truncated = false;
        self.selected = None;
        self.viewer = None;
    }

    /// The selected tab's entry, falling back to the first live entry, then
    /// the first entry, so a non-empty list always shows a tab.
    fn selected_entry(&self) -> Option<&protocol::SubagentSummary> {
        self.selected
            .as_deref()
            .and_then(|id| self.entries.iter().find(|entry| entry.id == id))
            .or_else(|| self.entries.iter().find(|entry| entry.state.is_live()))
            .or_else(|| self.entries.first())
    }

    #[cfg(test)]
    pub(super) fn selected_id(&self) -> Option<&str> {
        self.selected_entry().map(|entry| entry.id.as_str())
    }

    #[cfg(test)]
    pub(super) fn viewer_child(&self) -> Option<&str> {
        self.viewer.as_ref().map(|viewer| viewer.child_session_id.as_str())
    }

    #[cfg(test)]
    pub(super) fn details_collapsed(&self) -> bool {
        self.details_collapsed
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
    let key = match state {
        State::Queued => "app.subagents.state_queued",
        State::Starting => "app.subagents.state_starting",
        State::Running => "app.subagents.state_running",
        State::Waiting => "app.subagents.state_waiting",
        State::Completed => "app.subagents.state_completed",
        State::Failed => "app.subagents.state_failed",
        State::Closed => "app.subagents.state_closed",
        State::Stopped => "app.subagents.state_stopped",
        State::Error => "app.subagents.state_error",
        State::Exited => {
            return exit_code.map_or_else(
                || rust_i18n::t!("app.subagents.state_exited").to_string(),
                |code| rust_i18n::t!("app.subagents.state_exited_code", code = code).to_string(),
            );
        }
        State::Unknown => "app.subagents.state_unknown",
    };
    rust_i18n::t!(key).to_string()
}

fn kind_label(kind: protocol::SubagentKind) -> String {
    match kind {
        protocol::SubagentKind::Delegated => rust_i18n::t!("app.subagents.kind_delegated"),
        protocol::SubagentKind::Background => rust_i18n::t!("app.subagents.kind_background"),
        protocol::SubagentKind::ExecSession => rust_i18n::t!("app.subagents.kind_command"),
    }
    .to_string()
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
    bounded_agent_targets(single.chain(many))
}

/// Non-blank ids, trimmed and deduplicated in order, at most
/// [`MAX_AGENT_ROW_LINKS`].
fn bounded_agent_targets<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<gpui_kit::SharedString> {
    let mut targets = Vec::<gpui_kit::SharedString>::new();
    for id in ids.map(str::trim).filter(|id| !id.is_empty()) {
        if targets.len() == MAX_AGENT_ROW_LINKS {
            break;
        }
        if !targets.iter().any(|known| known.as_ref() == id) {
            targets.push(id.to_owned().into());
        }
    }
    targets
}

/// Child agent ids a tool result names (`ToolOutputItem::subagent_ids`, set
/// for `agent`-family results), bounded like [`agent_call_targets`]. A spawn
/// row gets its link from here, since the child id exists only after the call.
pub(super) fn agent_output_targets(output: &vtcode_exec_events::ToolOutputItem) -> Vec<gpui_kit::SharedString> {
    bounded_agent_targets(output.subagent_ids.iter().map(String::as_str))
}

/// Messages the viewer shows: visible user and assistant turns plus the
/// child's tool calls, which the service sends as one-line headlines.
/// Empty rows (an assistant turn that only called tools) are skipped.
fn visible_message(message: &SessionHistoryMessage) -> bool {
    !message.hidden && !message.text.trim().is_empty() && matches!(message.role.as_str(), "user" | "assistant" | "tool")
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
        let new_live_child = changed
            .entries
            .iter()
            .find(|entry| {
                entry.kind == protocol::SubagentKind::Delegated
                    && entry.state.is_live()
                    && !state.entries.iter().any(|known| known.id == entry.id)
            })
            .map(|entry| entry.id.clone());
        state.entries = changed.entries;
        state.truncated = changed.truncated;
        if let Some(child) = new_live_child {
            // Follow the newest child unless the reader picked one still running.
            let reading_live = state
                .selected
                .as_deref()
                .and_then(|id| state.entries.iter().find(|entry| entry.id == id))
                .is_some_and(|entry| entry.state.is_live());
            if !reading_live {
                state.selected = Some(child);
            }
            self.reveal_subagents_for_new_child(cx);
        }
        self.sync_subagent_transcript(cx);
        cx.notify();
        true
    }

    /// Link an `agent`-family row to the children its arguments address. A
    /// spawn names none there; its link comes from the output
    /// ([`agent_output_targets`]), which an invocation update must not clear.
    pub(super) fn link_agent_call_targets(&mut self, id: &str, details: &vtcode_exec_events::ThreadItemDetails) {
        let targets = agent_call_targets(details);
        if !targets.is_empty() {
            self.transcript.set_agent_targets(id, targets);
        }
    }

    /// Show the Subagents list when the agent starts a new child, as the CLI
    /// opens its Local Agents panel. Never takes over another inspector tab
    /// the user is reading, and never breaks out of Zen.
    fn reveal_subagents_for_new_child(&mut self, cx: &mut Context<Self>) {
        let reading_other_tab =
            self.inspector.inspector_open && self.inspector.inspector_tab != InspectorTab::Utilities;
        if reading_other_tab || self.pane_layout.zen_mode {
            return;
        }
        self.set_utilities_tab(UtilitiesTab::Subagents, cx);
        self.reveal_inspector_tab(InspectorTab::Utilities, cx);
    }

    pub(super) fn set_utilities_tab(&mut self, tab: UtilitiesTab, cx: &mut Context<Self>) {
        if self.inspector.subagents.utilities_tab != tab {
            self.inspector.subagents.utilities_tab = tab;
            self.sync_subagent_transcript(cx);
            cx.notify();
        }
    }

    /// Select one subagent tab.
    pub(super) fn select_subagent(&mut self, id: String, cx: &mut Context<Self>) {
        self.inspector.subagents.selected = Some(id);
        self.sync_subagent_transcript(cx);
        cx.notify();
    }

    /// A transcript `View` link: open Utilities > Subagents on that child's
    /// tab. An explicit request, so it opens the inspector even in Zen.
    pub(super) fn show_subagent(&mut self, id: String, cx: &mut Context<Self>) {
        self.inspector.subagents.selected = Some(id);
        self.set_utilities_tab(UtilitiesTab::Subagents, cx);
        self.open_inspector_tab(InspectorTab::Utilities, cx);
        self.sync_subagent_transcript(cx);
        cx.notify();
    }

    pub(super) fn toggle_subagent_details(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.inspector.subagents;
        state.details_collapsed = !state.details_collapsed;
        cx.notify();
    }

    /// Point the transcript at the selected tab's child: load it when the
    /// Subagents tab shows a child with a transcript, drop it otherwise, so
    /// nothing follows a child nobody is looking at.
    fn sync_subagent_transcript(&mut self, cx: &mut Context<Self>) {
        let state = &self.inspector.subagents;
        let wanted = (state.utilities_tab == UtilitiesTab::Subagents)
            .then(|| state.selected_entry().and_then(|entry| entry.session_id.clone()))
            .flatten();
        let current = state.viewer.as_ref().map(|viewer| viewer.child_session_id.as_str());
        if wanted.as_deref() == current {
            return;
        }
        match wanted {
            Some(child_session_id) => self.open_subagent_transcript(child_session_id, cx),
            None => self.inspector.subagents.viewer = None,
        }
    }

    fn open_subagent_transcript(&mut self, child_session_id: String, cx: &mut Context<Self>) {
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
            messages: Vec::new(),
            start_index: 0,
            has_earlier: false,
            pending: None,
            error: None,
            scroll: ScrollHandle::default(),
            follows_newest: true,
            read_row,
            trailing_read: false,
            _follow_task: follow_task,
        });
        // A manual read that cannot be sent reports it in the transcript.
        let _ = self.request_subagent_page(PageKind::Newest, cx);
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
            viewer.error = Some(rust_i18n::t!("app.subagents.invalid_page").to_string());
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
}
