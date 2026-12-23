use super::*;
use std::time::{Duration, Instant};

fn wake() -> TerminalWake {
    futures::channel::mpsc::channel(0).0
}

/// Only device, size, and color queries are answered. A clipboard request in
/// particular must neither read nor write the user's clipboard.
#[test]
fn only_queries_get_a_reply() {
    type Witness = fn(&RioEvent) -> bool;
    let probes: &[(&[u8], bool, Witness)] = &[
        (b"\x1b]52;c;SGVsbG8=\x07", false, |event| matches!(event, RioEvent::ClipboardStore(..))),
        (b"\x1b]52;c;?\x07", false, |event| matches!(event, RioEvent::ClipboardLoad(..))),
        (b"\x07", false, |event| matches!(event, RioEvent::Bell(..))),
        (b"\x1b]2;owned-title\x07", false, |event| matches!(event, RioEvent::Title(..))),
        (b"\x1b[6n", true, |event| matches!(event, RioEvent::PtyWrite(..))),
        (b"\x1b[14t", true, |event| matches!(event, RioEvent::TextAreaSizeRequest(..))),
        (b"\x1b]4;1;?\x07", true, |event| matches!(event, RioEvent::ColorRequest(..))),
    ];
    let palette = List::from(&Colors::default());
    for (bytes, answered, witness) in probes {
        let mut screen = TerminalScreen::new(8, 2, 10);
        let events = screen.process(bytes);
        assert!(events.iter().any(witness), "probe parsed nothing: {bytes:?}");
        for event in &events {
            let reply = terminal_reply(event, PtySize::default(), &screen, &palette);
            assert_eq!(reply.is_some(), *answered, "{event:?}");
        }
    }
}

#[test]
fn display_rows_are_memoized_until_grid_or_palette_changes() {
    let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
    let dir = tempfile::tempdir().unwrap();
    let palette = List::from(&Colors::default());
    let mut tab = TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, palette, wake()).unwrap();
    let rows = tab.display_rows();
    assert_eq!(rows.len(), 4);
    drop(rows);
    assert!(tab.display_rows_are_cached(), "first projection is cached");
    let snapshot = tab.display_rows().clone();
    assert_eq!(snapshot, *tab.display_rows(), "an unchanged grid reuses the projection");

    let _events = tab.screen.process(b"hello\r\n");
    assert!(!tab.display_rows_are_cached(), "output invalidates the projection");
    let _ = tab.display_rows();
    assert!(tab.display_rows_are_cached(), "the new revision is cached");

    tab.set_palette(List::from(&Colors::default()));
    assert!(!tab.display_rows_are_cached(), "palette changes invalidate the projection");
}

#[test]
fn terminal_palette_tracks_theme_without_replacing_ansi_colors() {
    let mut colors = ThemeColor::default();
    colors.foreground = gpui_kit::rgb(0xf0e0d0).into();
    colors.background = gpui_kit::rgb(0x102030).into();
    colors.caret = gpui_kit::rgb(0x80a0c0).into();
    let palette = palette_for_theme(&colors, true);
    let expected = |color: Hsla| {
        let color: Rgba = color.into();
        [color.r, color.g, color.b, color.a]
    };
    assert_eq!(palette[NamedColor::Foreground], expected(colors.foreground));
    assert_eq!(palette[NamedColor::Background], expected(colors.background));
    assert_eq!(palette[NamedColor::Cursor], expected(colors.caret));
    assert_eq!(palette[NamedColor::Red], List::from(&Colors::default())[NamedColor::Red]);
}

#[test]
fn terminal_palette_dark_table_keeps_rio_defaults() {
    let colors = ThemeColor::default();
    let palette = palette_for_theme(&colors, true);
    let rio = List::from(&Colors::default());
    for slot in 0..16 {
        assert_eq!(palette[slot], rio[slot], "dark slot {slot} must stay Rio's default");
    }
}

