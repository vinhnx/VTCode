use super::*;
use crate::desktop::preferences::ChatWidth;
use crate::desktop::themes;

#[test]
fn appearance_search_finds_the_chat_width_setting() {
    let keywords = SettingsTab::Appearance.search_keywords();
    assert!(keywords.contains(&"chat width"), "Settings search must surface Chat width: {keywords:?}");
    assert!(keywords.contains(&"width"), "a short query must reach the Appearance page: {keywords:?}");
}

#[gpui_kit::test]
fn chat_width_preset_controls_the_column_cap(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        // A fresh install keeps the comfortable cap.
        assert_eq!(view.content_width(), 768.0);

        view.set_chat_width(ChatWidth::Wide, cx);
        assert_eq!(view.content_width(), 1200.0);

        view.set_chat_width(ChatWidth::FullExtend, cx);
        assert!(view.content_width() > 10_000.0, "full extend is effectively unbounded");

        view.set_chat_width(ChatWidth::Comfortable, cx);
        assert_eq!(view.content_width(), 768.0);
    });
}

#[gpui_kit::test]
fn chat_width_in_zen_keeps_comfortable_narrow_but_honors_wide_and_full(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.pane_layout.zen_mode = true;
        assert_eq!(view.content_width(), 680.0);

        view.set_chat_width(ChatWidth::Wide, cx);
        assert_eq!(view.content_width(), 1200.0);

        view.set_chat_width(ChatWidth::FullExtend, cx);
        assert!(view.content_width() > 10_000.0);
    });
}

#[gpui_kit::test]
fn zen_composer_footer_keeps_one_row_across_expansion_and_wraps_as_a_unit_when_narrow(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1750., 588.);
    cx.update(|cx| cx.set_reduce_motion(true));
    view.update(cx, |view, cx| {
        view.pane_layout.zen_mode = true;
        view.running = true;
        let mut configuration = runtime_options_config();
        configuration.model = "Muse Spark 1.3 Standard with a deliberately long context label".into();
        view.configuration = Some(configuration);
        cx.notify();
    });

    let compact = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let frame = window.find("message-composer-frame").bounds();
            let leading = window.find("composer-secondary-options").bounds();
            let model = window.find("pick-model").bounds();
            let effort = window.find("composer-effort").bounds();
            let cancel = window.find("cancel-turn").bounds();
            let expand = window.find("composer-expand").bounds();

            assert_eq!(frame.size.width, px(680.), "wide Zen keeps its reading column: {frame:?}");
            assert!(model.size.width >= px(120.), "model remains recognizable after flexing: {model:?}");
            for (name, control) in [
                ("leading", leading),
                ("model", model),
                ("effort", effort),
                ("cancel", cancel),
                ("expand", expand),
            ] {
                assert!(
                    (control.center().y - cancel.center().y).abs() <= px(1.),
                    "wide Zen footer stays on one row: {name}={control:?} cancel={cancel:?}"
                );
                assert!(
                    control.left() >= frame.left() && control.right() <= frame.right() + px(1.),
                    "{name} stays inside the composer: control={control:?} frame={frame:?}"
                );
            }

            window.click("composer-expand", cx);
            window.render_frame(cx);
            let expanded = window.find("message-composer-frame").bounds();
            assert_eq!(expanded.size.width, frame.size.width, "expansion changes height only");
            assert_eq!(expanded.bottom(), frame.bottom(), "expansion grows upward from the footer");
            assert!(expanded.size.height > frame.size.height + px(100.));
            assert_eq!(window.find("pick-model").bounds(), model, "footer geometry survives expansion");
            assert_eq!(window.find("cancel-turn").bounds(), cancel, "send/cancel stays put during expansion");
            frame
        })
        .unwrap();

    cx.simulate_window_resize(window, size(px(600.), px(800.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let frame = window.find("message-composer-frame").bounds();
        let leading = window.find("composer-secondary-options").bounds();
        let model = window.find("pick-model").bounds();
        let effort = window.find("composer-effort").bounds();
        let cancel = window.find("cancel-turn").bounds();

        assert!(model.top() > leading.bottom(), "narrow footer wraps the trailing cluster: {leading:?} vs {model:?}");
        assert_eq!(model.left(), leading.left(), "wrapped row restarts on the leading spine");
        assert_eq!(
            frame.right() - cancel.right(),
            leading.left() - frame.left(),
            "send and cancel keep the trailing corner when the footer wraps"
        );
        for (name, control) in [("model", model), ("effort", effort), ("cancel", cancel)] {
            assert!(
                (control.center().y - model.center().y).abs() <= px(1.),
                "narrow footer keeps model, effort, and send together: {name}={control:?} model={model:?}"
            );
            assert!(
                control.left() >= frame.left() && control.right() <= frame.right() + px(1.),
                "narrow {name} stays inside the composer: control={control:?} frame={frame:?}"
            );
        }
        assert!(frame.size.width < compact.size.width, "resize actually narrowed the composer");
    })
    .unwrap();
}

