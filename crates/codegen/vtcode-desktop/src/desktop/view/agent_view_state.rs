//! One agent's transcript, open in the Activity tab.

use super::*;
use crate::desktop::markdown::{PreparedMarkdown, prepare_markdown};
use vtcode_desktop_protocol::{SessionHistoryPage, SubagentHistoryParams, SubagentKind, SubagentMessageParams};

/// Messages asked for at a time.
const HISTORY_PAGE: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentMessage {
    /// Place in the agent's own transcript.
    pub(super) index: usize,
    pub(super) role: String,
    pub(super) text: gpui_kit::SharedString,
    /// `text` parsed once, not on every frame.
    pub(super) prepared: PreparedMarkdown,
}

struct PendingHistory {
    request_id: String,
    /// Set when it asks for messages before the ones shown.
    before: Option<usize>,
}

pub(super) struct AgentView {
    pub(super) id: String,
    child_session_id: String,
    /// Consecutive messages, oldest first.
    pub(super) messages: Vec<AgentMessage>,
    pub(super) has_earlier: bool,
    pending: Option<PendingHistory>,
    /// The agent moved on while a page was loading.
    stale: bool,
    /// `updated_at_ms` of the entry the newest page was asked for.
    seen_update: i64,
    pub(super) error: Option<String>,
    pub(super) prompt_expanded: bool,
    pub(super) input: Entity<InputState>,
    /// The message on its way to the agent.
    pub(super) sending: Option<String>,
    pub(super) send_error: Option<String>,
    pub(super) focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    from_conversation: bool,
    pub(super) scroll: ScrollHandle,
    _input_events: Subscription,
}

impl AgentView {
    pub(super) fn loading(&self) -> bool {
        self.pending.is_some()
    }

    /// Fold one page in. Earlier messages stay when the page continues them;
    /// a gap would show a transcript that never happened, so they go.
    fn merge(&mut self, page: SessionHistoryPage, before: Option<usize>) {
        let SessionHistoryPage { start_index, messages, has_earlier, .. } = page;
        let incoming: Vec<_> = messages
            .into_iter()
            .enumerate()
            .map(|(offset, message)| {
                let index = message.archive_index.unwrap_or(start_index + offset);
                let text: gpui_kit::SharedString = if message.hidden { String::new() } else { message.text }.into();
                // Following a running agent reads the newest page again.
                let known = self.messages.iter().find(|known| known.index == index && known.text == text);
                let prepared = known.map_or_else(|| prepare_markdown(&text), |known| known.prepared.clone());
                AgentMessage { index, role: message.role, text, prepared }
            })
            .collect();
        if let Some(before) = before {
            let mut earlier: Vec<_> = incoming.into_iter().filter(|message| message.index < before).collect();
            earlier.append(&mut self.messages);
            self.messages = earlier;
            self.has_earlier = has_earlier;
            return;
        }
        let first = self.messages.first().map(|message| message.index);
        let continues = self.messages.last().is_some_and(|last| last.index + 1 >= start_index);
        if continues && first.is_some_and(|first| first < start_index) {
            self.messages.retain(|message| message.index < start_index);
        } else {
            self.messages.clear();
            self.has_earlier = has_earlier;
        }
        self.messages.extend(incoming);
    }
}

impl DesktopView {
    /// Whether [`PaneTarget::Subagent`] has a transcript to show for `id`.
    pub(super) fn agent_has_view(&self, id: &str) -> bool {
        self.activity
            .entry(id)
            .is_some_and(|entry| entry.kind == SubagentKind::Delegated && entry.session_id.is_some())
    }

