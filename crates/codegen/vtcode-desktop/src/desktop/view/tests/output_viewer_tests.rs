use super::*;
use vtcode_desktop_protocol::{self as protocol, SessionOutputCursor, SessionOutputPage};

#[gpui_kit::test]
fn completed_spool_keeps_canonical_capture_identity_even_when_output_is_empty(cx: &mut TestAppContext) {
    use vtcode_exec_events::{
        ItemCompletedEvent, ThreadEvent, ThreadItem, ThreadItemDetails, ToolCallStatus, ToolOutputItem,
        VersionedThreadEvent,
    };
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.selected_session_id = Some("session".into());
        let mut row = TranscriptItem::new("call".into(), "tool".into(), "Command".into(), "running".into());
        row.command = Some("echo".into());
        view.transcript.push(row);
        let item = ThreadItem {
            id: "capture".into(),
            context: None,
            details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
                subagent_ids: Vec::new(),
                call_id: "call".into(),
                tool_call_id: None,
                spool_path: Some("private-path".into()),
                output: String::new(),
                is_delta: None,
                exit_code: Some(0),
                status: ToolCallStatus::Completed,
                app_previews: Vec::new(),
            })),
        };
        view.handle_thread_event(protocol::ThreadEventNotification {
            session_id: "session".into(),
            turn_id: None,
            event: VersionedThreadEvent::new(ThreadEvent::ItemCompleted(ItemCompletedEvent { item })),
        });
        assert_eq!(view.session_load.live_output_spools.get("call").map(String::as_str), Some("capture"));
    });
}

