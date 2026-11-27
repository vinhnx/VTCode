use super::*;

#[test]
fn terminal_rows_for_height_floors_and_guards() {
    assert_eq!(terminal_rows_for_height(240.0, 18.0), Some(13));
    assert_eq!(terminal_rows_for_height(36.0, 18.0), Some(2));
    assert_eq!(terminal_rows_for_height(10.0, 18.0), Some(1));
    assert_eq!(terminal_rows_for_height(10000.0, 18.0), Some(512));
    assert_eq!(terminal_rows_for_height(-5.0, 18.0), None);
    assert_eq!(terminal_rows_for_height(240.0, 0.0), None);
    assert_eq!(terminal_rows_for_height(f32::NAN, 18.0), None);
    assert_eq!(terminal_rows_for_height(240.0, f32::NAN), None);
}

#[test]
fn terminal_pump_interval_backs_off_only_when_idle() {
    for ticks in 0..TERMINAL_PUMP_IDLE_BACKOFF_TICKS {
        assert_eq!(terminal_pump_interval(ticks), Duration::from_millis(16), "tick {ticks}");
    }
    assert_eq!(terminal_pump_interval(TERMINAL_PUMP_IDLE_BACKOFF_TICKS), Duration::from_millis(100));
    assert_eq!(terminal_pump_interval(u8::MAX), Duration::from_millis(100));
}

#[test]
fn terminal_row_height_scales_mono_size() {
    assert_eq!(terminal_row_height(px(13.)), 21.0);
    assert_eq!(terminal_row_height(px(16.)), 26.0);
}

#[test]
fn terminal_cell_for_point_maps_offsets_and_clamps() {
    use gpui_kit::{point, px};
    let origin = point(px(10.), px(20.));
    // Exact cell corners floor into their cell; centers land inside.
    assert_eq!(terminal_cell_for_point(point(px(10.), px(20.)), origin, 21.0, 8.0, 4, 40), Some((0, 0)));
    assert_eq!(terminal_cell_for_point(point(px(34.), px(62.)), origin, 21.0, 8.0, 4, 40), Some((2, 3)));
    // Past the text but inside the grid: clamp to the last column.
    assert_eq!(
        terminal_cell_for_point(point(px(10. + 80. * 8.), px(20.)), origin, 21.0, 8.0, 4, 80),
        Some((0, 79))
    );
    // Before the grid or past its rows: fail closed.
    assert_eq!(terminal_cell_for_point(point(px(9.), px(20.)), origin, 21.0, 8.0, 4, 40), None);
    assert_eq!(terminal_cell_for_point(point(px(10.), px(19.)), origin, 21.0, 8.0, 4, 40), None);
    assert_eq!(terminal_cell_for_point(point(px(10.), px(20. + 4. * 21.)), origin, 21.0, 8.0, 4, 40), None);
    // Degenerate metrics or grids never map.
    assert_eq!(terminal_cell_for_point(origin, origin, 0.0, 8.0, 4, 40), None);
    assert_eq!(terminal_cell_for_point(origin, origin, 21.0, 0.0, 4, 40), None);
    assert_eq!(terminal_cell_for_point(origin, origin, 21.0, 8.0, 0, 40), None);
}

#[test]
fn terminal_cols_for_width_floors_and_clamps() {
    assert_eq!(terminal_cols_for_width(800.0, 8.0), Some(100));
    assert_eq!(terminal_cols_for_width(803.0, 8.0), Some(100));
    assert_eq!(terminal_cols_for_width(7.0, 8.0), Some(1));
    assert_eq!(terminal_cols_for_width(100_000.0, 8.0), Some(512));
    assert_eq!(terminal_cols_for_width(0.0, 8.0), None);
    assert_eq!(terminal_cols_for_width(800.0, 0.0), None);
    assert_eq!(terminal_cols_for_width(f32::NAN, 8.0), None);
    assert_eq!(terminal_cols_for_width(800.0, f32::INFINITY), None);
}

#[test]
fn terminal_content_rows_subtracts_header_and_padding() {
    // 240px panel - 32px header - 16px vertical padding = 192px of rows.
    assert_eq!(terminal_content_rows(240.0, px(13.)), Some(9));
    assert_eq!(terminal_content_rows(48.0, px(13.)), None);
    assert_eq!(terminal_content_rows(240.0, px(0.)), None);
}

#[test]
fn terminal_short_dir_collapses_home_prefix() {
    let home = dirs::home_dir().expect("test env must have a home");
    assert_eq!(terminal_short_dir(&home), "~/");
    assert_eq!(terminal_short_dir(&home.join("code/vtcode")), "~/code/vtcode");
    assert_eq!(terminal_short_dir(Path::new("/tmp/x")), "/tmp/x");
    assert_eq!(terminal_short_dir(Path::new("/tmp/a\nb\tc")), "/tmp/abc");
}