    /// Open one agent in the Activity tab, or its place in the list when it
    /// has no transcript of its own.
    pub(super) fn open_agent_view(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        let entry = self.activity.entry(id).filter(|_| self.agent_has_view(id));
        let Some((child_session_id, updated)) =
            entry.and_then(|entry| Some((entry.session_id.clone()?, entry.updated_at_ms)))
        else {
            self.output_viewer = None;
            self.activity.agent = None;
            let _new = self.activity.expanded.insert(format!("service-{id}"));
            self.open_side_pane_tab(SidePaneTab::Activity, window, cx);
            return;
        };
        if self.activity.agent.as_ref().is_some_and(|agent| agent.id == id) {
            self.output_viewer = None;
            self.open_side_pane_tab(SidePaneTab::Activity, window, cx);
            return;
        }
        let from_conversation =
            !self.side_pane_contains_focus(window, cx) && self.side_pane_placement(window) != SidePanePlacement::Full;
        let return_focus = if self.side_pane_contains_focus(window, cx) {
            Some(self.side_pane.content_focus.clone())
        } else {
            window.focused(cx)
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Message this agent"));
        let input_events = cx.subscribe_in(&input, window, |view, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } => view.send_agent_message(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        self.output_viewer = None;
        self.activity.agent = Some(AgentView {
            id: id.to_owned(),
            child_session_id,
            messages: Vec::new(),
            has_earlier: false,
            pending: None,
            stale: false,
            seen_update: updated,
            error: None,
            prompt_expanded: false,
            input,
            sending: None,
            send_error: None,
            focus: cx.focus_handle().tab_stop(true),
            return_focus,
            from_conversation,
            scroll: ScrollHandle::default(),
            _input_events: input_events,
        });
        self.request_agent_history(false);
        self.open_side_pane_tab(SidePaneTab::Activity, window, cx);
    }

    pub(super) fn close_agent_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(agent) = self.activity.agent.take() else {
            return;
        };
        if agent.from_conversation {
            self.uncover_conversation(window, cx);
        }
        self.restore_overlay_focus(agent.return_focus, window, cx);
        cx.notify();
    }

    /// Ask for the newest page, or for the one before what is shown.
    pub(super) fn request_agent_history(&mut self, earlier: bool) {
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let Some(agent) = self.activity.agent.as_mut() else {
            return;
        };
        if agent.pending.is_some() {
            agent.stale |= !earlier;
            return;
        }
        let before = agent.messages.first().map(|message| message.index).filter(|_| earlier);
        let params = SubagentHistoryParams {
            session_id,
            child_session_id: agent.child_session_id.clone(),
            request_id: format!("agent-{}", uuid_like_id()),
            before_index: before,
            limit: HISTORY_PAGE,
        };
        agent.pending = Some(PendingHistory { request_id: params.request_id.clone(), before });
        if !self.request(protocol::method::SUBAGENT_HISTORY, json!(params))
            && let Some(agent) = self.activity.agent.as_mut()
        {
            agent.pending = None;
            agent.error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
        }
    }

    /// Accept the page that is being waited for; any other is too late.
    pub(super) fn accept_agent_history(
        &mut self,
        request_id: &str,
        result: Option<Value>,
        error: Option<String>,
    ) -> bool {
        let Some(agent) = self.activity.agent.as_mut() else {
            return false;
        };
        let Some(pending) = agent.pending.take_if(|pending| pending.request_id == request_id) else {
            return false;
        };
        let page = result
            .and_then(|result| serde_json::from_value::<SessionHistoryPage>(result).ok())
            .filter(|page| page.request_id == request_id && page.session_id == agent.child_session_id);
        match (error, page) {
            (Some(error), _) => agent.error = Some(error),
            (None, None) => agent.error = Some("The agent's transcript could not be read.".into()),
            (None, Some(page)) => {
                let pinned = agent.scroll.offset().y + agent.scroll.max_offset().y <= px(1.);
                agent.error = None;
                agent.merge(page, pending.before);
                if pending.before.is_none() && pinned {
                    agent.scroll.scroll_to_bottom();
                }
            }
        }
        if std::mem::take(&mut agent.stale) {
            self.request_agent_history(false);
        }
        true
    }

    /// Read on when the list says that the agent did something.
    pub(super) fn follow_agent(&mut self) {
        let updated = self
            .activity
            .agent
            .as_ref()
            .and_then(|agent| self.activity.entry(&agent.id))
            .map(|entry| entry.updated_at_ms);
        let (Some(updated), Some(agent)) = (updated, self.activity.agent.as_mut()) else {
            return;
        };
        if updated != agent.seen_update {
            agent.seen_update = updated;
            self.request_agent_history(false);
        }
    }

    pub(super) fn send_agent_message(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let Some(agent) = self.activity.agent.as_mut().filter(|agent| agent.sending.is_none()) else {
            return;
        };
        let message = agent.input.read(cx).value().trim().to_owned();
        if message.is_empty() {
            return;
        }
        let params = SubagentMessageParams {
            session_id,
            agent_id: agent.id.clone(),
            message: message.clone(),
        };
        agent.send_error = None;
        agent.sending = Some(message);
        if !self.request(protocol::method::SUBAGENT_MESSAGE, json!(params))
            && let Some(agent) = self.activity.agent.as_mut()
        {
            agent.sending = None;
            agent.send_error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
        }
        cx.notify();
    }

    /// A delivered message leaves the box; a refused one stays to be sent
    /// again, as does anything typed since. When the box it came from is gone,
    /// Activity reports the refusal.
    pub(super) fn settle_agent_message(
        &mut self,
        agent_id: &str,
        message: &str,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let waiting = self.activity.agent.as_mut().filter(|agent| agent.id == agent_id);
        let Some((agent, sent)) = waiting.and_then(|agent| {
            let sent = agent.sending.take_if(|sending| sending == message)?;
            Some((agent, sent))
        }) else {
            let refused = error.is_some();
            if let Some(error) = error {
                self.activity.notice = Some(format!("Could not send the message to the agent: {error}"));
            }
            return refused;
        };
        if let Some(error) = error {
            agent.send_error = Some(error);
            return true;
        }
        if agent.input.read(cx).value().trim() == sent {
            agent.input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.request_agent_history(false);
        true
    }
}
