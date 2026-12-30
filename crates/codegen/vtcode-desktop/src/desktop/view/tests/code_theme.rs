//! Code theme settings: search, keyboard choice, previews, and reset.

use super::*;
use crate::desktop::preferences::Preferences;
use crate::desktop::themes::active_code_surface;
use gpui_kit::component::theme::{ActiveTheme, ThemeMode};

#[test]
fn settings_search_finds_the_code_themes() {
    assert!(SettingsTab::Appearance.search_keywords().contains(&"code theme"));
}

fn paints_code_surface(window: &gpui_kit::Window, theme: &str) -> bool {
    let color = vtcode_ui::theme::code_theme(theme).unwrap().colors.background;
    let background: gpui_kit::Background = gpui_kit::rgb(vtcode_ui::theme::rgb_u32(color)).into();
    window.painted_quads().iter().any(|quad| quad.background == background)
}

/// Choosing Nord recolors the surface `shown`, and Auto gives it back.
pub(super) fn assert_follows_code_theme(
    window: AnyWindowHandle,
    view: &Entity<DesktopView>,
    shown: &'static str,
    cx: &mut TestAppContext,
) {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.apply_theme("ciapre-dark".into(), window, cx));
        for (theme, painted) in [(vtcode_ui::theme::code_theme("nord"), true), (None, false)] {
            view.update(cx, |view, cx| view.set_code_theme(ThemeMode::Dark, theme, cx));
            window.render_frame(cx);
            assert!(window.find(shown).visible());
            assert_eq!(paints_code_surface(window, "nord"), painted, "{shown}");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_code_theme_is_chosen_by_keyboard_and_cleared_by_reset(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1280., 1100.);
    // A page still fading in paints nothing.
    cx.update(|cx| cx.set_reduce_motion(true));
    // The dark choice must apply at once; the light one only waits.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.apply_theme("ciapre-dark".into(), window, cx);
            view.open_settings(window, cx);
        });
        assert_eq!(cx.theme().mode, ThemeMode::Dark);
    })
    .unwrap();
    for (select, default, query) in [
        ("dark-code-theme-select", "Ciapre Dark", "nord"),
        ("light-code-theme-select", "Vitesse Light", "github"),
    ] {
        cx.update_window(window, |_, window, cx| {
            scroll_settings_into_view(window, select, cx);
            assert_eq!(window.find(select).value(), Some(default));
            window.within(select).click("input", cx);
            window.input(query, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.press("enter", cx)).unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
        assert_eq!(window.find("dark-code-theme-select").value(), Some("Nord"));
        assert_eq!(window.find("light-code-theme-select").value(), Some("GitHub Light"));
        assert_eq!(cx.theme().highlight_theme.name, "Nord");
        // Four lines of code plus the padding, not squeezed by the row.
        let preview = window.find("code-theme-preview-dark").bounds();
        assert!(preview.size.height > cx.theme().mono_font_size * 1.6 * 4., "{preview:?}");
        // Each preview paints its own theme's background, whatever the mode.
        for theme in ["nord", "github-light"] {
            assert!(paints_code_surface(window, theme), "no {theme} preview");
        }
        let saved = Preferences::load().code_themes();
        assert_eq!(saved.dark.map(|theme| theme.id), Some("nord"));
        assert_eq!(saved.light.map(|theme| theme.id), Some("github-light"));

        scroll_settings_into_view(window, "reset-appearance", cx);
        window.click("reset-appearance", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("dark-code-theme-select").value(), Some("Ciapre Dark"));
        assert_eq!(window.find("light-code-theme-select").value(), Some("Vitesse Light"));
        assert_eq!(active_code_surface(cx).map(|surface| surface.background), Some(gpui_kit::rgb(0x222222).into()));
        assert_eq!(Preferences::load().code_themes(), Preferences::default().code_themes());
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_pickers_stack_when_they_no_longer_fit(cx: &mut TestAppContext) {
    for (width, side_by_side) in [(1280., true), (560., false)] {
        let (window, view) = open_desktop_sized(cx, width, 1100.);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.open_settings(window, cx));
            window.render_frame(cx);
            let light = window.find("code-theme-light").bounds();
            let dark = window.find("code-theme-dark").bounds();
            assert_eq!(light.top() == dark.top(), side_by_side, "{width}: {light:?} {dark:?}");
            assert_eq!(light.size.width, dark.size.width);
        })
        .unwrap();
    }
}