#[test]
fn terminal_palette_light_table_holds_contrast_on_every_light_theme() {
    use super::super::themes::{all_themes, contrast_ratio};
    let lights: Vec<_> = all_themes()
        .iter()
        .filter(|theme| theme.mode == gpui_kit::component::theme::ThemeMode::Light)
        .collect();
    assert!(!lights.is_empty(), "expected at least one built-in light theme");
    let colors = ThemeColor::default();
    let palette = palette_for_theme(&colors, false);
    let rio = List::from(&Colors::default());
    for slot in 0..16 {
        assert_ne!(palette[slot], rio[slot], "light slot {slot} must differ from dark");
        let [r, g, b, _] = palette[slot];
        let fg = Hsla::from(Rgba { r, g, b, a: 1.0 });
        for theme in &lights {
            let ratio = contrast_ratio(fg, theme.background);
            assert!(ratio >= 4.5, "{} slot {slot} fails AA: {ratio}", theme.id);
        }
    }
    // Theme chrome still wins for the default cells in both modes.
    let dark = palette_for_theme(&colors, true);
    assert_eq!(palette[NamedColor::Foreground], dark[NamedColor::Foreground]);
    assert_eq!(palette[NamedColor::Background], dark[NamedColor::Background]);
}

#[test]
fn terminal_tab_color_query_uses_palette_and_session_override() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let mut palette = List::from(&Colors::default());
    palette[1] = [0.0, 1.0, 0.0, 1.0];
    let size = PtySize::default();
    let events = screen.process(b"\x1b]4;1;?\x07");
    let response = events
        .into_iter()
        .find_map(|event| terminal_reply(&event, size, &screen, &palette))
        .unwrap();
    assert!(response.contains("rgb:0000/ffff/0000"));
    let _events = screen.process(b"\x1b]4;1;rgb:ff/00/00\x07");
    let events = screen.process(b"\x1b]4;1;?\x07");
    let response = events
        .into_iter()
        .find_map(|event| terminal_reply(&event, size, &screen, &palette))
        .unwrap();
    assert!(response.contains("rgb:ffff/0000/0000"));
}

#[test]
fn terminal_tab_answers_pixel_size_queries_with_current_dimensions() {
    let mut screen = TerminalScreen::new(50, 5, 10);
    let first = PtySize {
        rows: 5,
        cols: 50,
        pixel_width: 640,
        pixel_height: 180,
    };
    let second = PtySize {
        rows: 9,
        cols: 70,
        pixel_width: 910,
        pixel_height: 270,
    };
    let replies = |events: Vec<RioEvent>, size| {
        events
            .into_iter()
            .filter_map(|event| {
                terminal_reply(&event, size, &TerminalScreen::new(1, 1, 0), &List::from(&Colors::default()))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(replies(screen.process(b"\x1b[14t"), first), ["\x1b[4;180;640t"]);
    let _events = screen.resize(second.cols, second.rows);
    assert_eq!(replies(screen.process(b"\x1b[14t"), second), ["\x1b[4;270;910t"]);
}

#[test]
fn terminal_tab_drains_output_until_stream_closes_after_exit() {
    let dir = tempfile::tempdir().unwrap();
    let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
    let mut tab =
        TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, List::from(&Colors::default()), wake()).unwrap();
    tab.resize(PtySize { rows: 5, cols: 50, ..size }).unwrap();
    assert_eq!(tab.screen.grid().display_iter().count(), 250);
    tab.input(b"printf '\\007TAB_''MARKER'; exit 7\n".to_vec()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut changed = false;
    while tab.exit_status.is_none() || !tab.output_closed {
        assert!(Instant::now() < deadline, "terminal did not finish");
        let drain = tab.drain();
        changed |= drain.changed;
        std::thread::sleep(Duration::from_millis(10));
    }
    let text: String = tab.screen.grid().display_iter().map(|cell| cell.square.c()).collect();
    assert!(text.contains("TAB_MARKER"));
    assert!(changed);
    assert!(!tab.drain().changed);
    assert!(tab.exit_status.as_deref().unwrap().contains('7'));
    assert!(tab.error.is_none(), "{:?}", tab.error);
}

#[test]
fn terminal_tab_tracks_application_cursor_mode() {
    let dir = tempfile::tempdir().unwrap();
    let size = PtySize { rows: 4, cols: 40, pixel_width: 0, pixel_height: 0 };
    let mut tab =
        TerminalTab::spawn(dir.path(), Path::new("/bin/sh"), size, List::from(&Colors::default()), wake()).unwrap();
    assert!(!tab.app_cursor());
    let _events = tab.screen.process(b"\x1b[?1h");
    assert!(tab.app_cursor());
    let _events = tab.screen.process(b"\x1b[?1l");
    assert!(!tab.app_cursor());
}