#[gpui_kit::test]
fn restored_viewer_loads_and_displays_each_page(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            let mut item = TranscriptItem::new("capture".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some(format!("before\u{1b}[3{}", protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX).into());
            view.restored_history.restored_activity.push(item);
            let _previous = view.session_load.restored_output_cursors.insert(
                "capture".into(),
                SessionOutputCursor {
                    item_id: "capture".into(),
                    next_offset: 9,
                    total_bytes: 16,
                },
            );
            view.open_output_viewer_for("capture".into(), window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("before"));
        window.click("output-viewer-next", cx);
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("output request")
    };
    assert_eq!(method, protocol::method::SESSION_OUTPUT_READ);
    assert_eq!(params["offset"], 9);
    let request_id = params["requestId"].as_str().unwrap().to_string();
    let page = SessionOutputPage {
        session_id: "session".into(),
        request_id: request_id.clone(),
        item_id: "capture".into(),
        offset: 9,
        next_offset: 16,
        total_bytes: 16,
        text: "1m tail".into(),
        has_more: false,
    };
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse { request_id, result: Some(json!(page)), error: None },
            cx,
        );
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some(" tail"));
        window.click("output-viewer-previous", cx);
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("before"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn restored_viewer_projects_metadata_split_across_loaded_pages(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    let prefix = "start\nStruct";
    let suffix = "ured output:\n{\"pid\":17,\"spool_note\":\"note\",\"preview\":\"hidden\"}\ntail";
    let offset = prefix.len() as u64;
    let total = offset + suffix.len() as u64;
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            let mut item = TranscriptItem::new("capture".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some(format!("{prefix}{}", protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX).into());
            view.restored_history.restored_activity.push(item);
            let _previous = view.session_load.restored_output_cursors.insert(
                "capture".into(),
                SessionOutputCursor {
                    item_id: "capture".into(),
                    next_offset: offset,
                    total_bytes: total,
                },
            );
            view.open_output_viewer_for("capture".into(), window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("output-viewer-next", cx);
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = requests.try_recv().unwrap() else {
        panic!("output request")
    };
    assert_eq!(params["offset"], offset);
    let request_id = params["requestId"].as_str().unwrap().to_string();
    let page = SessionOutputPage {
        session_id: "session".into(),
        request_id: request_id.clone(),
        item_id: "capture".into(),
        offset,
        next_offset: total,
        total_bytes: total,
        text: suffix.into(),
        has_more: false,
    };
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse { request_id, result: Some(json!(page)), error: None },
            cx,
        );
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("start\nnote\ntail"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn unavailable_live_spool_keeps_snapshot_and_reports_error(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            let mut item = TranscriptItem::new("row".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some("retained".into());
            item.output_truncated = true;
            view.transcript.push(item);
            view.open_output_viewer_for("row".into(), window, cx);
        });
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = requests.try_recv().unwrap() else {
        panic!("output request")
    };
    let request_id = params["requestId"].as_str().unwrap().to_string();
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse {
                request_id,
                result: None,
                error: Some("not found".into()),
            },
            cx,
        );
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("retained"));
        assert!(window.find("output-viewer-error").visible());
        assert!(window.find("output-viewer-next").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn unrelated_output_request_does_not_block_loaded_viewer_pages(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let mut item = TranscriptItem::new("capture".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some("first".into());
            view.transcript.push(item);
            let _old = view
                .session_load
                .restored_output_pages
                .insert("capture".into(), vec!["first".into(), "second".into()]);
            view.open_output_viewer_for("capture".into(), window, cx);
            view.session_load.output_page_pending = Some(super::super::PendingOutputPage {
                request_id: "other-request".into(),
                session_id: "session".into(),
                item_id: "other".into(),
                offset: 10,
            });
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("first"));
        window.click("output-viewer-next", cx);
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("second"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn service_exit_interrupts_live_viewer_request_and_ignores_late_response(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            let mut item = TranscriptItem::new("row".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some("retained".into());
            item.output_truncated = true;
            view.transcript.push(item);
            view.open_output_viewer_for("row".into(), window, cx);
        });
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = requests.try_recv().unwrap() else {
        panic!("output request")
    };
    let interrupted_request_id = params["requestId"].as_str().unwrap().to_string();
    view.update(cx, |view, cx| {
        view.handle_backend_event(BackendEvent::Exited { status: Some(1), authentication_required: false }, cx);
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("retained"));
        assert!(window.find("output-viewer-error").visible());
    })
    .unwrap();
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse {
                request_id: interrupted_request_id.clone(),
                result: Some(json!({
                    "sessionId": "session", "requestId": interrupted_request_id, "itemId": "row",
                    "offset": 0, "nextOffset": 4, "totalBytes": 4, "text": "lost", "hasMore": false
                })),
                error: None,
            },
            cx,
        );
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("retained"));
        assert!(window.find("output-viewer-error").visible());
        window.click("output-viewer-next", cx);
        window.render_frame(cx);
        assert!(window.find("output-viewer-error").visible());
    })
    .unwrap();
    let (commands, mut retried) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| view.backend = Some(BackendHandle { commands }));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("output-viewer-next", cx);
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = retried.try_recv().unwrap() else {
        panic!("retry output request")
    };
    assert_eq!(params["offset"], 0);
    let request_id = params["requestId"].as_str().unwrap().to_string();
    assert_ne!(request_id, interrupted_request_id);
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse {
                request_id: request_id.clone(),
                result: Some(json!({
                    "sessionId": "session", "requestId": request_id, "itemId": "row",
                    "offset": 0, "nextOffset": 8, "totalBytes": 8, "text": "reloaded", "hasMore": false
                })),
                error: None,
            },
            cx,
        );
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("reloaded"));
        assert!(window.try_find("output-viewer-error").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn service_exit_interrupts_restored_output_request(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            let mut item = TranscriptItem::new("capture".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some(format!("before{}", protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX).into());
            view.restored_history.restored_activity.push(item);
            let _old = view.session_load.restored_output_cursors.insert(
                "capture".into(),
                SessionOutputCursor {
                    item_id: "capture".into(),
                    next_offset: 6,
                    total_bytes: 10,
                },
            );
            view.open_output_viewer_for("capture".into(), window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("output-viewer-next", cx);
    })
    .unwrap();
    assert!(requests.try_recv().is_ok());
    view.update(cx, |view, cx| {
        view.handle_backend_event(BackendEvent::Exited { status: Some(1), authentication_required: false }, cx);
        assert!(view.session_load.output_page_pending.is_none());
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("before"));
        assert!(window.find("output-viewer-error").visible());
    })
    .unwrap();
    let (commands, mut retried) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| view.backend = Some(BackendHandle { commands }));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("output-viewer-next", cx);
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = retried.try_recv().unwrap() else {
        panic!("retry restored output request")
    };
    assert_eq!(params["offset"], 6);
    let request_id = params["requestId"].as_str().unwrap().to_string();
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse {
                request_id: request_id.clone(),
                result: Some(json!({
                    "sessionId": "session", "requestId": request_id, "itemId": "capture",
                    "offset": 6, "nextOffset": 10, "totalBytes": 10, "text": "next", "hasMore": false
                })),
                error: None,
            },
            cx,
        );
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("next"));
        assert!(window.try_find("output-viewer-error").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn event_channel_disconnect_interrupts_live_output_request(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            let mut item = TranscriptItem::new("row".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some("retained".into());
            item.output_truncated = true;
            view.transcript.push(item);
            view.open_output_viewer_for("row".into(), window, cx);
        });
        assert!(requests.try_recv().is_ok());
        let (sender, receiver) = crate::desktop::transport::BackendEventSender::channel(1);
        view.update(cx, |view, _| view.event_rx = receiver);
        drop(sender);
        view.update(cx, |view, cx| {
            let _batch_full = view.drain_events(window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("retained"));
        assert!(window.find("output-viewer-error").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_open_viewer_follows_a_running_command_and_offers_the_rest_at_its_end(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let body = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("output-viewer-body").label().unwrap().to_string()
        })
        .unwrap()
    };
    let publish = |status: &str, output: &str, cx: &mut TestAppContext| {
        view.update(cx, |view, cx| {
            let mut row = TranscriptItem::new("run".into(), "tool".into(), "Command".into(), status.to_owned());
            row.command = Some("make".into());
            row.output = Some(output.to_owned().into());
            view.transcript.upsert(row);
            view.follow_live_output(cx);
        });
    };
    view.update(cx, |view, _| view.selected_session_id = Some("session".into()));
    publish("in progress", "one\n", cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_output_viewer_for("run".into(), window, cx));
    })
    .unwrap();
    let _ = body(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-title").label(), Some("$ make"));
    })
    .unwrap();
    // This one lands while the first page is still being built.
    publish("in progress", "one\ntwo\n", cx);
    assert_eq!(body(cx).trim(), "one\ntwo");
    publish("in progress", "one\ntwo\nthree\n", cx);
    assert_eq!(body(cx).trim(), "one\ntwo\nthree");
    publish("in progress", "three\nfour\n", cx);
    assert_eq!(body(cx).trim(), "three\nfour", "the start was dropped to stay in bounds");

    // Past one page: a reader at the end moves on with it, one who went back stays.
    let long = "x".repeat(16 * 1024);
    publish("in progress", &long, cx);
    let _first = body(cx);
    publish("in progress", &format!("{long}next"), cx);
    assert_eq!(body(cx), "next");
    cx.update_window(window, |_, window, cx| window.click("output-viewer-previous", cx))
        .unwrap();
    publish("in progress", &format!("{long}next one"), cx);
    assert_eq!(body(cx).len(), long.len());
    publish("in progress", "three\nfour\n", cx);

    view.update(cx, |view, _| view.transcript.set_output_truncated("run", true));
    publish("completed", "three\nfour\nfive\n", cx);
    assert_eq!(body(cx).trim(), "three\nfour\nfive");
    cx.update_window(window, |_, window, _| {
        assert_eq!(window.find("output-viewer-next").label(), Some("Load full output"));
    })
    .unwrap();
}

