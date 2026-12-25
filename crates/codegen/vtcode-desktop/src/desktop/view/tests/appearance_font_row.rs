//! Appearance font row: the label tracks the family `apply_typography`
//! resolved, so a rendered frame never rescans installed fonts.

use super::*;

fn open_appearance(window: &mut gpui_kit::Window, view: &Entity<DesktopView>, cx: &mut gpui_kit::App) {
    view.update(cx, |view, cx| view.open_settings(window, cx));
    window.render_frame(cx);
    assert_eq!(view.read(cx).settings_page.settings_tab, SettingsTab::Appearance);
}

/// Each scan makes the platform enumerate every installed font descriptor
/// and allocate a name for each, so the row reads the family stored by
/// `apply_typography` instead of resolving it again per frame.
#[gpui_kit::test]
fn appearance_frames_do_not_rescan_installed_fonts(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        open_appearance(window, &view, cx);
        let scans = typography::font_scans();
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert_eq!(typography::font_scans(), scans, "each Appearance frame rescanned installed fonts");
    })
    .unwrap();
}

#[gpui_kit::test]
fn appearance_font_row_tracks_the_applied_ui_family(cx: &mut TestAppContext) {
    // Headless tests enumerate no system fonts; supply the catalog the saved
    // preference is resolved against.
    typography::set_test_installed_fonts(Some(vec!["Helvetica Neue".into(), "Menlo".into()]));
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        open_appearance(window, &view, cx);
        let system_default = "Choose UI font, current: System · SF Pro";
        assert_eq!(window.find("choose-ui-font").label(), Some(system_default));

        view.update(cx, |view, cx| {
            view.preferences.ui_font_family = Some("Helvetica Neue".to_string());
            view.apply_typography(cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("choose-ui-font").label(), Some("Choose UI font, current: Helvetica Neue"));

        // A saved family that is not installed shows the default, not its name.
        view.update(cx, |view, cx| {
            view.preferences.ui_font_family = Some("Uninstalled Family".to_string());
            view.apply_typography(cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("choose-ui-font").label(), Some(system_default));
    })
    .unwrap();
    typography::set_test_installed_fonts(None);
}
