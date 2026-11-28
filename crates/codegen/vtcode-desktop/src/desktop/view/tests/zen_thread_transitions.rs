use super::*;

fn load_thread(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<DesktopView>, session_id: &str) {
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.session_load.session_request = Some(vtcode_desktop_protocol::method::SESSION_LOAD);
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::SESSION_LOAD.into(),
                    error: None,
                    result: Some(json!({
                        "session": {
                            "sessionId": session_id,
                            "title": "Thread",
                            "workspace": "/workspace",
                            "completed": false,
                            "resumable": true,
                        },
                        "messages": [{"role": "assistant", "text": "Restored answer"}],
                    })),
                },
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn new_thread_preserves_zen_choice(cx: &mut TestAppContext) {
    for zen in [true, false] {
        let (window, view) = open_desktop(cx);
        let (commands, _requests) = tokio::sync::mpsc::channel(2);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.backend = Some(BackendHandle { commands });
                view.workspace = Some(std::env::temp_dir());
                view.selected_session_id = Some("old".into());
                view.transcript.push(TranscriptItem::new(
                    "old-message".into(),
                    "assistant".into(),
                    "VT Code".into(),
                    "Old conversation".into(),
                ));
                view.pane_layout.zen_mode = zen;
                assert!(view.begin_new_thread(cx));
                view.handle_backend_event(
                    BackendEvent::Response {
                        method: vtcode_desktop_protocol::method::SESSION_CLOSE.into(),
                        result: Some(json!({ "closed": true })),
                        error: None,
                    },
                    cx,
                );
            });
            window.render_frame(cx);
        })
        .unwrap();
        let persisted = cx.update(|cx| view.read(cx).pane_layout.zen_mode);
        assert_eq!(persisted, zen, "New thread must preserve zen={zen}");
    }
}

#[gpui_kit::test]
fn zen_new_thread_button_keeps_the_toggle_and_chrome(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(2);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.workspace = Some(std::env::temp_dir());
            view.selected_session_id = Some("old".into());
            view.transcript.push(TranscriptItem::new(
                "old-message".into(),
                "assistant".into(),
                "VT Code".into(),
                "Old conversation".into(),
            ));
            view.toggle_zen_mode(window, cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("zen-mode-toggle").label(), Some("Exit Zen mode"));
        window.click("nav-new-thread", cx);
        window.render_frame(cx);
        assert_eq!(window.find("zen-mode-toggle").label(), Some("Exit Zen mode"));
        assert!(window.try_find("thread-tabs").is_none(), "Zen still hides the normal-mode tab strip");
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::SESSION_CLOSE.into(),
                    result: Some(json!({ "closed": true })),
                    error: None,
                },
                cx,
            );
        });
        window.render_frame(cx);
        assert_eq!(window.find("zen-mode-toggle").label(), Some("Exit Zen mode"));
        assert!(window.try_find("thread-tabs").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn thread_switch_preserves_zen_choice(cx: &mut TestAppContext) {
    for zen in [true, false] {
        let (window, view) = open_desktop(cx);
        view.update(cx, |view, _| {
            view.pane_layout.zen_mode = zen;
        });
        load_thread(cx, window, &view, "next-thread");
        let persisted = cx.update(|cx| view.read(cx).pane_layout.zen_mode);
        assert_eq!(persisted, zen, "Thread switch must preserve zen={zen}");
    }
}
