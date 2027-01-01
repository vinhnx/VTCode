//! One agent's transcript in the Activity tab: which pages it accepts, how it
//! keeps up, and what happens to a message that is not delivered.

use super::super::{PaneTarget, SidePaneTab};
use super::*;
use crate::desktop::task_requests::TaskRequest;
use vtcode_desktop_protocol::{SubagentKind, SubagentRunState, SubagentSummary, SubagentsChanged};

pub(super) fn publish_agent(
    view: &mut DesktopView,
    state: SubagentRunState,
    updated_at_ms: i64,
    cx: &mut gpui_kit::Context<DesktopView>,
) {
    let session_id = view.selected_session_id.get_or_insert_with(|| "session".into()).clone();
    let entry = SubagentSummary {
        id: "agent-1".into(),
        session_id: Some("child".into()),
        display_label: "Find the bug".into(),
        agent_name: "explorer".into(),
        color: None,
        kind: SubagentKind::Delegated,
        state,
        exit_code: None,
        summary: None,
        preview: "looking".into(),
        updated_at_ms,
        started_at_ms: None,
    };
    view.handle_backend_event(
        BackendEvent::Subagents(SubagentsChanged { session_id, entries: vec![entry], truncated: false }),
        cx,
    );
}

fn message_request(message: &str) -> TaskRequest {
    TaskRequest::Message {
        session_id: "session".into(),
        agent_id: "agent-1".into(),
        message: message.into(),
    }
}

struct Opened {
    window: AnyWindowHandle,
    view: Entity<DesktopView>,
    requests: tokio::sync::mpsc::Receiver<BackendCommand>,
}

