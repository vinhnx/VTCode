use super::*;
use gpui_kit::component::theme::Theme;

fn seed_titled_thread(view: &Entity<DesktopView>, cx: &mut TestAppContext) {
    view.update(cx, |view, cx| {
        view.workspace = Some(std::env::temp_dir());
        view.session_list.sessions = vec![vtcode_desktop_protocol::SessionSummary {
            session_id: "shell-thread".into(),
            title: Some("Fix the login timeout".into()),
            workspace: std::env::temp_dir().display().to_string(),
            completed: false,
            resumable: true,
            size_bytes: 0,
            updated_at: None,
            needs_attention: None,
        }];
        view.selected_session_id = Some("shell-thread".into());
        view.transcript.push(TranscriptItem::new(
            "shell-message".into(),
            "assistant".into(),
            "VT Code".into(),
            "Conversation remains visible.".into(),
        ));
        cx.notify();
    });
}

/// Thread identity and its actions share the title bar's one row, and the
/// conversation starts directly under the hairline with no second header.
#[gpui_kit::test]
fn the_title_bar_is_the_only_header_row(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    seed_titled_thread(&view, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find("title-bar").bounds();
        for id in [
            "thread-title",
            "thread-header-pin",
            "thread-header-new",
            "thread-header-cli",
        ] {
            let bounds = window.find(id).bounds();
            assert!(bar.contains(&bounds.center()), "{id} belongs to the title bar: {bounds:?} in {bar:?}");
        }
        assert!(window.try_find("title-bar-workspace").is_none(), "one identity at a time");
        assert_eq!(window.find("conversation-column").bounds().top(), window.find("toolbar-divider").bounds().bottom());
    })
    .unwrap();
}

/// Other routes and threadless windows name the workspace instead.
#[gpui_kit::test]
fn the_title_bar_names_the_workspace_without_a_visible_thread(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    seed_titled_thread(&view, cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("thread-header").is_none());
        assert!(window.try_find("title-bar-workspace").is_some());
    })
    .unwrap();
}

/// The reported column width must equal the laid-out one, because popups that
/// cannot size against their parent use it as a hard cap.
#[gpui_kit::test]
fn the_reported_column_width_matches_the_layout(cx: &mut TestAppContext) {
    for (width, sidebar_open) in [(1280., false), (1000., true), (700., false)] {
        let (window, view) = open_desktop_sized(cx, width, 800.);
        seed_titled_thread(&view, cx);
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = sidebar_open;
            view.preferences
                .set_chat_width(crate::desktop::preferences::ChatWidth::FullExtend);
        });
        for base_size in [14., 24.] {
            cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(base_size)));
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let reported = view.read(cx).conversation_column_width(window);
                let laid_out = window.find("message-composer-frame").bounds().size.width.as_f32();
                // The sidebar footprint includes a documented upper bound for
                // the resize handle, so the report may only err on the small side.
                let slack = if sidebar_open {
                    super::super::SIDEBAR_RESIZE_SLOP
                } else {
                    0.
                };
                assert!(
                    (-1. ..=slack + 1.).contains(&(laid_out - reported)),
                    "{width}px at {base_size}px: reported {reported}, laid out {laid_out}"
                );
            })
            .unwrap();
        }
    }
}
