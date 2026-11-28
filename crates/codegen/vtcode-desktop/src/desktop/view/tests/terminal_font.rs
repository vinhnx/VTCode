//! Headless coverage for the embedded terminal's dedicated font controls.

use super::*;

#[gpui_kit::test]
fn terminal_font_picker_follow_code_clears_a_stale_override(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    // The headless font catalog is empty, so an unknown saved family must
    // resolve to the effective Code font rather than reach the renderer.
    view.update(cx, |view, cx| {
        view.preferences.terminal_font_family = Some("Removed Font".into());
        view.apply_typography(cx);
        // Persist the stale value so the post-picker load proves the clear was
        // saved, not merely applied in memory.
        view.save_preferences();
        assert_eq!(view.terminal_panel.terminal_font_family, cx.theme().mono_font_family);
    });
    assert_eq!(crate::desktop::preferences::Preferences::load().terminal_font_family(), Some("Removed Font"));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        scroll_settings_into_view(window, "choose-terminal-font", cx);
        window.within("settings-panel").click("choose-terminal-font", cx);
        window.render_frame(cx);
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
        assert_eq!(window.find("command-palette").label(), Some("Choose terminal font"));
        window.within("command-palette").press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(view.read(cx).palette_panel.palette.is_none());
        assert_eq!(view.read(cx).preferences.terminal_font_family(), None);
        assert_eq!(crate::desktop::preferences::Preferences::load().terminal_font_family(), None);
    })
    .unwrap();
}

#[gpui_kit::test]
fn smoothing_switch_has_an_accessible_name(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        scroll_settings_into_view(window, "smooth-font", cx);
        // An unlabeled Switch has no accessible name in Kit; the settings row
        // title is a separate node and does not name the control.
        assert_eq!(window.within("settings-panel").find("smooth-font").label(), Some("Smooth text"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn terminal_font_size_stepper_disables_at_both_bounds(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1280., 1100.);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        // Asymmetric ends: only decrease is available at 11px, only increase
        // at 32px. An enabled ghost button reports `None`, not `Some(false)`.
        for (size, minus_disabled, plus_disabled) in [(11, true, false), (32, false, true)] {
            view.update(cx, |view, cx| {
                view.preferences.set_terminal_font_size(size);
                view.apply_typography(cx);
                assert_eq!(view.terminal_panel.terminal_font_size, px(f32::from(size)));
            });
            window.render_frame(cx);
            scroll_settings_into_view(window, "font-terminal-0", cx);
            assert_eq!(
                window.within("settings-panel").find("font-terminal-0").disabled(),
                minus_disabled.then_some(true),
                "decrease state at {size}px"
            );
            assert_eq!(
                window.within("settings-panel").find("font-terminal-1").disabled(),
                plus_disabled.then_some(true),
                "increase state at {size}px"
            );
        }
    })
    .unwrap();
}