/// The call's own completion comes before its last output, and a command that
/// moved to the background runs on after both.
#[gpui_kit::test]
fn an_open_viewer_takes_output_that_arrives_after_the_call_ended(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let publish = |status: &str, output: Option<&str>, spool: Option<&str>, cx: &mut TestAppContext| {
        view.update(cx, |view, cx| {
            let mut row = TranscriptItem::new("run".into(), "tool".into(), "Command".into(), status.to_owned());
            row.command = Some("make".into());
            row.output = output.map(|output| output.to_owned().into());
            view.transcript.upsert(row);
            if let Some(spool) = spool {
                let _previous = view.session_load.live_output_spools.insert("run".into(), spool.into());
            }
            view.follow_live_output(cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let next = window.try_find("output-viewer-next");
            let body = window.find("output-viewer-body").label().unwrap().trim().to_owned();
            (body, next.and_then(|next| next.label().map(str::to_owned)))
        })
        .unwrap()
    };
    view.update(cx, |view, _| {
        view.selected_session_id = Some("session".into());
        let mut row = TranscriptItem::new("run".into(), "tool".into(), "Command".into(), "in progress".into());
        row.command = Some("make".into());
        row.output = Some("one\n".into());
        view.transcript.push(row);
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_output_viewer_for("run".into(), window, cx));
    })
    .unwrap();
    assert_eq!(publish("completed", Some("one\n"), None, cx).0, "one");
    let full = Some("Load full output".to_owned());
    assert_eq!(publish("completed", Some("one\ntwo\n"), Some("run:output"), cx), ("one\ntwo".into(), full.clone()));
    assert_ne!(
        publish("in progress", Some("one\ntwo\nthree\n"), None, cx),
        ("one\ntwo\nthree".into(), full.clone())
    );
    assert_eq!(publish("in progress", Some("one\ntwo\nfour\n"), None, cx).0, "one\ntwo\nfour");
    assert_eq!(publish("completed", Some("one\ntwo\nfour\nend\n"), None, cx), ("one\ntwo\nfour\nend".into(), full));
}

#[gpui_kit::test]
fn reading_back_in_a_long_live_output_stays_in_place(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let lines = |range: std::ops::Range<usize>| range.map(|line| format!("line {line:06}\n")).collect::<String>();
    let publish = |output: String, cx: &mut TestAppContext| {
        view.update(cx, |view, cx| {
            let mut row = TranscriptItem::new("run".into(), "tool".into(), "Command".into(), "in progress".into());
            row.command = Some("make".into());
            row.output = Some(output.into());
            view.transcript.upsert(row);
            view.follow_live_output(cx);
        });
        cx.run_until_parked();
    };
    publish(lines(0..5000), cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_output_viewer_for("run".into(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    let shown = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("output-viewer-body").label().unwrap().to_owned()
        })
        .unwrap()
    };
    let read = shown(cx);
    assert!(read.starts_with("line 000000\n"));
    // The row now drops its start with every line.
    for end in 5001..5004 {
        publish(lines(end - 5000..end), cx);
        assert_eq!(shown(cx), read);
    }
}