#[test]
fn terminal_palette_auto_follows_mode_and_overrides_win() {
    use gpui_kit::component::theme::ThemeMode;
    use preferences::TerminalAnsiTheme;
    assert!(terminal_palette_is_dark(TerminalAnsiTheme::Auto, ThemeMode::Dark));
    assert!(!terminal_palette_is_dark(TerminalAnsiTheme::Auto, ThemeMode::Light));
    assert!(terminal_palette_is_dark(TerminalAnsiTheme::Dark, ThemeMode::Light));
    assert!(!terminal_palette_is_dark(TerminalAnsiTheme::Light, ThemeMode::Dark));
    assert!(terminal_palette_is_dark(TerminalAnsiTheme::Ciapre, ThemeMode::Light));
    assert!(!terminal_palette_is_dark(TerminalAnsiTheme::Latte, ThemeMode::Dark));
}

#[test]
fn terminal_palette_ciapre_ignores_mode_and_differs_from_both_tables() {
    use gpui_kit::component::theme::{ThemeColor, ThemeMode};
    use preferences::TerminalAnsiTheme;
    use rio_vt::config::colors::NamedColor;
    let colors = ThemeColor::default();
    let ciapre_dark = terminal_palette_for_setting(TerminalAnsiTheme::Ciapre, ThemeMode::Dark, &colors);
    let ciapre_light = terminal_palette_for_setting(TerminalAnsiTheme::Ciapre, ThemeMode::Light, &colors);
    assert_eq!(ciapre_dark[NamedColor::Red], ciapre_light[NamedColor::Red]);
    let auto_dark = terminal_palette_for_setting(TerminalAnsiTheme::Auto, ThemeMode::Dark, &colors);
    let auto_light = terminal_palette_for_setting(TerminalAnsiTheme::Auto, ThemeMode::Light, &colors);
    assert_ne!(ciapre_dark[NamedColor::Red], auto_dark[NamedColor::Red]);
    assert_ne!(ciapre_dark[NamedColor::Red], auto_light[NamedColor::Red]);
}

#[test]
fn terminal_palette_latte_ignores_mode_and_differs_from_both_tables() {
    use gpui_kit::component::theme::{ThemeColor, ThemeMode};
    use preferences::TerminalAnsiTheme;
    use rio_vt::config::colors::NamedColor;
    let colors = ThemeColor::default();
    let latte_dark = terminal_palette_for_setting(TerminalAnsiTheme::Latte, ThemeMode::Dark, &colors);
    let latte_light = terminal_palette_for_setting(TerminalAnsiTheme::Latte, ThemeMode::Light, &colors);
    assert_eq!(latte_dark[NamedColor::Red], latte_light[NamedColor::Red]);
    let auto_dark = terminal_palette_for_setting(TerminalAnsiTheme::Auto, ThemeMode::Dark, &colors);
    let auto_light = terminal_palette_for_setting(TerminalAnsiTheme::Auto, ThemeMode::Light, &colors);
    assert_ne!(latte_dark[NamedColor::Red], auto_dark[NamedColor::Red]);
    assert_ne!(latte_dark[NamedColor::Red], auto_light[NamedColor::Red]);
}

/// The swatch previews stay distinguishable in both modes: Auto shows
/// both flagship grounds instead of duplicating whichever of
/// Dark/Light the live mode resolves to, and the fixed schemes carry
/// dots distinct from their mode's shared table.
#[test]
fn terminal_scheme_preview_auto_splits_and_schemes_differ() {
    use gpui_kit::component::theme::{ThemeColor, ThemeMode};
    use preferences::TerminalAnsiTheme;
    let colors = ThemeColor::default();
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let auto = terminal_scheme_preview(TerminalAnsiTheme::Auto, mode, &colors);
        let dark = terminal_scheme_preview(TerminalAnsiTheme::Dark, mode, &colors);
        let light = terminal_scheme_preview(TerminalAnsiTheme::Light, mode, &colors);
        let ciapre = terminal_scheme_preview(TerminalAnsiTheme::Ciapre, mode, &colors);
        let latte = terminal_scheme_preview(TerminalAnsiTheme::Latte, mode, &colors);
        assert_eq!(auto.ground, dark.ground, "auto opens on the dark flagship in {mode:?}");
        assert_eq!(auto.ground_alt, Some(light.ground), "auto closes on the light flagship in {mode:?}");
        assert!(dark.ground_alt.is_none(), "dark keeps one ground in {mode:?}");
        assert!(light.ground_alt.is_none(), "light keeps one ground in {mode:?}");
        assert!(ciapre.ground_alt.is_none(), "ciapre keeps one ground in {mode:?}");
        assert!(latte.ground_alt.is_none(), "latte keeps one ground in {mode:?}");
        assert_ne!(dark.dots, ciapre.dots, "dark and ciapre dots differ in {mode:?}");
        assert_ne!(light.dots, latte.dots, "light and latte dots differ in {mode:?}");
    }
}

