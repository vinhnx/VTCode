#![cfg(unix)]
#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use vtcode_commons::ansi_capabilities::{ColorScheme, set_color_scheme_override};

use super::super::*;
use super::helpers::*;

#[test]
fn color_scheme_report_ignored_when_auto_disabled() {
    set_color_scheme_override(Some(ColorScheme::Dark));
    crate::theme::set_active_theme("ciapre").expect("ciapre is a built-in theme");
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    session.apply_terminal_color_scheme_report(false);

    assert_eq!(crate::theme::active_theme_id(), "ciapre", "report must be ignored without the auto opt-in");
}

#[test]
fn color_scheme_report_switches_to_matching_theme_when_auto_enabled() {
    set_color_scheme_override(Some(ColorScheme::Dark));
    crate::theme::set_active_theme("ciapre").expect("ciapre is a built-in theme");
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.handle_command(InlineCommand::SetColorSchemeAuto { enabled: true });

    session.apply_terminal_color_scheme_report(false);

    let active = crate::theme::active_theme_id();
    assert!(
        crate::theme::is_light_theme(&active),
        "light report must switch the dark theme to a light one, got {active}"
    );
}

#[test]
fn color_scheme_report_matching_scheme_is_noop() {
    set_color_scheme_override(Some(ColorScheme::Dark));
    crate::theme::set_active_theme("ciapre").expect("ciapre is a built-in theme");
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.handle_command(InlineCommand::SetColorSchemeAuto { enabled: true });

    session.apply_terminal_color_scheme_report(true);

    assert_eq!(
        crate::theme::active_theme_id(),
        "ciapre",
        "dark report while a dark theme is active must not retint"
    );
}

#[test]
#[serial_test::serial(theme_runtime)]
fn changing_the_diff_palette_repaints_printed_diffs_and_changing_back_restores_them() {
    use anstyle::{Color, RgbColor};
    use vtcode_commons::diff_theme::{DiffPalette, set_diff_palette};

    let rgb = |red, green, blue| Some(Color::Rgb(RgbColor(red, green, blue)));
    let segment = |text: &str, color, bg_color| InlineSegment {
        text: text.to_owned(),
        style: Arc::new(InlineTextStyle { color, bg_color, ..InlineTextStyle::default() }),
    };
    let mut session = AppSession::new(InlineTheme::default(), None, 24);
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Tool,
        segments: vec![
            segment("+", rgb(85, 255, 85), rgb(20, 58, 45)),
            segment("new", rgb(250, 250, 250), rgb(36, 100, 70)),
            segment("plain", rgb(85, 85, 255), None),
            // A tint that a syntax theme supplied keeps the marker chosen for it.
            segment("+", rgb(85, 255, 85), rgb(9, 40, 9)),
        ],
    });
    let mut paint = |palette| {
        set_diff_palette(palette);
        let theme = session.theme.clone();
        session.handle_command(InlineCommand::SetTheme { theme });
        let line = session
            .lines
            .iter()
            .find(|line| line.segments.iter().any(|segment| segment.text == "new"))
            .expect("the printed diff");
        let colors: Vec<_> = line
            .segments
            .iter()
            .map(|segment| (segment.style.color, segment.style.bg_color))
            .collect();
        (colors, line.revision)
    };
    let (before, _) = paint(DiffPalette::Default);
    let (colorblind, changed_revision) = paint(DiffPalette::ColorblindDark);
    let (_, unchanged_revision) = paint(DiffPalette::ColorblindDark);
    let (restored, _) = paint(DiffPalette::Default);

    assert_eq!(
        colorblind,
        [
            (rgb(81, 184, 224), rgb(0, 27, 41)),
            (rgb(250, 250, 250), rgb(0, 62, 92)),
            (rgb(85, 85, 255), None),
            (rgb(85, 255, 85), rgb(9, 40, 9)),
        ]
    );
    assert_eq!(changed_revision, unchanged_revision, "an unchanged palette must not touch the line");
    assert_eq!(restored, before);
}

#[test]
#[serial_test::serial(theme_runtime)]
fn command_output_in_a_marker_color_keeps_it_through_theme_and_palette_changes() {
    use anstyle::{Ansi256Color, Color, RgbColor};
    use vtcode_commons::diff_theme::{DiffPalette, set_diff_palette};

    // Colors that `bat`, `eza`, or a prompt may print, and that are also the
    // marker colors of one of the palettes.
    let printed = [
        Color::Ansi256(Ansi256Color(74)),
        Color::Ansi256(Ansi256Color(210)),
        Color::Rgb(RgbColor(85, 255, 85)),
    ];
    set_diff_palette(DiffPalette::Default);
    let mut session = AppSession::new(InlineTheme::default(), None, 24);
    let segment = |text: &str, color| InlineSegment {
        text: text.to_owned(),
        style: Arc::new(InlineTextStyle { color: Some(color), ..InlineTextStyle::default() }),
    };
    let mut segments: Vec<_> = printed.iter().map(|&color| segment("src", color)).collect();
    // The change count of an edit header has no tint, but it is a marker.
    segments.push(segment("+3", Color::Rgb(RgbColor(85, 255, 85))));
    session.handle_command(InlineCommand::AppendLine { kind: InlineMessageKind::Pty, segments });
    // Looks like a marker, but was never printed in the other palette.
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Pty,
        segments: vec![segment("-rw-r--r--", Color::Ansi256(Ansi256Color(74)))],
    });
    let mut paint = |palette| {
        set_diff_palette(palette);
        let theme = session.theme.clone();
        session.handle_command(InlineCommand::SetTheme { theme });
        let color = |line: &MessageLine| line.segments.iter().filter_map(|segment| segment.style.color).collect();
        session.lines.iter().map(color).collect::<Vec<Vec<_>>>()
    };
    let same_palette = paint(DiffPalette::Default);
    let colorblind = paint(DiffPalette::ColorblindDark);
    set_diff_palette(DiffPalette::Default);

    let count = Color::Rgb(RgbColor(85, 255, 85));
    let count_colorblind = Color::Rgb(RgbColor(81, 184, 224));
    let row = |count| printed.into_iter().chain([count]).collect::<Vec<_>>();
    assert_eq!(same_palette, [row(count), vec![Color::Ansi256(Ansi256Color(74))]]);
    assert_eq!(colorblind[0], row(count_colorblind));
}

/// A code theme preview repaints with the same UI theme, which must not take
/// the accents off headings and links that are already printed.
#[test]
fn repainting_the_same_theme_keeps_printed_accents() {
    use anstyle::{Color, RgbColor};

    let color = |red| Some(Color::Rgb(RgbColor(red, 20, 30)));
    let theme = |red| InlineTheme { primary: color(red), ..InlineTheme::default() };
    let mut session = AppSession::new(theme(10), None, VIEW_ROWS);
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Agent,
        segments: vec![InlineSegment {
            text: "Heading".into(),
            style: Arc::new(InlineTextStyle { color: color(10), ..InlineTextStyle::default() }),
        }],
    });
    let mut paint = |red| {
        session.handle_command(InlineCommand::SetTheme { theme: theme(red) });
        session.lines[0].segments[0].style.color
    };
    assert_eq!(paint(10), color(10));
    assert_eq!(paint(11), None, "another theme recolors it");
}
