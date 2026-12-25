use std::time::Duration;

use gpui_kit::component::theme::MotionTokens;

use super::*;

/// Transparent brand mark: exactly the stroke-only V path, no tile rect.
fn is_transparent_mark(svg: &str) -> bool {
    svg.starts_with("<svg")
        && svg.matches("<path").count() == 1
        && svg.contains("fill=\"none\"")
        && !svg.contains("fill=\"#")
}

#[test]
fn vtcode_nav_mark_is_the_stroke_only_v_on_transparency() {
    let mark = std::str::from_utf8(VTCODE_NAV_MARK_SVG).expect("nav mark must be UTF-8 SVG");
    assert!(is_transparent_mark(mark), "nav mark must be the stroke-only V on transparency");
    // The full tile carries an opaque background rect and must never
    // stand in for the nav mark: this arm proves the check discriminates.
    let tile = std::str::from_utf8(include_bytes!("../../../../../../../resources/icons/vtcode.svg"))
        .expect("tile must be UTF-8 SVG");
    assert!(!is_transparent_mark(tile), "opaque tile must fail the nav-mark check");
}

#[test]
fn segmented_choice_navigation_clamps_at_both_ends() {
    let step = |key: &'static str, current: usize, count: usize| {
        let keystroke = gpui_kit::Keystroke::parse(key).unwrap();
        segmented_choice_index(&keystroke, current, count)
    };
    assert_eq!(step("right", 0, 3), Some(1));
    assert_eq!(step("down", 1, 3), Some(2));
    assert_eq!(step("right", 2, 3), Some(2), "the last choice must not wrap");
    assert_eq!(step("left", 2, 3), Some(1));
    assert_eq!(step("up", 0, 3), Some(0), "the first choice must not wrap");
    assert_eq!(step("home", 2, 3), Some(0));
    assert_eq!(step("end", 0, 3), Some(2));
    assert_eq!(step("enter", 0, 3), None, "activation belongs to the owning scope");
    assert_eq!(step("right", 0, 0), None, "an empty choice has no target");
}

#[test]
fn button_tiers_keep_the_pointing_hand_cursor() {
    for mut button in [
        desktop_ghost_button("tier-cursor-ghost"),
        desktop_secondary_button("tier-cursor-secondary"),
        desktop_primary_button("tier-cursor-primary"),
        desktop_danger_button("tier-cursor-danger"),
    ] {
        assert_eq!(
            button.style().mouse_cursor,
            Some(CursorStyle::PointingHand),
            "every tier delegates to desktop_button"
        );
    }
}

#[test]
fn secondary_buttons_keep_their_inset_edges() {
    let mut button = desktop_secondary_button("inset-secondary");
    let edges = button.style().box_shadow.as_ref().expect("secondary buttons have inset edges");
    assert_eq!(edges.len(), 2);
    assert!(edges.iter().all(|edge| edge.inset));
    assert_eq!(edges[0].offset.y, px(1.));
    assert!(edges.iter().all(|edge| edge.spread_radius == px(1.)));
    // A strong black frame reads as an outline on a light theme's pale fill.
    assert!(edges[1].color.a <= 0.3, "frame alpha {}", edges[1].color.a);

    assert!(desktop_ghost_button("quiet-ghost").style().box_shadow.is_none());
}

#[test]
fn disabled_buttons_drop_instance_shadows() {
    for button in [
        desktop_secondary_button("disabled-secondary"),
        desktop_danger_button("disabled-danger"),
        desktop_primary_button("disabled-primary"),
    ] {
        let mut enabled = button.desktop_disabled(false);
        assert!(enabled.style().box_shadow.as_ref().is_some_and(|shadows| !shadows.is_empty()));

        let mut disabled = enabled.desktop_disabled(true);
        assert!(disabled.style().box_shadow.as_ref().is_some_and(Vec::is_empty));
        assert_eq!(disabled.style().mouse_cursor, Some(CursorStyle::Arrow));
    }
}

#[test]
fn primary_and_danger_share_weight_and_soft_neutral_shadows() {
    let mut button = desktop_primary_button("primary-resting");
    let mut danger = desktop_danger_button("danger-resting");
    assert_eq!(button.style().text.font_weight, danger.style().text.font_weight);
    assert!(danger.style().background.is_none(), "Kit owns the danger state fills");
    assert_eq!(button.style().box_shadow, danger.style().box_shadow);
    assert_eq!(button.style().text.font_weight, Some(gpui_kit::FontWeight::SEMIBOLD));
    assert!(button.style().background.is_none(), "Kit owns the primary state fills");
    let shadows = button.style().box_shadow.as_ref().expect("primary has shadows");
    let [drop, highlight, shade] = shadows.as_slice() else {
        panic!("expected one drop shadow and two face edges");
    };
    assert!(!drop.inset);
    assert!(drop.blur_radius > px(0.));
    assert!(highlight.inset && shade.inset);
    assert!(highlight.offset.y > px(0.) && shade.offset.y < px(0.));
    assert!(shadows.iter().all(|shadow| shadow.color.s == 0.0 && shadow.color.a < 0.30));
}

