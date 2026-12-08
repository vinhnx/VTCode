use super::super::InspectorTab;
use super::super::subagents::VIEWER_FOLLOW_INTERVAL;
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
        assert_eq!(window.find("subagent-row-0").label(), Some("Server: Running"));
        assert_eq!(window.find("subagent-row-1").label(), Some("Build: Failed"));
        assert!(window.find("subagent-view-0").visible(), "a child with a transcript offers the viewer");
        assert!(
            !window.try_find("subagent-view-1").is_some_and(|el| el.visible()),
            "no transcript, no broken affordance"
        );
        window.click("utilities-tab-overview", cx);
        window.render_frame(cx);
        assert!(!window.try_find("subagents-list").is_some_and(|el| el.visible()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn transcript_viewer_pages_read_only_history_and_closes_on_escape(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("parent".into());
            view.open_subagent_viewer("child-a".into(), "Server".into(), window, cx);
        });
    })
    .unwrap();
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
                    ("user".to_string(), "Do not start cargo builds yet.".to_string()),
                    ("assistant".to_string(), "Understood.".to_string()),
                ],
                "parent messages show as user turns; hidden and system rows stay out"
            );
        });
        window.render_frame(cx);
        assert!(window.find("subagent-viewer-readonly").visible());
        assert!(window.find("subagent-message-1").visible());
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
        view.update(cx, |view, cx| view.dismiss_overlay(window, cx));
        window.render_frame(cx);
        assert!(!window.try_find("subagent-viewer").is_some_and(|el| el.visible()), "Escape closes the viewer");
        view.update(cx, |view, _| assert!(view.inspector.subagents.viewer.is_none()));
    })
    .unwrap();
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

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("parent".into());
            view.open_subagent_viewer("child-a".into(), "Server".into(), window, cx);
        });
    })
    .unwrap();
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

#[gpui_kit::test]
fn viewer_follows_a_live_child_then_reads_once_more_after_it_stops(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    let page = |request_id: &str, texts: &[&str]| {
        let messages = texts
            .iter()
            .map(|text| history_message("assistant", text, false))
            .collect::<Vec<_>>();
        json!({"sessionId": "child-a", "requestId": request_id, "startIndex": 0, "hasEarlier": false, "messages": messages})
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
    let mut running = summary("a", "Server", protocol::SubagentRunState::Running, Some("child-a"));
    running.preview = "tool exec_command: running\ncommand cargo build: Compiling spool".into();

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("parent".into());
            view.handle_backend_event(subagents_event("parent", vec![running.clone()]), cx);
            view.open_subagent_viewer("child-a".into(), "Server".into(), window, cx);
        });
    })
    .unwrap();
    let Ok(BackendCommand::Request { params, .. }) = requests.try_recv() else {
        panic!("newest page request");
    };
    let newest: protocol::SubagentHistoryParams = serde_json::from_value(params).unwrap();
    view.update(cx, |view, cx| respond(view, page(&newest.request_id, &["started"]), cx));

    // A live child is re-read on the follow interval without a loading flash.
    cx.executor().advance_clock(VIEWER_FOLLOW_INTERVAL);
    cx.run_until_parked();
    let Ok(BackendCommand::Request { params, .. }) = requests.try_recv() else {
        panic!("follow request while live");
    };
    let follow: protocol::SubagentHistoryParams = serde_json::from_value(params).unwrap();
    assert_eq!(follow.before_index, None, "following reads the newest page");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!window.try_find("subagent-viewer-loading").is_some_and(|el| el.visible()));
        assert!(
            window
                .find("subagent-viewer-activity")
                .label()
                .is_some_and(|label| label.contains("cargo build")),
            "the in-flight tool call shows before it finishes"
        );
        view.update(cx, |view, cx| {
            respond(view, page(&follow.request_id, &["started", "first finding"]), cx);
            assert_eq!(view.inspector.subagents.viewer_messages().unwrap().len(), 2);
            // The child stops; its final archive write is owed one more read.
            let mut done = running.clone();
            done.state = protocol::SubagentRunState::Completed;
            view.handle_backend_event(subagents_event("parent", vec![done]), cx);
        });
        window.render_frame(cx);
        assert!(!window.try_find("subagent-viewer-activity").is_some_and(|el| el.visible()));
    })
    .unwrap();

    cx.executor().advance_clock(VIEWER_FOLLOW_INTERVAL);
    cx.run_until_parked();
    let Ok(BackendCommand::Request { params, .. }) = requests.try_recv() else {
        panic!("final read after the child stops");
    };
    let last: protocol::SubagentHistoryParams = serde_json::from_value(params).unwrap();
    view.update(cx, |view, cx| {
        respond(view, page(&last.request_id, &["started", "first finding", "done"]), cx);
        assert_eq!(view.inspector.subagents.viewer_messages().unwrap().len(), 3);
    });

    cx.executor().advance_clock(VIEWER_FOLLOW_INTERVAL * 3);
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "a stopped child is not polled again");
}

#[gpui_kit::test]
fn loading_earlier_messages_pauses_following(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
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
            view.open_subagent_viewer("child-a".into(), "Server".into(), window, cx);
        });
    })
    .unwrap();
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

    cx.executor().advance_clock(VIEWER_FOLLOW_INTERVAL * 2);
    cx.run_until_parked();
    assert!(requests.try_recv().is_err(), "a newest-page read would drop the loaded earlier rows");
    view.update(cx, |view, _| {
        assert_eq!(view.inspector.subagents.viewer_messages().unwrap().len(), 2);
    });
}
