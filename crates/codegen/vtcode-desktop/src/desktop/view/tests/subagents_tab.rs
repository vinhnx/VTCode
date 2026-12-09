use super::super::InspectorTab;
use super::super::subagents::{UtilitiesTab, VIEWER_FOLLOW_INTERVAL};
use super::*;
use vtcode_desktop_protocol as protocol;

fn summary(
    id: &str,
    label: &str,
    state: protocol::SubagentRunState,
    session: Option<&str>,
) -> protocol::SubagentSummary {
    protocol::SubagentSummary {
        id: id.into(),
        session_id: session.map(str::to_owned),
        display_label: label.into(),
        agent_name: "worker".into(),
        color: Some("cyan".into()),
        kind: protocol::SubagentKind::Delegated,
        state,
        exit_code: None,
        summary: Some(format!("{label} summary")),
        preview: "line one\n\nline two\nline three\nline four".into(),
        updated_at_ms: 1,
    }
}

fn subagents_event(session: &str, entries: Vec<protocol::SubagentSummary>) -> BackendEvent {
    BackendEvent::Subagents(protocol::SubagentsChanged {
        session_id: session.into(),
        entries,
        truncated: false,
    })
}

/// Report the `Server` child (`child-a`) and show its tab, as its transcript
/// link does. A new live child already loads its transcript, so this sends
/// exactly one history request.
fn show_server(
    view: &mut DesktopView,
    commands: tokio::sync::mpsc::Sender<BackendCommand>,
    cx: &mut gpui_kit::Context<DesktopView>,
) {
    view.backend = Some(BackendHandle { commands });
    view.selected_session_id = Some("parent".into());
    view.handle_backend_event(
        subagents_event(
            "parent",
            vec![summary(
                "a",
                "Server",
                protocol::SubagentRunState::Running,
                Some("child-a"),
            )],
        ),
        cx,
    );
    view.show_subagent("a".into(), cx);
}

fn history_message(role: &str, text: &str, hidden: bool) -> serde_json::Value {
    json!({"role": role, "text": text, "hidden": hidden})
}

