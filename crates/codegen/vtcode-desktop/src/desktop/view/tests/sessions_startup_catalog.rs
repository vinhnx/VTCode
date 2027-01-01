use super::*;
use objc2_foundation::{NSPoint, NSRect, NSSize};

#[gpui_kit::test]
fn malformed_catalog_responses_preserve_the_last_valid_sessions_and_models(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let session = vtcode_desktop_protocol::SessionSummary {
        session_id: "saved-session".to_string(),
        title: Some("Keep this session".to_string()),
        workspace: std::env::temp_dir().display().to_string(),
        completed: true,
        resumable: true,
        size_bytes: 0,
        updated_at: None,
        needs_attention: None,
    };
    let model = vtcode_desktop_protocol::ModelInfo {
        provider: "openai".to_string(),
        id: "gpt-test".to_string(),
        display_name: "Test model".to_string(),
        context_window: None,
        current: true,
        recommended_rank: None,
        capabilities: None,
    };

    view.update(cx, |view, _| {
        view.session_list.sessions = vec![session.clone()];
        view.models = vec![model.clone()];
    });

    for result in [
        json!({ "unexpected": "object" }),
        json!([{
            "sessionId": "",
            "title": "Invalid row",
            "workspace": std::env::temp_dir().display().to_string(),
            "completed": false,
            "resumable": true,
        }]),
    ] {
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::SESSION_LIST.to_string(),
                    result: Some(result),
                    error: None,
                },
                cx,
            );
            assert_eq!(view.session_list.sessions.as_slice(), std::slice::from_ref(&session));
            assert_eq!(view.error.as_deref(), Some("The local service returned an invalid session list."));
        });
    }

    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::CONFIG_MODELS.to_string(),
                result: Some(json!({ "unexpected": "object" })),
                error: None,
            },
            cx,
        );
        assert_eq!(view.models.as_slice(), std::slice::from_ref(&model));
        assert_eq!(view.error.as_deref(), Some("The local service returned an invalid model catalog."));
    });
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
}

#[gpui_kit::test]
fn window_title_follows_the_selected_thread_title(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let summary = |session_id: &str, title: Option<&str>| vtcode_desktop_protocol::SessionSummary {
        session_id: session_id.into(),
        title: title.map(str::to_string),
        workspace: std::env::temp_dir().display().to_string(),
        completed: false,
        resumable: true,
        size_bytes: 0,
        updated_at: None,
        needs_attention: None,
    };
    view.update(cx, |view, _| {
        assert_eq!(view.window_title(), "VT Code");
        view.session_list.sessions = vec![
            summary("titled", Some("Fix the login timeout")),
            summary("untitled", None),
        ];
        view.selected_session_id = Some("titled".into());
        assert_eq!(view.window_title(), "Fix the login timeout");
        view.selected_session_id = Some("untitled".into());
        assert_eq!(view.window_title(), "VT Code");
        view.session_list.sessions[1].title = Some("   ".into());
        assert_eq!(view.window_title(), "VT Code", "blank titles fall back to the app name");
        view.selected_session_id = Some("missing".into());
        assert_eq!(view.window_title(), "VT Code");
    });
}

fn appkit_rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect {
        origin: NSPoint { x, y },
        size: NSSize { width, height },
    }
}

#[test]
fn maximized_launch_bounds_fill_the_main_screen_visible_frame() {
    // Main screen in AppKit's bottom-left origin: 28px menu bar on top, 60px Dock at the bottom.
    let frame = appkit_rect(0.0, 0.0, 1512.0, 982.0);
    let visible = appkit_rect(0.0, 60.0, 1512.0, 894.0);
    let bounds = super::super::launch_bounds::visible_bounds_from_frames(frame, visible).expect("insets convert");
    assert_eq!(bounds.origin, point(px(0.), px(28.)));
    assert_eq!(bounds.size, size(px(1512.), px(894.)));

    // Asymmetric: a left Dock shifts the origin right instead of down.
    let visible = appkit_rect(80.0, 0.0, 1432.0, 954.0);
    let bounds = super::super::launch_bounds::visible_bounds_from_frames(frame, visible).expect("left Dock converts");
    assert_eq!(bounds.origin, point(px(80.), px(28.)));
    assert_eq!(bounds.size, size(px(1432.), px(954.)));

    // No insets: visible equals frame, origin stays top-left.
    let bounds = super::super::launch_bounds::visible_bounds_from_frames(frame, frame).expect("full frame converts");
    assert_eq!(bounds.origin, point(px(0.), px(0.)));
    assert_eq!(bounds.size, size(px(1512.), px(982.)));

    // External monitor left of and below the main one, menu bar on top: the
    // origin stays relative to that monitor, whatever its place on the desk.
    let frame = appkit_rect(-1920.0, -98.0, 1920.0, 1080.0);
    let visible = appkit_rect(-1920.0, -98.0, 1920.0, 1055.0);
    let bounds = super::super::launch_bounds::visible_bounds_from_frames(frame, visible).expect("external converts");
    assert_eq!(bounds.origin, point(px(0.), px(25.)));
    assert_eq!(bounds.size, size(px(1920.), px(1055.)));

    // Offset frame with insets on both axes: the origin stays relative to the frame.
    let frame = appkit_rect(100.0, 200.0, 1000.0, 800.0);
    let visible = appkit_rect(180.0, 260.0, 920.0, 512.0);
    let bounds = super::super::launch_bounds::visible_bounds_from_frames(frame, visible).expect("offset converts");
    assert_eq!(bounds.origin, point(px(80.), px(228.)));
    assert_eq!(bounds.size, size(px(920.), px(512.)));
}

#[test]
fn maximized_launch_bounds_reject_degenerate_or_escaped_frames() {
    let frame = appkit_rect(0.0, 0.0, 1512.0, 982.0);
    for (name, visible) in [
        ("zero width", appkit_rect(0.0, 60.0, 0.0, 894.0)),
        ("negative height", appkit_rect(0.0, 60.0, 1512.0, -10.0)),
        ("NaN width", appkit_rect(0.0, 60.0, f64::NAN, 894.0)),
        ("escaped left", appkit_rect(-5.0, 60.0, 1512.0, 894.0)),
        ("taller than frame", appkit_rect(0.0, 0.0, 1512.0, 1000.0)),
    ] {
        assert!(
            super::super::launch_bounds::visible_bounds_from_frames(frame, visible).is_none(),
            "{name} must fall back to zoom"
        );
    }
}

#[test]
fn headless_probe_keeps_the_zoom_fallback() {
    assert!(
        super::super::launch_bounds::active_screen_frame().is_none(),
        "no AppKit screens headless: launch keeps the zoom fallback"
    );
}