impl Opened {
    fn new(cx: &mut TestAppContext) -> Self {
        let (window, view) = open_desktop_sized(cx, 1280., 900.);
        let (commands, requests) = tokio::sync::mpsc::channel(8);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.backend = Some(BackendHandle { commands });
                view.pane_layout.sidebar_open = false;
                publish_agent(view, SubagentRunState::Running, 1, cx);
                view.open_pane_target(PaneTarget::Subagent { id: "agent-1".into() }, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        Self { window, view, requests }
    }

    /// The next history request: its id, and where it reads up to.
    fn history_request(&mut self) -> (String, Option<u64>) {
        let BackendCommand::Request { method, params } = self.requests.try_recv().expect("a history request") else {
            panic!("expected a request");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::SUBAGENT_HISTORY);
        assert_eq!((&params["sessionId"], &params["childSessionId"]), (&json!("session"), &json!("child")));
        (params["requestId"].as_str().unwrap().into(), params["beforeIndex"].as_u64())
    }

    fn answer(&self, request_id: &str, start: usize, texts: &[&str], cx: &mut TestAppContext) -> bool {
        let messages: Vec<_> = texts
            .iter()
            .enumerate()
            .map(|(offset, text)| {
                json!({ "archiveIndex": start + offset, "role": if start + offset == 0 { "user" } else { "assistant" }, "text": text })
            })
            .collect();
        let page = json!({
            "sessionId": "child", "requestId": request_id, "startIndex": start,
            "messages": messages, "hasEarlier": start > 0,
        });
        self.settle(TaskRequest::History { request_id: request_id.into() }, Some(page), None, cx)
    }

    fn settle(
        &self,
        request: TaskRequest,
        result: Option<serde_json::Value>,
        error: Option<&str>,
        cx: &mut TestAppContext,
    ) -> bool {
        cx.update_window(self.window, |_, window, cx| {
            let changed = self.view.update(cx, |view, cx| {
                view.handle_task_response(request, result, error.map(str::to_owned), window, cx)
            });
            window.render_frame(cx);
            changed
        })
        .unwrap()
    }

    fn texts(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.view.read_with(cx, |view, _| {
            let agent = view.activity.agent.as_ref().expect("the agent is open");
            agent.messages.iter().map(|message| message.text.to_string()).collect()
        })
    }
}

#[gpui_kit::test]
fn an_agent_opens_its_transcript_and_reads_back_to_the_start(cx: &mut TestAppContext) {
    let mut open = Opened::new(cx);
    let (first, before) = open.history_request();
    assert_eq!(before, None);
    assert!(!open.answer("someone-else", 4, &["wrong"], cx), "a late page belongs to another request");
    assert!(open.answer(&first, 2, &["two", "three"], cx));
    cx.update_window(open.window, |_, window, cx| {
        assert_eq!(window.find("agent-message-3").label(), Some("three"));
        window.click("agent-earlier", cx);
    })
    .unwrap();
    let (earlier, before) = open.history_request();
    assert_eq!(before, Some(2));
    assert!(open.answer(&earlier, 0, &["find the bug", "one"], cx));
    assert_eq!(open.texts(cx), ["find the bug", "one", "two", "three"]);
    cx.update_window(open.window, |_, window, _| {
        assert!(window.try_find("agent-earlier").is_none(), "nothing comes before the prompt");
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_open_agent_keeps_up_and_never_joins_messages_across_a_gap(cx: &mut TestAppContext) {
    let mut open = Opened::new(cx);
    let (first, _) = open.history_request();
    // It moves on twice while the first page loads: one more read covers both.
    open.view.update(cx, |view, cx| {
        publish_agent(view, SubagentRunState::Running, 2, cx);
        publish_agent(view, SubagentRunState::Running, 3, cx);
        publish_agent(view, SubagentRunState::Running, 3, cx);
    });
    assert!(open.requests.try_recv().is_err());
    assert!(open.answer(&first, 0, &["prompt", "one"], cx));
    let (second, _) = open.history_request();
    assert!(open.requests.try_recv().is_err());
    assert!(open.answer(&second, 1, &["one, finished", "two"], cx));
    assert_eq!(open.texts(cx), ["prompt", "one, finished", "two"]);

    open.view
        .update(cx, |view, cx| publish_agent(view, SubagentRunState::Completed, 4, cx));
    let (third, _) = open.history_request();
    assert!(open.answer(&third, 9, &["nine"], cx));
    assert_eq!(open.texts(cx), ["nine"], "messages 3 to 8 are missing, so the old ones go");
}

#[gpui_kit::test]
fn a_message_stays_in_the_box_until_it_is_delivered(cx: &mut TestAppContext) {
    let mut open = Opened::new(cx);
    let (first, _) = open.history_request();
    assert!(open.answer(&first, 0, &["prompt"], cx));
    let request = || message_request("look in src");
    let input = open
        .view
        .read_with(cx, |view, _| view.activity.agent.as_ref().unwrap().input.clone());
    let type_and_send = |cx: &mut TestAppContext, text: Option<&str>| {
        cx.update_window(open.window, |_, window, cx| {
            if let Some(text) = text {
                input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
            }
            window.render_frame(cx);
            window.click("agent-send", cx);
            window.render_frame(cx);
            assert_eq!(window.find("agent-send").disabled(), Some(true), "one message at a time");
        })
        .unwrap();
    };
    type_and_send(cx, Some("  look in src  "));
    let BackendCommand::Request { method, params } = open.requests.try_recv().unwrap() else {
        panic!("expected a message");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::SUBAGENT_MESSAGE);
    assert_eq!(params, json!({ "sessionId": "session", "agentId": "agent-1", "message": "look in src" }));

    assert!(open.settle(request(), None, Some("the agent is closed"), cx));
    cx.update_window(open.window, |_, window, cx| {
        assert!(window.find("agent-send-error").visible());
        assert_eq!(input.read(cx).value().trim(), "look in src");
    })
    .unwrap();

    type_and_send(cx, None);
    let _sent = open.requests.try_recv().unwrap();
    assert!(open.settle(request(), Some(json!({})), None, cx));
    cx.update(|cx| assert_eq!(input.read(cx).value(), ""));
    let (_, before) = open.history_request();
    assert_eq!(before, None, "the reply is read next");
}

#[gpui_kit::test]
fn a_closed_agent_takes_no_messages_and_back_returns_to_the_list(cx: &mut TestAppContext) {
    let open = Opened::new(cx);
    cx.update_window(open.window, |_, window, cx| {
        assert!(window.find("agent-message").visible());
        assert!(window.find("agent-stop").visible());
        open.view
            .update(cx, |view, cx| publish_agent(view, SubagentRunState::Closed, 2, cx));
        window.render_frame(cx);
        assert!(window.try_find("agent-message").is_none());
        assert!(window.try_find("agent-stop").is_none());
        window.click("agent-back", cx);
        window.render_frame(cx);
        assert!(window.find("activity-task-service-agent-1").visible());
        assert!(open.view.read(cx).side_pane_shows(&SidePaneTab::Activity));
    })
    .unwrap();
}

#[gpui_kit::test]
fn leaving_the_session_closes_its_agent(cx: &mut TestAppContext) {
    let mut open = Opened::new(cx);
    let (first, _) = open.history_request();
    open.view.update(cx, |view, _| view.reset_session_state());
    assert!(!open.answer(&first, 0, &["prompt"], cx));
    open.view.update(cx, |view, _| assert!(view.activity.agent.is_none()));
}

#[gpui_kit::test]
fn a_tool_row_links_only_to_agents_its_result_names(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1280., 900.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            publish_agent(view, SubagentRunState::Running, 1, cx);
            for (id, agents) in [
                ("named", vec!["agent-1".into(), "agent-gone".into()]),
                ("unnamed", Vec::new()),
            ] {
                let mut row = TranscriptItem::new(id.into(), "tool".into(), "Find the bug".into(), "completed".into());
                row.output = Some("started".into());
                row.subagent_ids = agents;
                view.transcript.push(row);
                let _index = view.transcript.reveal_tool_item(id);
            }
        });
        view.update(cx, |view, cx| {
            let count = |view: &DesktopView, id: &str, cx: &mut gpui_kit::Context<DesktopView>| {
                let index = view.transcript.position_by_id(id).unwrap();
                view.agent_links(view.transcript.get(index).unwrap(), cx).len()
            };
            assert_eq!(count(view, "named", cx), 1, "an agent that is gone would lead nowhere");
            assert_eq!(count(view, "unnamed", cx), 0, "a matching title is not an identity");
        });
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_tool_result_hands_its_agents_to_the_row_of_its_call(cx: &mut TestAppContext) {
    use vtcode_exec_events::{
        ItemCompletedEvent, ThreadEvent, ThreadItem, ThreadItemDetails, ToolCallStatus, ToolOutputItem,
        VersionedThreadEvent,
    };
    let (_, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.selected_session_id = Some("session".into());
        let mut row = TranscriptItem::new("call".into(), "tool".into(), "Agent".into(), "in progress".into());
        row.command = Some("spawn".into());
        view.transcript.push(row);
        let item = ThreadItem {
            id: "call:output".into(),
            context: None,
            details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
                subagent_ids: vec!["agent-1".into()],
                call_id: "call".into(),
                tool_call_id: None,
                spool_path: None,
                output: "started".into(),
                is_delta: None,
                exit_code: None,
                status: ToolCallStatus::Completed,
                app_previews: Vec::new(),
            })),
        };
        view.handle_thread_event(vtcode_desktop_protocol::ThreadEventNotification {
            session_id: "session".into(),
            turn_id: None,
            event: VersionedThreadEvent::new(ThreadEvent::ItemCompleted(ItemCompletedEvent { item })),
        });
        let index = view.transcript.position_by_id("call").unwrap();
        assert_eq!(view.transcript.get(index).unwrap().subagent_ids, ["agent-1"]);
    });
}