#[gpui_kit::test]
fn subagents_tab_mirrors_the_cli_list_for_the_selected_session_only(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("parent".into());
            view.handle_backend_event(
                subagents_event("other", vec![summary("x", "Foreign", protocol::SubagentRunState::Running, None)]),
                cx,
            );
            assert!(view.inspector.subagents.entries().is_empty(), "other sessions never leak in");
            view.handle_backend_event(
                subagents_event(
                    "parent",
                    vec![
                        summary("a", "Server", protocol::SubagentRunState::Running, Some("child-a")),
                        summary("b", "Build", protocol::SubagentRunState::Failed, None),
                    ],
                ),
                cx,
            );
            view.reveal_inspector_tab(InspectorTab::Utilities, cx);
        });
        window.render_frame(cx);
        window.click("utilities-tab-subagents", cx);
        window.render_frame(cx);
        assert_eq!(window.find("utilities-tab-subagents").label(), Some("Subagents (1)"), "counts live work");
        assert_eq!(window.find("subagent-tab-0").label(), Some("Server: Running"), "tabs name state in text");
        assert_eq!(window.find("subagent-tab-1").label(), Some("Build: Failed"));
        assert!(window.find("subagent-tab-label-0").visible(), "a live agent's tab label shimmers");
        assert!(!window.try_find("subagent-tab-label-1").is_some_and(|el| el.visible()), "a settled one does not");
        assert_eq!(window.find("subagent-panel").label(), Some("Server"), "the live child is selected first");
        assert!(window.find("subagent-viewer").visible(), "a child with a transcript shows it inline");
        window.click("subagent-tab-1", cx);
        window.render_frame(cx);
        assert_eq!(window.find("subagent-panel").label(), Some("Build"));
        assert!(window.find("subagent-no-transcript").visible(), "no transcript, no broken affordance");
        view.update(cx, |view, _| assert_eq!(view.inspector.subagents.viewer_child(), None));
        window.click("utilities-tab-overview", cx);
        window.render_frame(cx);
        assert!(!window.try_find("subagents-list").is_some_and(|el| el.visible()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_selected_tab_pages_read_only_history_and_drops_it_off_the_tab(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| show_server(view, commands, cx));
    let BackendCommand::Request { method, params } = requests.try_recv().expect("newest page request") else {
        panic!("expected a backend request");
    };
    assert_eq!(method, protocol::method::SUBAGENT_HISTORY);
    let params: protocol::SubagentHistoryParams = serde_json::from_value(params).unwrap();
    assert_eq!((params.session_id.as_str(), params.child_session_id.as_str()), ("parent", "child-a"));
    assert_eq!(params.before_index, None);

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let page = |request_id: &str| {
                json!({
                    "sessionId": "child-a", "requestId": request_id, "startIndex": 4, "hasEarlier": true,
                    "messages": [
                        history_message("user", "Implement spool paging", false),
                        history_message("assistant", " ", false),
                        history_message("tool", "Read Cargo.toml", false),
                        history_message("system", "internal", false),
                        history_message("assistant", "hidden context", true),
                        history_message("user", "Do not start cargo builds yet.", false),
                        history_message("assistant", "Understood.", false),
                    ],
                })
            };
            view.handle_backend_event(
                BackendEvent::Response {
                    method: protocol::method::SUBAGENT_HISTORY.into(),
                    result: Some(page("stale")),
                    error: None,
                },
                cx,
            );
            assert_eq!(view.inspector.subagents.viewer_messages(), Some(Vec::new()), "stale pages are dropped");
            view.handle_backend_event(
                BackendEvent::Response {
                    method: protocol::method::SUBAGENT_HISTORY.into(),
                    result: Some(page(&params.request_id)),
                    error: None,
                },
                cx,
            );
            assert_eq!(
                view.inspector.subagents.viewer_messages().unwrap(),
                [
                    ("user".to_string(), "Implement spool paging".to_string()),
                    ("tool".to_string(), "Read Cargo.toml".to_string()),
                    ("user".to_string(), "Do not start cargo builds yet.".to_string()),
                    ("assistant".to_string(), "Understood.".to_string()),
                ],
                "parent messages show as user turns, tool calls as headlines; hidden, empty and system rows stay out"
            );
        });
        window.render_frame(cx);
        assert!(window.find("subagent-viewer-readonly").visible());
        assert!(window.find("subagent-message-1").visible());
        assert_eq!(window.find("subagent-message-1").label(), Some("Read Cargo.toml"), "tool call row");
        window.click("subagent-viewer-earlier", cx);
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = requests.try_recv().expect("earlier page request") else {
        panic!("expected a backend request");
    };
    let earlier: protocol::SubagentHistoryParams = serde_json::from_value(params).unwrap();
    assert_eq!(earlier.before_index, Some(4));

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: protocol::method::SUBAGENT_HISTORY.into(),
                    result: None,
                    error: Some("session is not a subagent of the selected session".into()),
                },
                cx,
            );
        });
        window.render_frame(cx);
        assert!(window.find("subagent-viewer-error").visible(), "failures are explicit");
        window.click("utilities-tab-overview", cx);
        window.render_frame(cx);
        assert!(!window.try_find("subagent-viewer").is_some_and(|el| el.visible()));
        view.update(cx, |view, _| {
            assert!(view.inspector.subagents.viewer.is_none(), "nothing follows a child nobody is looking at");
        });
        window.click("utilities-tab-subagents", cx);
    })
    .unwrap();
    let reopened = next_history_request(&mut requests).expect("returning to the tab reloads it");
    assert_eq!((reopened.child_session_id.as_str(), reopened.before_index), ("child-a", None));
}

