use super::super::themes;
use super::*;

#[gpui_kit::test]
fn composer_installs_the_prompt_token_highlighter(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let language = view.read(cx).composer_panel.composer.read(cx).language_name().to_string();
        assert_eq!(language, super::super::composer_highlight::PROMPT_LANGUAGE);
    })
    .unwrap();
    // A theme change must keep the highlighter installed while swapping colors.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.apply_theme(themes::ThemeId::solarized::LIGHT.into(), window, cx));
        window.render_frame(cx);
        let language = view.read(cx).composer_panel.composer.read(cx).language_name().to_string();
        assert_eq!(language, super::super::composer_highlight::PROMPT_LANGUAGE);
    })
    .unwrap();
}

#[gpui_kit::test]
fn composer_slash_color_follows_contrast_changes(cx: &mut TestAppContext) {
    // Only accent_foreground (the slash-command color) is rewritten by the
    // contrast pass; the other token colors come from stable semantic slots.
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let before = *view.read(cx).composer_panel.composer_highlight_styles.borrow();
        view.update(cx, |view, cx| view.set_contrast(100.0, window, cx));
        let after = *view.read(cx).composer_panel.composer_highlight_styles.borrow();
        let expected = super::super::composer_highlight::ComposerHighlightStyles::from_colors(&cx.theme().colors);
        assert_ne!(before, after, "contrast must re-derive the slash-command color");
        assert_eq!(after, expected);
    })
    .unwrap();
}

#[gpui_kit::test]
fn composer_token_colors_follow_saved_theme_on_startup(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.contrast = 100;
            view.load_preferences(window, cx);
        });
        let after = *view.read(cx).composer_panel.composer_highlight_styles.borrow();
        let expected = super::super::composer_highlight::ComposerHighlightStyles::from_colors(&cx.theme().colors);
        assert_eq!(after, expected, "startup restore must seed token colors from the saved palette");
    })
    .unwrap();
}

#[gpui_kit::test]
fn composer_holds_a_five_row_minimum_with_a_tight_bottom_inset(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let frame = window.find("message-composer-frame").bounds();
        let send = window.find("send-prompt").bounds();
        let line_height = view.read(cx).composer_panel.composer.read(cx).line_height().unwrap_or(px(20.));
        assert!(
            frame.size.height >= px(line_height.as_f32() * 5.),
            "the draft area must reserve five rows even when empty: {frame:?}"
        );
        let bottom_gap = frame.origin.y + frame.size.height - (send.origin.y + send.size.height);
        assert!(
            bottom_gap <= px(8.),
            "no dead band under the button row: {bottom_gap:?} frame={frame:?} send={send:?}"
        );

        // Three painted rows must not clip inside the five-row surface.
        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value("one\ntwo\nthree", window, cx));
        });
        window.render_frame(cx);
        assert_eq!(window.find("message-composer-frame").bounds().size.height, frame.size.height);
    })
    .unwrap();
}

#[gpui_kit::test]
fn composer_expand_toggles_a_tall_edit_surface_without_losing_the_draft(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // End-state assertions use reduced motion so the sampled height is exact;
    // the motion itself is pinned by `composer_height_toggle_eases_between_surfaces`.
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        let draft = "one\ntwo\nthree";
        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value(draft, window, cx));
        });
        window.render_frame(cx);
        let compact = window.find("message-composer-frame").bounds().size.height;
        let cta = window.find("composer-expand");
        assert_eq!(cta.role(), Some(gpui_kit::Role::Button));
        assert_eq!(cta.label(), Some("Expand composer"));

        window.click("composer-expand", cx);
        window.render_frame(cx);
        let expanded = window.find("message-composer-frame").bounds().size.height;
        assert!(
            expanded > compact + px(100.),
            "expanded composer must be visibly taller: {compact:?} -> {expanded:?}"
        );
        assert!(view.read(cx).composer_panel.composer_expanded);
        assert_eq!(window.find("composer-expand").label(), Some("Collapse composer"));
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), draft);

        window.click("composer-expand", cx);
        window.render_frame(cx);
        assert_eq!(window.find("message-composer-frame").bounds().size.height, compact);
        assert!(!view.read(cx).composer_panel.composer_expanded);
    })
    .unwrap();
}

#[gpui_kit::test]
fn composer_height_toggle_eases_between_surfaces(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let expanded_rows = super::super::composer_render::COMPOSER_EXPANDED_LINES as f32;
    let compact = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            view.read(cx).composer_panel.composer_height_motion.sampled()
        })
        .unwrap();

    cx.update_window(window, |_, window, cx| window.click("composer-expand", cx))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(60));
    let mid = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            view.read(cx).composer_panel.composer_height_motion.sampled()
        })
        .unwrap();
    assert!(mid > compact && mid < expanded_rows, "the toggle must ease, not jump: {compact} -> {mid}");

    cx.executor().advance_clock(Duration::from_secs(1));
    let settled = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            view.read(cx).composer_panel.composer_height_motion.sampled()
        })
        .unwrap();
    assert_eq!(settled, expanded_rows);

    // Retarget mid-flight: the reverse starts from the painted value.
    cx.update_window(window, |_, window, cx| window.click("composer-expand", cx))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(60));
    let reversing = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            view.read(cx).composer_panel.composer_height_motion.sampled()
        })
        .unwrap();
    assert!(reversing < expanded_rows && reversing > 5.0, "reversal must resume mid-surface: {reversing}");
}

#[gpui_kit::test]
fn composer_auto_expands_long_drafts_with_an_accent_ring(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let long = (1..=8).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value(long.as_str(), window, cx));
        });
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let (expanded, auto) = view.read(cx).composer_expansion(cx);
        assert!(expanded, "long drafts engage the tall surface");
        assert!(auto, "auto mode owns the accent ring");
        assert_eq!(window.find("composer-expand").label(), Some("Collapse composer"));
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), long);
    })
    .unwrap();

    cx.update_window(window, |_, window, cx| {
        window.click("composer-expand", cx);
        window.render_frame(cx);
        let (expanded, auto) = view.read(cx).composer_expansion(cx);
        assert!(!expanded && !auto);
        assert!(
            view.read(cx).composer_panel.composer_collapse_override.get(),
            "manual collapse suppresses auto-expansion"
        );
    })
    .unwrap();

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value("one\ntwo", window, cx));
        });
        window.render_frame(cx);
        assert!(
            !view.read(cx).composer_panel.composer_collapse_override.get(),
            "shrinking clears the manual override"
        );
        let (expanded, _) = view.read(cx).composer_expansion(cx);
        assert!(!expanded);
    })
    .unwrap();

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value(long.as_str(), window, cx));
        });
        window.render_frame(cx);
        let (expanded, auto) = view.read(cx).composer_expansion(cx);
        assert!(expanded && auto, "the next overflow re-engages auto-expansion");
    })
    .unwrap();
}