#[gpui_kit::test]
fn a_refusal_is_reported_after_the_agent_was_closed_and_never_settles_another_message(cx: &mut TestAppContext) {
    let open = Opened::new(cx);
    let send = |text: &'static str, cx: &mut TestAppContext| {
        cx.update_window(open.window, |_, window, cx| {
            open.view.update(cx, |view, cx| {
                let input = view.activity.agent.as_ref().unwrap().input.clone();
                input.update(cx, |input, cx| input.set_value(text, window, cx));
                view.send_agent_message(cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
    };
    send("first", cx);
    cx.update_window(open.window, |_, window, cx| {
        window.click("agent-back", cx);
        open.view.update(cx, |view, cx| {
            view.open_pane_target(PaneTarget::Subagent { id: "agent-1".into() }, window, cx);
        });
    })
    .unwrap();
    send("second", cx);
    assert!(!open.settle(message_request("first"), Some(json!({})), None, cx));
    assert!(open.settle(message_request("first"), None, Some("the agent is busy"), cx));
    open.view.read_with(cx, |view, cx| {
        let agent = view.activity.agent.as_ref().unwrap();
        assert_eq!(agent.sending.as_deref(), Some("second"));
        assert_eq!(agent.input.read(cx).value(), "second");
    });
    cx.update_window(open.window, |_, window, cx| {
        window.click("agent-back", cx);
        window.render_frame(cx);
        assert!(window.find("activity-notice").label().unwrap().contains("the agent is busy"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn escape_leaves_the_agent_and_nothing_else(cx: &mut TestAppContext) {
    let open = Opened::new(cx);
    cx.update_window(open.window, |_, window, cx| {
        open.view.update(cx, |view, cx| view.focus_side_pane_content(window, cx));
        assert!(open.view.read(cx).side_pane_contains_focus(window, cx));
        let left = open.view.update(cx, |view, cx| view.side_pane_go_back(window, cx));
        assert!(left, "the key must not reach the conversation");
        window.render_frame(cx);
        assert!(open.view.read(cx).activity.agent.is_none());
        assert!(window.find("activity-task-service-agent-1").visible());
    })
    .unwrap();
}

/// The shared Markdown cache holds fewer sources than a page has messages.
#[gpui_kit::test]
fn a_long_transcript_is_parsed_when_it_arrives_and_not_when_it_is_drawn(cx: &mut TestAppContext) {
    let mut open = Opened::new(cx);
    let (first, _) = open.history_request();
    let cached = crate::desktop::markdown::prepared_markdown_cache_len();
    let texts: Vec<String> = (0..30).map(|index| format!("**Report** {index}")).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    assert!(open.answer(&first, 0, &texts, cx));
    cx.update_window(open.window, |_, window, _| {
        assert_eq!(window.find("agent-message-29").label(), Some("Report 29"));
    })
    .unwrap();
    assert_eq!(crate::desktop::markdown::prepared_markdown_cache_len(), cached);
}