#[gpui_kit::test]
fn earlier_pages_request_only_what_fits_and_ignore_stale_replies(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    let mut next_request = || {
        let Ok(BackendCommand::Request { params, .. }) = requests.try_recv() else {
            panic!("expected a backend request");
        };
        serde_json::from_value::<protocol::SubagentHistoryParams>(params).unwrap()
    };
    let page = |request_id: &str, start_index: usize, count: usize| {
        let messages = (0..count)
            .map(|i| history_message("assistant", &format!("row {}", start_index + i), false))
            .collect::<Vec<_>>();
        json!({
            "sessionId": "child-a", "requestId": request_id, "startIndex": start_index,
            "hasEarlier": start_index > 0, "messages": messages,
        })
    };
    let respond = |view: &mut DesktopView, result: serde_json::Value, cx: &mut gpui::Context<DesktopView>| {
        view.handle_backend_event(
            BackendEvent::Response {
                method: protocol::method::SUBAGENT_HISTORY.into(),
                result: Some(result),
                error: None,
            },
            cx,
        );
    };

    view.update(cx, |view, cx| show_server(view, commands, cx));
    let newest = next_request();
    view.update(cx, |view, cx| respond(view, page(&newest.request_id, 1000, 150), cx));

    // Two full earlier pages: 150 + 160 + 160 = 470 rows of a 480 cap.
    for start in [840, 680] {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("subagent-viewer-earlier", cx);
        })
        .unwrap();
        let earlier = next_request();
        assert_eq!(earlier.limit, protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES);
        view.update(cx, |view, cx| respond(view, page(&earlier.request_id, start, 160), cx));
    }

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("subagent-viewer-earlier", cx);
    })
    .unwrap();
    let last = next_request();
    assert_eq!(last.before_index, Some(680), "the cursor still names the oldest kept row");
    assert_eq!(last.limit, 10, "only the rows that fit under the cap are requested");

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            respond(view, json!({"requestId": "stale", "garbage": true}), cx);
            let messages = view.inspector.subagents.viewer_messages().unwrap();
            assert_eq!(messages.len(), 470, "no rows were trimmed while paging");
            assert_eq!(messages[0].1, "row 680");
        });
        window.render_frame(cx);
        assert!(
            !window.try_find("subagent-viewer-error").is_some_and(|el| el.visible()),
            "a malformed stale reply cannot fail the pending request"
        );
    })
    .unwrap();
}

fn history_page(request_id: &str, texts: &[&str]) -> serde_json::Value {
    let messages = texts
        .iter()
        .map(|text| history_message("assistant", text, false))
        .collect::<Vec<_>>();
    json!({"sessionId": "child-a", "requestId": request_id, "startIndex": 0, "hasEarlier": false, "messages": messages})
}

fn respond_history(view: &mut DesktopView, result: serde_json::Value, cx: &mut gpui_kit::Context<DesktopView>) {
    view.handle_backend_event(
        BackendEvent::Response {
            method: protocol::method::SUBAGENT_HISTORY.into(),
            result: Some(result),
            error: None,
        },
        cx,
    );
}

fn next_history_request(
    requests: &mut tokio::sync::mpsc::Receiver<BackendCommand>,
) -> Option<protocol::SubagentHistoryParams> {
    match requests.try_recv() {
        Ok(BackendCommand::Request { params, .. }) => serde_json::from_value(params).ok(),
        _ => None,
    }
}