#[test]
fn severity_marker_style_maps_each_level_to_its_own_tone() {
    use gpui_kit::component::theme::ThemeColor;

    let sentinel = |h: f32| gpui_kit::Hsla { h, s: 0.5, l: 0.5, a: 1.0 };
    let white = gpui_kit::Hsla { h: 0.0, s: 0.0, l: 1.0, a: 1.0 };
    let black = gpui_kit::Hsla { h: 0.0, s: 0.0, l: 0.0, a: 1.0 };
    let mut colors = ThemeColor::default();
    colors.danger = sentinel(0.0);
    colors.warning = sentinel(0.33);
    colors.foreground = white;
    colors.popover = black;
    let error = severity_marker_style(NoticeSeverity::Error, &colors);
    let warning = severity_marker_style(NoticeSeverity::Warning, &colors);
    let info = severity_marker_style(NoticeSeverity::Info, &colors);

    assert_eq!(error.tone, colors.danger, "errors read the danger token");
    assert_eq!(warning.tone, colors.warning, "warnings keep their own tone, not danger");
    assert!(
        warning.marker_outlined && !error.marker_outlined && !info.marker_outlined,
        "warnings are outlined so severity is not carried by hue alone"
    );
    assert_eq!(info.tone, themes::muted_text(&colors), "info delegates to the muted text derivation");
    assert!(
        themes::contrast_ratio(info.tone, colors.popover) >= 4.5,
        "info tone holds AA against its surface, unlike a raw token pick"
    );
    assert_eq!(error.role, gpui_kit::Role::Alert, "errors announce as alerts");
    assert_eq!(warning.role, gpui_kit::Role::Status, "warnings announce as status");
    assert_eq!(info.role, gpui_kit::Role::Status, "info announces as status");
    assert_eq!(error.status_label, "error");
    assert_eq!(warning.status_label, "warning");
    assert_eq!(info.status_label, "info");
    assert_ne!(error.tone, warning.tone, "error and warning tones must not collapse");
    assert_ne!(warning.tone, info.tone, "warning and info tones must not collapse");
    assert_ne!(error.tone, info.tone, "error and info tones must not collapse");
}

/// The shimmer builder owns one `(resting, highlight)` pair and the
/// reduced-motion fallback, so a caller cannot dim a static label below AA or
/// hand Kit a band that out-paints the text it crosses.
#[gpui_kit::test]
fn shimmer_tones_dim_while_animating_and_hold_the_tone_when_static(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        let tone = cx.theme().colors.muted_foreground;

        cx.set_reduce_motion(false);
        let (resting, highlight) = shimmer_tones(tone, cx);
        assert_eq!(highlight, cx.theme().colors.foreground, "the sweep pins to the palette foreground");
        assert!(
            themes::contrast_ratio(resting, cx.theme().colors.background)
                < themes::contrast_ratio(tone, cx.theme().colors.background),
            "animated resting text must read quieter than its own tone"
        );

        cx.set_reduce_motion(true);
        let (resting, highlight) = shimmer_tones(tone, cx);
        assert_eq!(resting, tone, "reduced motion keeps the full readable tone");
        assert_eq!(highlight, tone, "a static label has no bright band to preserve");
    });
}

/// Motion-policy ratchet: every duration token our fades consume must stay
/// under the 300ms UI-animation ceiling, the enter curve must stay
/// ease-out-shaped (front-loaded progress), and the exit curve must stay
/// ease-in-shaped (the forward reveal's accelerating ramp). Pins the upstream
/// contract the unified `motion::fade_animation` depends on; `duration_slow`
/// is intentionally unpinned (nothing consumes it).
#[test]
fn shared_motion_tokens_stay_within_ui_animation_policy() {
    let motion = MotionTokens::default();
    for (name, duration) in [
        ("duration_fast", motion.duration_fast),
        ("duration_normal", motion.duration_normal),
    ] {
        assert!(duration <= Duration::from_millis(300), "{name} must stay under the 300ms UI-animation ceiling");
    }
    assert!(
        motion.easing_enter.sample(0.25) > 0.25 && motion.easing_enter.sample(0.5) > 0.5,
        "enter curve must stay ease-out-shaped for instant feedback"
    );
    assert!(
        motion.easing_exit.sample(0.25) < 0.25 && motion.easing_exit.sample(0.5) < 0.5,
        "exit curve must stay ease-in-shaped for the forward reveal"
    );
}

#[test]
fn untitled_threads_are_told_apart() {
    let start = |id: &str| session_display_title(id, None);
    let morning = start("session-vtcode-20260304T051500Z_000001-00042");
    let evening = start("session-vtcode-20260304T181500Z_000001-00042");
    assert_ne!(morning, evening);
    assert!(!morning.contains("session-"), "{morning}");
    let expected = chrono::DateTime::parse_from_rfc3339("2026-03-04T05:15:00Z")
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string();
    assert!(morning.ends_with(&expected), "{morning} should end with {expected}");
    // Ids without a start time keep a short stable name; an empty one is new.
    assert_eq!(start("session-abcdefghijk"), "Session abcdefgh");
    assert_eq!(start("0198f2aa-77"), "Session 0198f2aa");
    assert_eq!(start("session-"), "New thread");
    assert_eq!(session_display_title("session-x", Some("Fix login")), "Fix login");
}