/// A wide column can still wrap when a long agent-mode label grows the
/// leading group. The flexible model wrapper must stop at the model button's
/// cap so effort and send stay adjacent to it instead of being pinned to the
/// trailing edge by `justify_end`.
#[gpui_kit::test]
fn zen_trailing_cluster_wraps_as_a_unit_when_the_leading_group_grows(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 700., 720.);
    cx.update(|cx| cx.set_reduce_motion(true));
    view.update(cx, |view, cx| {
        view.pane_layout.zen_mode = true;
        let mut configuration = runtime_options_config();
        if let Some(options) = configuration.session_options.as_mut() {
            options.mode = "custom-reviewer".into();
        }
        view.configuration = Some(configuration);
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let frame = window.find("message-composer-frame").bounds();
        let leading = window.find("composer-secondary-options").bounds();
        let model = window.find("pick-model").bounds();
        let effort = window.find("composer-effort").bounds();
        let send = window.find("send-prompt").bounds();

        assert!(frame.size.width >= px(640.), "precondition: single-row gate is active: {frame:?}");
        assert!(
            model.top() > leading.bottom(),
            "long leading controls still wrap the trailing cluster: {leading:?} vs {model:?}"
        );
        assert!(
            effort.left() >= model.right() && effort.left() - model.right() <= px(10.),
            "model and effort stay grouped: model={model:?} effort={effort:?}"
        );
        assert!(
            send.left() >= effort.right() && send.left() - effort.right() <= px(10.),
            "effort and send stay grouped: effort={effort:?} send={send:?}"
        );
        assert!(
            send.right() <= frame.right() + px(1.),
            "wrapped send stays inside the composer: send={send:?} frame={frame:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn full_extend_widens_the_rendered_column(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1400., 900.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.pane_layout.sidebar_open = false;
            view.pane_layout.zen_mode = false;
            view.set_chat_width(ChatWidth::Comfortable, cx);
        });
        window.render_frame(cx);
        let comfortable = window.find("message-composer-frame").bounds().size.width;

        view.update(cx, |view, cx| view.set_chat_width(ChatWidth::FullExtend, cx));
        window.render_frame(cx);
        let full = window.find("message-composer-frame").bounds().size.width;
        assert!(
            full > comfortable + px(300.),
            "full extend fills the conversation area: full={full:?} comfortable={comfortable:?}"
        );
    })
    .unwrap();
}

/// The transcript column and the composer share one centered cap, so every
/// row kind must land its visible text on the composer's edges: assistant
/// prose insets to the title spine inside the row, tool cards start on that
/// spine, and user pills keep their trailing shape. A row that adds its own
/// gutter on top of the scroller's shared inset reads as a left pad against
/// the composer.
#[gpui_kit::test]
fn transcript_aligns_with_composer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    running_turn_without_content(cx, &view);
    view.update(cx, |view, _| {
        view.transcript.push(TranscriptItem::new(
            "align-assistant".into(),
            "assistant".into(),
            "Assistant".into(),
            "an assistant reply".into(),
        ));
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.set_chat_width(ChatWidth::Comfortable, cx);
        });
        // The scroller virtualizes rows across frames; settle one frame
        // before measuring so the row bounds are final.
        window.render_frame(cx);
        window.render_frame(cx);
        let frame = window.find("message-composer-frame").bounds();
        let spine = themes::layout::padding::TITLE_SPINE.0 * window.rem_size().as_f32();
        let assistant = window.find("transcript-content-align-assistant").bounds();
        let body = window.find("message-body-align-assistant").bounds();
        assert_eq!(
            assistant.left(),
            frame.left(),
            "assistant row starts on the composer edge: {assistant:?} vs {frame:?}"
        );
        assert_eq!(
            assistant.right(),
            frame.right(),
            "assistant row ends on the composer edge: {assistant:?} vs {frame:?}"
        );
        assert_eq!(
            body.left(),
            frame.left() + px(spine),
            "assistant prose insets to the title spine: {body:?} vs {frame:?}"
        );
        let user = window.find("transcript-content-echo-1").bounds();
        assert_eq!(user.right(), frame.right(), "user pill trails to the composer edge: {user:?} vs {frame:?}");
    })
    .unwrap();
}