fn follow_tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(VIEWER_FOLLOW_INTERVAL);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn viewer_follows_row_progress_and_skips_unchanged_rows(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    let mut row = summary("a", "Server", protocol::SubagentRunState::Running, Some("child-a"));
    row.preview = "assistant: starting".into();

    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("parent".into());
        view.handle_backend_event(subagents_event("parent", vec![row.clone()]), cx);
        view.show_subagent("a".into(), cx);
    });
    let newest = next_history_request(&mut requests).expect("newest page request");
    view.update(cx, |view, cx| respond_history(view, history_page(&newest.request_id, &["started"]), cx));

    // A live row with no new progress costs nothing: each read loads the
    // whole archive on the service.
    follow_tick(cx);
    assert!(next_history_request(&mut requests).is_none(), "an unchanged row is not re-read");

    row.preview = "tool exec_command: running\ncommand cargo build: Compiling spool".into();
    view.update(cx, |view, cx| {
        view.handle_backend_event(subagents_event("parent", vec![row.clone()]), cx);
    });
    follow_tick(cx);
    let follow = next_history_request(&mut requests).expect("progress triggers a read");
    assert_eq!(follow.before_index, None, "following reads the newest page");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!window.try_find("subagent-viewer-loading").is_some_and(|el| el.visible()));
        assert!(
            window
                .find("subagent-details-preview")
                .label()
                .is_some_and(|label| label.contains("cargo build")),
            "the in-flight tool call shows before it finishes"
        );
        view.update(cx, |view, cx| {
            respond_history(view, history_page(&follow.request_id, &["started", "first finding"]), cx);
            assert_eq!(view.inspector.subagents.viewer_messages().unwrap().len(), 2);
        });
    })
    .unwrap();

    // One trailing read covers the archive checkpoint that lags the row.
    follow_tick(cx);
    let trailing = next_history_request(&mut requests).expect("trailing read");
    view.update(cx, |view, cx| {
        respond_history(view, history_page(&trailing.request_id, &["started", "first finding", "second"]), cx);
    });
    follow_tick(cx);
    assert!(next_history_request(&mut requests).is_none(), "the trailing read is one-shot");

    // The stop changes the row, so the final archive write is read too.
    row.state = protocol::SubagentRunState::Completed;
    view.update(cx, |view, cx| view.handle_backend_event(subagents_event("parent", vec![row.clone()]), cx));
    follow_tick(cx);
    let last = next_history_request(&mut requests).expect("final read after the child stops");
    view.update(cx, |view, cx| {
        respond_history(view, history_page(&last.request_id, &["started", "first finding", "second", "done"]), cx);
        assert_eq!(view.inspector.subagents.viewer_messages().unwrap().len(), 4);
    });
    follow_tick(cx);
    let trailing = next_history_request(&mut requests).expect("trailing read after the stop");
    view.update(cx, |view, cx| respond_history(view, history_page(&trailing.request_id, &["done"]), cx));
    for _ in 0..3 {
        follow_tick(cx);
    }
    assert!(next_history_request(&mut requests).is_none(), "a stopped child is not polled again");
}

#[gpui_kit::test]
fn a_follow_read_that_cannot_be_sent_is_retried(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    // One slot: the opening read fills it until the test drains it.
    let (commands, mut requests) = tokio::sync::mpsc::channel(1);
    let mut row = summary("a", "Server", protocol::SubagentRunState::Running, Some("child-a"));
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("parent".into());
        view.handle_backend_event(subagents_event("parent", vec![row.clone()]), cx);
        view.show_subagent("a".into(), cx);
    });
    view.update(cx, |view, cx| {
        let pending = view
            .inspector
            .subagents
            .viewer
            .as_ref()
            .and_then(|viewer| viewer.pending_request_id());
        respond_history(view, history_page(&pending.expect("opening read is pending"), &["started"]), cx);
    });

    // The queue is still full, so this read is not sent and stays owed.
    row.state = protocol::SubagentRunState::Completed;
    view.update(cx, |view, cx| view.handle_backend_event(subagents_event("parent", vec![row.clone()]), cx));
    follow_tick(cx);
    assert!(next_history_request(&mut requests).is_some(), "drain the opening read");
    assert!(next_history_request(&mut requests).is_none(), "the follow read could not be queued");

    follow_tick(cx);
    assert!(next_history_request(&mut requests).is_some(), "the owed final read is retried");
}

#[gpui_kit::test]
fn loading_earlier_messages_pauses_following(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    view.update(cx, |view, cx| show_server(view, commands, cx));
    let Ok(BackendCommand::Request { params, .. }) = requests.try_recv() else {
        panic!("newest page request");
    };
    let newest: protocol::SubagentHistoryParams = serde_json::from_value(params).unwrap();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: protocol::method::SUBAGENT_HISTORY.into(),
                    result: Some(json!({
                        "sessionId": "child-a", "requestId": newest.request_id, "startIndex": 3,
                        "hasEarlier": true, "messages": [history_message("assistant", "newest", false)],
                    })),
                    error: None,
                },
                cx,
            );
        });
        window.render_frame(cx);
        window.click("subagent-viewer-earlier", cx);
    })
    .unwrap();
    let Ok(BackendCommand::Request { params, .. }) = requests.try_recv() else {
        panic!("earlier page request");
    };
    let earlier: protocol::SubagentHistoryParams = serde_json::from_value(params).unwrap();
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::Response {
                method: protocol::method::SUBAGENT_HISTORY.into(),
                result: Some(json!({
                    "sessionId": "child-a", "requestId": earlier.request_id, "startIndex": 0,
                    "hasEarlier": false, "messages": [history_message("assistant", "oldest", false)],
                })),
                error: None,
            },
            cx,
        );
    });

    // The child makes progress, which would otherwise trigger a read.
    let mut progressed = summary("a", "Server", protocol::SubagentRunState::Running, Some("child-a"));
    progressed.preview = "tool exec_command: running".into();
    view.update(cx, |view, cx| view.handle_backend_event(subagents_event("parent", vec![progressed]), cx));
    cx.executor().advance_clock(VIEWER_FOLLOW_INTERVAL * 2);
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "a newest-page read would drop the loaded earlier rows");
    view.update(cx, |view, _| {
        assert_eq!(view.inspector.subagents.viewer_messages().unwrap().len(), 2);
    });
}

#[gpui_kit::test]
fn agent_rows_link_each_addressed_child_with_a_transcript(cx: &mut TestAppContext) {
    use vtcode_exec_events::{ThreadItem, ThreadItemDetails, ToolCallStatus, ToolInvocationItem};

    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("parent".into());
            view.handle_backend_event(
                subagents_event(
                    "parent",
                    vec![
                        summary("agent-1", "Server", protocol::SubagentRunState::Running, Some("child-a")),
                        summary("agent-2", "Build", protocol::SubagentRunState::Running, None),
                    ],
                ),
                cx,
            );
            view.update_runtime_item(&ThreadItem {
                context: None,
                id: "send-1".into(),
                details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                    tool_name: "agent".into(),
                    arguments: Some(json!({
                        "action": "send_input", "id": "agent-1",
                        "ids": ["agent-1", "agent-2", "agent-gone"], "message": "hold builds",
                    })),
                    tool_call_id: None,
                    status: ToolCallStatus::Completed,
                    outcome: None,
                })),
            });
            let row = view.transcript.get(view.transcript.position_by_id("send-1").unwrap()).unwrap();
            assert_eq!(
                row.agent_targets.iter().map(|target| target.to_string()).collect::<Vec<_>>(),
                ["agent-1", "agent-2", "agent-gone"],
                "id and ids are deduplicated in order"
            );
        });
        window.render_frame(cx);
        let link = window.find("agent-transcript-send-1-0");
        assert_eq!(link.label(), Some("View Server transcript"));
        assert!(
            !window.try_find("agent-transcript-send-1-1").is_some_and(|el| el.visible()),
            "children without a transcript or no longer listed get no link"
        );
        view.update(cx, |view, cx| {
            // The reader moved elsewhere; the link must bring the tab back.
            view.set_utilities_tab(UtilitiesTab::Overview, cx);
            view.reveal_inspector_tab(InspectorTab::Files, cx);
        });
        window.render_frame(cx);
        window.click("agent-transcript-send-1-0", cx);
        window.render_frame(cx);
        view.update(cx, |view, _| {
            assert!(view.inspector.inspector_open);
            assert_eq!(view.inspector.inspector_tab, InspectorTab::Utilities, "the link opens Utilities");
            assert_eq!(view.inspector.subagents.utilities_tab, UtilitiesTab::Subagents);
            assert_eq!(view.inspector.subagents.selected_id(), Some("agent-1"), "on the linked child's tab");
        });
        assert_eq!(window.find("subagent-panel").label(), Some("Server"));
    })
    .unwrap();

    let mut children = Vec::new();
    while let Some(params) = next_history_request(&mut requests) {
        children.push(params.child_session_id);
    }
    assert_eq!(children.last().map(String::as_str), Some("child-a"), "the linked tab loads its transcript");
}

#[gpui_kit::test]
fn a_new_live_child_reveals_the_subagents_list_without_stealing_another_tab(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("parent".into());
            view.inspector.inspector_open = false;
            let running = |id: &str| summary(id, id, protocol::SubagentRunState::Running, None);

            view.handle_backend_event(subagents_event("parent", vec![running("a")]), cx);
            assert!(view.inspector.inspector_open, "a new child opens the inspector");
            assert_eq!(view.inspector.inspector_tab, InspectorTab::Utilities);
            assert_eq!(view.inspector.subagents.utilities_tab, UtilitiesTab::Subagents);

            view.inspector.inspector_open = false;
            let mut progressed = running("a");
            progressed.updated_at_ms = 2;
            view.handle_backend_event(subagents_event("parent", vec![progressed.clone()]), cx);
            assert!(!view.inspector.inspector_open, "progress of a known child never reopens a closed inspector");

            let finished = summary("b", "b", protocol::SubagentRunState::Completed, None);
            view.handle_backend_event(subagents_event("parent", vec![progressed.clone(), finished.clone()]), cx);
            assert!(!view.inspector.inspector_open, "a child seen only after it finished does not reveal");

            view.reveal_inspector_tab(InspectorTab::Files, cx);
            view.handle_backend_event(subagents_event("parent", vec![progressed, finished, running("c")]), cx);
            assert_eq!(view.inspector.inspector_tab, InspectorTab::Files, "another tab the user reads is kept");
        });
    })
    .unwrap();
}

fn spawn_call(id: &str, status: vtcode_exec_events::ToolCallStatus) -> vtcode_exec_events::ThreadItem {
    use vtcode_exec_events::{ThreadItem, ThreadItemDetails, ToolInvocationItem};
    ThreadItem {
        context: None,
        id: id.into(),
        details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
            tool_name: "agent".into(),
            arguments: Some(json!({"action": "spawn", "agent_type": "explorer", "message": "find it"})),
            tool_call_id: None,
            status,
            outcome: None,
        })),
    }
}

fn spawn_output(call_id: &str, subagent_ids: &[&str]) -> vtcode_exec_events::ThreadItem {
    use vtcode_exec_events::{ThreadItem, ThreadItemDetails, ToolCallStatus, ToolOutputItem};
    ThreadItem {
        context: None,
        id: format!("{call_id}:output"),
        details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
            call_id: call_id.into(),
            tool_call_id: None,
            spool_path: None,
            output: "Structured output:\n{\"agent_name\": \"explorer\"}".into(),
            is_delta: None,
            exit_code: None,
            status: ToolCallStatus::Completed,
            app_previews: Vec::new(),
            subagent_ids: subagent_ids.iter().map(|id| (*id).to_owned()).collect(),
        })),
    }
}

fn link_ids(row: &TranscriptItem) -> Vec<String> {
    row.agent_targets.iter().map(ToString::to_string).collect()
}

#[gpui_kit::test]
fn a_spawn_row_links_the_child_its_output_names(cx: &mut TestAppContext) {
    use vtcode_exec_events::ToolCallStatus;

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("parent".into());
            view.handle_backend_event(
                subagents_event(
                    "parent",
                    vec![summary(
                        "agent-explorer-1",
                        "explore",
                        protocol::SubagentRunState::Running,
                        Some("child-a"),
                    )],
                ),
                cx,
            );
            let row = |view: &DesktopView| {
                link_ids(view.transcript.get(view.transcript.position_by_id("spawn-1").unwrap()).unwrap())
            };
            view.update_runtime_item(&spawn_call("spawn-1", ToolCallStatus::InProgress));
            assert!(row(view).is_empty(), "a spawn's arguments name no child");
            view.update_runtime_item(&spawn_output("spawn-1", &["agent-explorer-1", " agent-explorer-1 ", ""]));
            assert_eq!(row(view), ["agent-explorer-1"], "the output names the spawned child, deduplicated");
            view.update_runtime_item(&spawn_call("spawn-1", ToolCallStatus::Completed));
            assert_eq!(row(view), ["agent-explorer-1"], "a later invocation update keeps the link");
        });
        window.render_frame(cx);
        assert_eq!(window.find("agent-transcript-spawn-1-0").label(), Some("View explore transcript"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_restored_spawn_row_links_the_child_its_output_names(cx: &mut TestAppContext) {
    use vtcode_exec_events::ToolCallStatus;

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&spawn_call("spawn-old", ToolCallStatus::Completed), true);
            view.project_runtime_item(&spawn_output("spawn-old", &["agent-explorer-9"]), true);
            view.project_runtime_item(&spawn_call("spawn-legacy", ToolCallStatus::Completed), true);
            view.project_runtime_item(&spawn_output("spawn-legacy", &[]), true);
            let restored =
                |id: &str| link_ids(view.restored_history.restored_activity.iter().find(|row| row.id == id).unwrap());
            assert_eq!(restored("spawn-old"), ["agent-explorer-9"]);
            assert!(restored("spawn-legacy").is_empty(), "archives from older producers carry no link");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_new_child_takes_the_tab_unless_the_reader_follows_a_live_one(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("parent".into());
            view.reveal_inspector_tab(InspectorTab::Utilities, cx);
            let row = |id: &str, state| summary(id, id, state, Some(&format!("child-{id}")));
            let done = row("a", protocol::SubagentRunState::Completed);
            view.handle_backend_event(subagents_event("parent", vec![done.clone()]), cx);
            assert_eq!(view.inspector.subagents.selected_id(), Some("a"));

            let b = row("b", protocol::SubagentRunState::Running);
            view.handle_backend_event(subagents_event("parent", vec![done.clone(), b.clone()]), cx);
            assert_eq!(view.inspector.subagents.selected_id(), Some("b"), "a finished tab yields to new work");
            assert_eq!(view.inspector.subagents.viewer_child(), Some("child-b"));

            let c = row("c", protocol::SubagentRunState::Running);
            view.handle_backend_event(subagents_event("parent", vec![done, b, c]), cx);
            assert_eq!(view.inspector.subagents.selected_id(), Some("b"), "a live tab being read is kept");
            assert_eq!(view.inspector.subagents.viewer_child(), Some("child-b"));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_details_header_collapses_and_stays_collapsed_across_tabs(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("parent".into());
            view.reveal_inspector_tab(InspectorTab::Utilities, cx);
            view.handle_backend_event(
                subagents_event(
                    "parent",
                    vec![
                        summary("a", "Server", protocol::SubagentRunState::Running, Some("child-a")),
                        summary("b", "Build", protocol::SubagentRunState::Running, Some("child-b")),
                    ],
                ),
                cx,
            );
        });
        window.render_frame(cx);
        assert!(window.find("subagent-details").visible());
        assert_eq!(window.find("subagent-details-toggle").label(), Some("Hide details"));
        assert!(
            window
                .find("subagent-details-preview")
                .label()
                .is_some_and(|label| label.starts_with("Live activity: ") && label.contains("line four")),
            "the preview tail is announced as live activity"
        );

        window.click("subagent-details-toggle", cx);
        window.render_frame(cx);
        assert!(!window.try_find("subagent-details").is_some_and(|el| el.visible()), "collapsed");
        assert_eq!(window.find("subagent-details-toggle").label(), Some("Show details"));
        assert!(window.find("subagent-viewer").visible(), "the transcript keeps the pane");

        window.click("subagent-tab-1", cx);
        window.render_frame(cx);
        assert_eq!(window.find("subagent-panel").label(), Some("Build"));
        assert!(!window.try_find("subagent-details").is_some_and(|el| el.visible()), "a layout choice, kept");
        view.update(cx, |view, _| assert!(view.inspector.subagents.details_collapsed()));

        window.click("subagent-details-toggle", cx);
        window.render_frame(cx);
        assert!(window.find("subagent-details").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_child_seen_while_another_tab_is_read_loads_no_transcript(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("parent".into());
            view.reveal_inspector_tab(InspectorTab::Files, cx);
            view.handle_backend_event(
                subagents_event(
                    "parent",
                    vec![summary(
                        "a",
                        "Server",
                        protocol::SubagentRunState::Running,
                        Some("child-a"),
                    )],
                ),
                cx,
            );
            assert_eq!(view.inspector.subagents.viewer_child(), None);
        });
    })
    .unwrap();
    assert!(next_history_request(&mut requests).is_none(), "the transcript loads only on the Subagents tab");
}
