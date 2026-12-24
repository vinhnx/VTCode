use super::*;
use rio_vt::config::colors::{AnsiColor, Colors, NamedColor};
use rio_vt::crosswords::style::StyleFlags;

fn text(screen: &TerminalScreen) -> String {
    screen.grid().display_iter().map(|cell| cell.square.c()).collect()
}

#[test]
fn terminal_screen_revision_tracks_grid_mutations_only() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let palette = List::from(&Colors::default());
    let initial = screen.revision();
    let _events = screen.process(b"a");
    assert_ne!(screen.revision(), initial, "output invalidates the row projection");
    let after_output = screen.revision();
    let _rows = screen.display_rows(&palette);
    assert_eq!(screen.revision(), after_output, "reading the grid must not invalidate it");
    let _events = screen.resize(10, 3);
    assert_ne!(screen.revision(), after_output, "resize invalidates the projection");
    let after_resize = screen.revision();
    screen.start_selection(0, 0, Side::Left, SelectionType::Simple);
    assert_ne!(screen.revision(), after_resize, "selection invalidates the projection");
    let after_selection = screen.revision();
    screen.clear_selection();
    assert_ne!(screen.revision(), after_selection, "clearing selection invalidates the projection");
}

#[test]
fn terminal_screen_preserves_style_and_cursor_motion() {
    let mut screen = TerminalScreen::new(8, 3, 10);
    let _events = screen.process(b"ab\x1b[1;31mC\x1b[0m\x1b[2;4HZ");
    let cells: Vec<_> = screen.grid().display_iter().collect();
    assert_eq!(cells[2].square.c(), 'C');
    let style = screen.grid().style_of(cells[2].square);
    assert_eq!(style.fg, AnsiColor::Named(NamedColor::Red));
    assert!(style.flags.contains(StyleFlags::BOLD));
    assert_eq!(cells[11].square.c(), 'Z');
    assert_eq!(screen.cursor().pos.row.0, 1);
    assert_eq!(screen.cursor().pos.col.0, 4);
    let events = screen.process(b"\x1b[6n");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RioEvent::PtyWrite(_, reply) if reply == "\x1b[2;5R"))
    );
}

#[test]
fn terminal_screen_keeps_alternate_screen_and_sessions_independent() {
    let mut first = TerminalScreen::new(12, 3, 10);
    let mut second = TerminalScreen::new(12, 3, 10);
    let _events = first.process(b"first\x1b[?1049halt");
    let _events = second.process(b"second");
    assert!(first.in_alternate_screen());
    assert!(!second.in_alternate_screen());
    assert!(text(&first).contains("alt"));
    assert!(!text(&first).contains("first"));
    assert!(text(&second).contains("second"));
    let _events = first.process(b"\x1b[?1049l");
    assert!(!first.in_alternate_screen());
    assert!(text(&first).contains("first"));
    assert!(!text(&first).contains("alt"));
    assert!(text(&second).contains("second"));
}

#[test]
fn terminal_screen_scrollback_resize_and_device_reply() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let _events = screen.process(b"one\r\ntwo\r\nthree");
    assert!(screen.history_size() > 0);
    assert!(!text(&screen).contains("one"));
    let _events = screen.scroll(1);
    assert!(text(&screen).contains("one"));
    assert_eq!(screen.cursor().content, CursorShape::Hidden);
    let _events = screen.scroll(-1);
    let _events = screen.resize(10, 3);
    assert_eq!(screen.grid().display_iter().count(), 30);
    let events = screen.process(b"\x1b[6n");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, RioEvent::PtyWrite(_, reply) if reply.ends_with('R')))
    );
}

#[test]
fn terminal_screen_handles_split_utf8_and_zero_dimensions() {
    let mut screen = TerminalScreen::new(0, 0, 10);
    assert_eq!(screen.grid().display_iter().count(), 1);
    let _events = screen.resize(4, 2);
    let _events = screen.process(&[0xe7, 0x95]);
    let _events = screen.process(&[0x8c]);
    assert_eq!(screen.grid().display_iter().next().unwrap().square.c(), '界');
    assert_eq!(screen.grid().display_iter().count(), 8);
}

#[test]
fn terminal_screen_scroll_events_do_not_accumulate() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    for _ in 0..100 {
        let _events = screen.scroll(1);
    }
    assert!(screen.events.0.borrow().is_empty());
    assert!(screen.process(b"x").len() < 10);
}

#[test]
fn terminal_screen_selects_scrollback_and_rejects_invalid_cells() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let _events = screen.process(b"alpha\r\nbeta\r\ngamma");
    let _events = screen.scroll(1);
    screen.start_selection(0, 1, Side::Left, SelectionType::Simple);
    assert!(screen.extend_selection(0, 3));
    assert_eq!(screen.selected_text().as_deref(), Some("lph"));
    let range = screen.selection_range().unwrap();
    assert_eq!(range.start.row.0, -1);
    assert!(!screen.extend_selection(99, 99));
    assert_eq!(screen.selected_text().as_deref(), Some("lph"));
    screen.start_selection(2, 0, Side::Left, SelectionType::Simple);
    assert!(screen.selected_text().is_none());
    screen.start_selection(1, 0, Side::Left, SelectionType::Simple);
    assert!(screen.extend_selection(1, 3));
    assert_eq!(screen.selected_text().as_deref(), Some("beta"));
    screen.start_selection(1, 3, Side::Right, SelectionType::Simple);
    assert!(screen.extend_selection(1, 0));
    assert_eq!(screen.selected_text().as_deref(), Some("beta"));
    screen.clear_selection();
    assert!(screen.selection_range().is_none());
}

#[test]
fn terminal_screen_uses_each_sessions_input_modes_for_paste() {
    let mut first = TerminalScreen::new(8, 2, 10);
    let second = TerminalScreen::new(8, 2, 10);
    let _events = first.process(b"\x1b[?2004h\x1b[?1h");
    assert_eq!(first.paste_bytes("a\nb"), b"\x1b[200~a\rb\x1b[201~");
    assert_eq!(first.paste_bytes("a\x1b[201~b"), b"\x1b[200~a[201~b\x1b[201~");
    assert!(first.mode().contains(Mode::APP_CURSOR));
    assert_eq!(second.paste_bytes("a\r\nb\tc"), b"a\rb\tc");
    assert_eq!(second.paste_bytes("a\x03\x1b[A\u{9b}b"), b"a[Ab", "control characters never reach the shell");
    assert!(!second.mode().contains(Mode::APP_CURSOR));
    let _events = first.process(b"\x1b[?2004l\x1b[?1l");
    assert_eq!(first.paste_bytes("a\nb"), b"a\rb");
    assert!(!first.mode().contains(Mode::APP_CURSOR));
}

#[test]
fn terminal_screen_palette_overrides_are_isolated_and_resettable() {
    let mut first = TerminalScreen::new(8, 2, 10);
    let second = TerminalScreen::new(8, 2, 10);
    let _events = first.process(b"\x1b]4;1;rgb:ff/00/00\x07");
    assert!(first.color_overrides()[1].is_some());
    assert!(second.color_overrides()[1].is_none());
    let fallback = [0.1, 0.2, 0.3, 1.0];
    assert_eq!(first.palette_color(1, fallback), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(second.palette_color(1, fallback), fallback);
    let _events = first.process(b"\x1b]104;1\x07");
    assert!(first.color_overrides()[1].is_none());
    assert_eq!(first.palette_color(1, fallback), fallback);
}

fn rgba_of(palette: &List, named: NamedColor) -> Rgba {
    let color = palette[named];
    Rgba { r: color[0], g: color[1], b: color[2], a: color[3] }
}

fn rgba_slot(palette: &List, index: usize) -> Rgba {
    let color = palette[index];
    Rgba { r: color[0], g: color[1], b: color[2], a: color[3] }
}

#[test]
fn terminal_screen_display_rows_coalesce_styles_and_invert_cursor() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process(b"ab\x1b[1;31mC");
    let rows = screen.display_rows(&palette);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].len(), 4);
    assert_eq!(rows[0][0].text, "ab");
    assert!(!rows[0][0].bold);
    assert_eq!(rows[0][1].text, "C");
    assert!(rows[0][1].bold);
    assert_eq!(rows[0][1].fg, rgba_of(&palette, NamedColor::Red));
    assert_eq!(rows[0][2].text, " ");
    assert_eq!(rows[0][2].fg, rows[0][0].bg);
    assert_eq!(rows[0][2].bg, rows[0][0].fg);
    assert_eq!(rows[0][3].text, "    ");
    assert_eq!(rows[1].len(), 1);
    assert_eq!(rows[1][0].text, "        ");
    assert!(rows[0][0].default_bg, "plain run must stay transparent");
    assert!(!rows[0][2].default_bg, "cursor swap must paint");
}

#[test]
fn terminal_screen_display_rows_swap_inverse_cells() {
    let mut screen = TerminalScreen::new(8, 1, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process(b"\x1b[7mZ\x1b[0mXY");
    let rows = screen.display_rows(&palette);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].len(), 4);
    assert_eq!(rows[0][0].text, "Z");
    assert_eq!(rows[0][0].fg, rows[0][1].bg);
    assert_eq!(rows[0][0].bg, rows[0][1].fg);
    assert_eq!(rows[0][1].text, "XY");
    assert_eq!(rows[0][2].text, " ");
    assert_eq!(rows[0][2].fg, rows[0][1].bg);
    assert_eq!(rows[0][3].text, "    ");
    // Inverse and cursor swaps repaint: only the plain runs stay transparent.
    assert!(!rows[0][0].default_bg);
    assert!(rows[0][1].default_bg);
    assert!(!rows[0][2].default_bg);
    assert!(rows[0][3].default_bg);
}

#[test]
fn terminal_screen_display_rows_paint_explicit_backgrounds() {
    let mut screen = TerminalScreen::new(8, 1, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process(b"a\x1b[44mB\x1b[0m");
    let rows = screen.display_rows(&palette);
    assert!(rows[0][0].default_bg, "plain cell must stay transparent");
    assert_eq!(rows[0][1].text, "B");
    assert!(!rows[0][1].default_bg, "SGR background must paint");
    assert_eq!(rows[0][1].bg, rgba_of(&palette, NamedColor::Blue));
}

#[test]
fn terminal_screen_default_bg_flag_ignores_palette_background() {
    // Structural sync proof: the flag is derived from the cell style,
    // so a stale palette changes resolved values without repainting
    // default cells (the renderer skips their bg fill entirely).
    let mut screen = TerminalScreen::new(8, 1, 10);
    let _events = screen.process(b"\x1b[44mB\x1b[0mC");
    let fresh = List::from(&Colors::default());
    let mut stale = List::from(&Colors::default());
    stale[NamedColor::Background] = [1.0, 0.0, 0.0, 1.0];
    let fresh_rows = screen.display_rows(&fresh);
    let stale_rows = screen.display_rows(&stale);
    let flags = |rows: &[Vec<TerminalRowRun>]| rows.iter().flatten().map(|run| run.default_bg).collect::<Vec<_>>();
    assert_eq!(flags(&fresh_rows), flags(&stale_rows));
    assert!(flags(&fresh_rows).iter().any(|flag| *flag));
    assert!(flags(&fresh_rows).iter().any(|flag| !flag));
    let fresh_default = fresh_rows.iter().flatten().find(|run| run.default_bg).unwrap();
    let stale_default = stale_rows.iter().flatten().find(|run| run.default_bg).unwrap();
    assert_ne!(fresh_default.bg, stale_default.bg, "palettes must actually differ");
}

#[test]
fn terminal_screen_display_rows_paint_selected_runs() {
    use rio_vt::crosswords::pos::Side;
    use rio_vt::selection::SelectionType;
    let mut screen = TerminalScreen::new(8, 1, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process(b"abcdef");
    screen.start_selection(0, 1, Side::Left, SelectionType::Simple);
    assert!(screen.extend_selection(0, 2));
    let rows = screen.display_rows(&palette);
    assert!(rows[0][0].default_bg, "unselected edge must stay transparent");
    assert!(rows[0].iter().any(|run| !run.default_bg), "selection and cursor swaps must paint");
}

#[test]
fn terminal_screen_display_rows_resolve_indexed_override_and_rgb() {
    let mut screen = TerminalScreen::new(8, 1, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process(b"\x1b[38;5;9mX");
    let rows = screen.display_rows(&palette);
    assert_eq!(rows[0][0].text, "X");
    assert_eq!(rows[0][0].fg, rgba_slot(&palette, 9));
    assert_ne!(rows[0][0].fg, rgba_slot(&palette, 1));
    let _events = screen.process(b"\x1b]4;9;rgb:00/ff/00\x07\x1b[38;5;9mY\x1b[38;2;10;20;30mZ");
    let rows = screen.display_rows(&palette);
    assert_eq!(rows[0][0].text, "XY");
    assert_eq!(
        rows[0][0].fg,
        Rgba {
            r: 0.0 / 255.0,
            g: 255.0 / 255.0,
            b: 0.0 / 255.0,
            a: 1.0
        }
    );
    assert_eq!(rows[0][1].text, "Z");
    assert_eq!(
        rows[0][1].fg,
        Rgba {
            r: 10.0 / 255.0,
            g: 20.0 / 255.0,
            b: 30.0 / 255.0,
            a: 1.0
        }
    );
}

#[test]
fn terminal_screen_display_rows_skip_inversion_when_cursor_hidden() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process(b"one\r\ntwo\r\nthree");
    let _events = screen.scroll(1);
    let rows = screen.display_rows(&palette);
    let background = rgba_of(&palette, NamedColor::Background);
    assert!(rows.iter().flatten().all(|run| run.bg == background));
}

#[test]
fn terminal_screen_display_rows_keep_wide_glyphs_without_spacer_runs() {
    let mut screen = TerminalScreen::new(8, 1, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process("界x".as_bytes());
    let rows = screen.display_rows(&palette);
    assert_eq!(rows.len(), 1);
    let text: String = rows[0].iter().map(|run| run.text.as_str()).collect();
    assert!(text.starts_with("界x"), "{text:?}");
}

#[test]
fn terminal_screen_display_rows_highlight_selection_both_directions() {
    let palette = List::from(&Colors::default());
    let project = |reverse: bool| {
        let mut screen = TerminalScreen::new(8, 3, 10);
        let _events = screen.process(b"aaa\r\nbbb\r\nccc");
        if reverse {
            screen.start_selection(1, 2, Side::Right, SelectionType::Simple);
            assert!(screen.extend_selection(0, 1));
        } else {
            screen.start_selection(0, 1, Side::Left, SelectionType::Simple);
            assert!(screen.extend_selection(1, 2));
        }
        screen.display_rows(&palette)
    };
    let (forward, reversed) = (project(false), project(true));
    assert_eq!(forward, reversed);
    let plain = rgba_of(&palette, NamedColor::Foreground);
    let ground = rgba_of(&palette, NamedColor::Background);
    assert_eq!(forward[0].len(), 2);
    assert_eq!(forward[0][0].text, "a");
    assert_eq!(forward[0][0].fg, plain);
    assert_eq!(forward[0][1].text, "aa     ");
    assert_eq!(forward[0][1].fg, ground);
    assert_eq!(forward[0][1].bg, plain);
    assert_eq!(forward[1][0].text, "bbb");
    assert_eq!(forward[1][0].fg, ground);
}

#[test]
fn terminal_screen_select_all_covers_viewport_text() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let _events = screen.process(b"ab\r\ncd");
    screen.select_all();
    let text = screen.selected_text().unwrap();
    assert!(text.contains("ab") && text.contains("cd"), "{text:?}");
}

#[test]
fn terminal_screen_select_all_includes_scrollback_in_order() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let _events = screen.process(b"l1\r\nl2\r\nl3\r\nl4");
    assert!(screen.history_size() >= 2, "fixture needs scrollback, got {}", screen.history_size());
    screen.select_all();
    let text = screen.selected_text().unwrap();
    let positions: Vec<usize> = ["l1", "l2", "l3", "l4"]
        .iter()
        .map(|line| text.find(line).unwrap_or(usize::MAX))
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "selection spans scrollback and viewport in order: {text:?}"
    );
}

#[test]
fn terminal_screen_select_all_while_scrolled_up_still_covers_everything() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let _events = screen.process(b"l1\r\nl2\r\nl3\r\nl4");
    let _events = screen.scroll(10);
    screen.select_all();
    let text = screen.selected_text().unwrap();
    assert!(text.contains("l1") && text.contains("l4"), "scroll position must not shrink select-all: {text:?}");
}

#[test]
fn terminal_screen_select_all_after_scrollback_eviction_starts_at_oldest_kept_line() {
    let mut screen = TerminalScreen::new(8, 2, 3);
    let _events = screen.process(b"l1\r\nl2\r\nl3\r\nl4\r\nl5\r\nl6");
    assert_eq!(screen.history_size(), 3, "ring keeps only the newest three history lines");
    screen.select_all();
    let text = screen.selected_text().unwrap();
    assert!(!text.contains("l1"), "evicted line is gone: {text:?}");
    assert!(
        text.contains("l2") && text.contains("l3") && text.contains("l4") && text.contains("l5") && text.contains("l6"),
        "kept scrollback plus viewport selected: {text:?}"
    );
}

#[test]
fn terminal_screen_select_all_in_alternate_screen_stays_on_screen() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let _events = screen.process(b"mainline\r\n\x1b[?1049hALTTEXT");
    screen.select_all();
    let text = screen.selected_text().unwrap();
    assert!(text.contains("ALTTEXT"), "alternate screen text selected: {text:?}");
    assert!(!text.contains("mainline"), "alternate screen has no scrollback to select: {text:?}");
}

/// Rows below the last text stay unmarked, whether empty or only spaces.
#[test]
fn select_all_ends_at_the_last_row_with_text() {
    let mut screen = TerminalScreen::new(8, 5, 10);
    let _events = screen.process(b"ab\r\n\r\ncd\r\n   ");
    screen.select_all();
    let range = screen.selection_range().unwrap();
    assert_eq!((range.start.row.0, range.end.row.0), (0, 2));
    let mut empty = TerminalScreen::new(8, 5, 10);
    empty.select_all();
    assert_eq!(empty.selected_text().map(|text| text.trim().to_owned()).unwrap_or_default(), "");
}

#[test]
fn a_selection_keeps_its_start_while_output_scrolls() {
    let mut screen = TerminalScreen::new(8, 3, 10);
    assert!(!screen.extend_selection(0, 0), "nothing to extend yet");
    let _events = screen.process(b"one\r\ntwo\r\nsix");
    screen.start_selection(1, 0, Side::Left, SelectionType::Simple);
    let _events = screen.process(b"\r\nten");
    assert!(screen.extend_selection(1, 2));
    assert_eq!(screen.selected_text().as_deref(), Some("two\nsix"));
    // Back past the start: both end cells stay included.
    let _events = screen.scroll(1);
    assert!(screen.extend_selection(0, 1));
    assert_eq!(screen.selected_text().as_deref(), Some("ne\nt"));
}

#[test]
fn terminal_screen_display_rows_highlight_scrolled_selection() {
    let mut screen = TerminalScreen::new(8, 3, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process(b"aaa\r\nbbb\r\nccc\r\nddd");
    let _events = screen.scroll(1);
    screen.start_selection(0, 0, Side::Left, SelectionType::Simple);
    assert!(screen.extend_selection(0, 2));
    let rows = screen.display_rows(&palette);
    let plain = rgba_of(&palette, NamedColor::Foreground);
    let ground = rgba_of(&palette, NamedColor::Background);
    assert_eq!(rows[0][0].text, "aaa");
    assert_eq!(rows[0][0].fg, ground);
    assert_eq!(rows[0][0].bg, plain);
    assert_eq!(rows[0][1].fg, plain);
    assert_eq!(rows[1][0].fg, plain);
}

#[test]
fn a_selection_fill_keeps_readable_colors_and_replaces_the_rest() {
    let mut screen = TerminalScreen::new(8, 1, 0);
    screen.set_cursor_shown(false);
    let mut palette = List::from(&Colors::default());
    palette[NamedColor::Foreground] = [0.0, 0.0, 0.0, 1.0];
    palette[NamedColor::Background] = [1.0, 1.0, 1.0, 1.0];
    palette[NamedColor::Red] = [0.5, 0.0, 0.0, 1.0];
    palette[NamedColor::Yellow] = [0.9, 0.9, 0.5, 1.0];
    let fill = Rgba { r: 0.8, g: 0.8, b: 0.8, a: 1.0 };
    let revision = screen.revision();
    screen.set_selection_fill(fill);
    assert_ne!(screen.revision(), revision, "a cached projection must not survive the change");
    let _events = screen.process(b"a\x1b[31mb\x1b[33mc\x1b[0md");
    screen.start_selection(0, 0, Side::Left, SelectionType::Simple);
    assert!(screen.extend_selection(0, 2));
    let rows = screen.display_rows(&palette);
    let cells: Vec<_> = rows[0]
        .iter()
        .map(|run| (run.text.trim_end(), run.fg, run.bg == fill))
        .collect();
    let black = rgba_of(&palette, NamedColor::Foreground);
    assert_eq!(
        cells,
        [
            ("a", black, true),
            ("b", rgba_of(&palette, NamedColor::Red), true),
            ("c", black, true),
            ("d", black, false),
        ]
    );
}

#[test]
fn text_styles_reach_the_renderer() {
    let mut screen = TerminalScreen::new(12, 1, 0);
    screen.set_cursor_shown(false);
    let mut palette = List::from(&Colors::default());
    palette[NamedColor::Foreground] = [0.0, 0.0, 0.0, 1.0];
    palette[NamedColor::Background] = [1.0, 1.0, 1.0, 1.0];
    let _events = screen.process(b"\x1b[3mi\x1b[0;4mu\x1b[0;4:3mw\x1b[0;9ms\x1b[0;2md\x1b[0;8mpw\x1b[0mx");
    let rows = screen.display_rows(&palette);
    let styles: Vec<_> = rows[0]
        .iter()
        .map(|run| (run.text.trim_end(), run.italic, run.underline, run.strikeout))
        .collect();
    assert_eq!(
        styles,
        [
            ("i", true, false, false),
            ("uw", false, true, false),
            ("s", false, false, true),
            ("d", false, false, false),
            // Concealed text, such as a password, is never drawn.
            ("  x", false, false, false),
        ]
    );
    let black = rgba_of(&palette, NamedColor::Foreground);
    let faint = rows[0][3].fg;
    assert_ne!(faint, black);
    assert!(contrast_ratio(faint.into(), rgba_of(&palette, NamedColor::Background).into()) >= TEXT_CONTRAST);
}

/// What a selection hands over is what it shows.
#[test]
fn selecting_concealed_text_reveals_it() {
    let mut screen = TerminalScreen::new(8, 1, 0);
    screen.set_cursor_shown(false);
    let palette = List::from(&Colors::default());
    let drawn = |screen: &TerminalScreen| -> String {
        screen.display_rows(&palette)[0].iter().map(|run| run.text.as_str()).collect()
    };
    let _events = screen.process(b"a\x1b[8mpw\x1b[0mb");
    assert_eq!(drawn(&screen).trim_end(), "a  b");
    screen.start_selection(0, 0, Side::Left, SelectionType::Simple);
    assert!(screen.extend_selection(0, 1));
    assert_eq!(screen.selected_text().as_deref(), Some("ap"));
    assert_eq!(drawn(&screen).trim_end(), "ap b", "only the selected cell is revealed");
    screen.clear_selection();
    assert_eq!(drawn(&screen).trim_end(), "a  b");
}

#[test]
fn default_text_stays_readable_on_a_dark_colored_background() {
    let mut screen = TerminalScreen::new(2, 1, 0);
    screen.set_cursor_shown(false);
    let mut palette = List::from(&Colors::default());
    palette[NamedColor::Foreground] = [0.0, 0.0, 0.0, 1.0];
    palette[NamedColor::Background] = [1.0, 1.0, 1.0, 1.0];
    palette[NamedColor::Blue] = [0.0, 0.0, 0.4, 1.0];
    palette[NamedColor::Yellow] = [1.0, 1.0, 0.0, 1.0];
    let _events = screen.process(b"\x1b[44ma\x1b[43mb");
    let rows = screen.display_rows(&palette);
    assert_eq!(rows[0][0].fg, rgba_of(&palette, NamedColor::Background));
    assert_eq!(rows[0][1].fg, rgba_of(&palette, NamedColor::Foreground));
}

#[test]
fn terminal_screen_output_flood_keeps_scrollback_capped() {
    let mut screen = TerminalScreen::new(80, 24, 100);
    for line in 0..500 {
        let _events = screen.process(format!("flood line {line:04}\n").as_bytes());
    }
    assert_eq!(screen.history_size(), 100);
    // The grid still renders the latest viewport after the flood.
    let rendered = text(&screen);
    assert!(rendered.contains("flood line 0499"), "latest output must survive");
    assert!(!rendered.contains("flood line 0000"), "oldest output must scroll out");
}

#[test]
fn terminal_screen_unterminated_osc_parks_until_st_without_hanging() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let mut hostile = b"\x1b]52;c;".to_vec();
    hostile.extend(std::iter::repeat_n(b'A', 1_000_000));
    let parked = screen.process(&hostile);
    assert!(
        !parked.iter().any(|event| matches!(event, RioEvent::ClipboardStore(..))),
        "unterminated OSC must not emit"
    );
    let completed = screen.process(b"\x07");
    assert_eq!(
        completed
            .iter()
            .filter(|event| matches!(event, RioEvent::ClipboardStore(..)))
            .count(),
        1,
        "terminator completes exactly one store"
    );
}

#[test]
fn terminal_screen_point_selections_expand_word_and_line() {
    let mut screen = TerminalScreen::new(20, 3, 10);
    let _events = screen.process(b"alpha beta\r\ngamma");
    screen.start_selection(0, 7, Side::Left, SelectionType::Semantic);
    assert_eq!(screen.selected_text().as_deref(), Some("beta"));
    screen.start_selection(0, 0, Side::Left, SelectionType::Semantic);
    assert_eq!(screen.selected_text().as_deref(), Some("alpha"));
    screen.start_selection(1, 2, Side::Left, SelectionType::Lines);
    let line = screen.selected_text().unwrap();
    assert!(line.contains("gamma"), "line select must cover the row: {line:?}");
    assert!(!line.contains("alpha"), "line select must not leak rows: {line:?}");
}

#[test]
fn terminal_screen_scroll_to_clamps_targets() {
    let mut screen = TerminalScreen::new(8, 2, 10);
    let _events = screen.process(b"l0\r\nl1\r\nl2\r\nl3\r\nl4");
    assert_eq!(screen.grid().display_offset(), 0);
    let _events = screen.scroll_to(Scroll::PageUp);
    assert_eq!(screen.grid().display_offset(), 2);
    let _events = screen.scroll_to(Scroll::PageUp);
    assert_eq!(screen.grid().display_offset(), 3);
    let _events = screen.scroll_to(Scroll::PageDown);
    assert_eq!(screen.grid().display_offset(), 1);
    let _events = screen.scroll_to(Scroll::Top);
    assert_eq!(screen.grid().display_offset(), 3);
    let _events = screen.scroll_to(Scroll::Bottom);
    assert_eq!(screen.grid().display_offset(), 0);
}

#[test]
fn the_cursor_is_drawn_only_while_the_grid_has_focus() {
    let mut screen = TerminalScreen::new(4, 1, 0);
    let palette = List::from(&Colors::default());
    let inverted = |screen: &TerminalScreen| screen.display_rows(&palette)[0].iter().any(|run| !run.default_bg);
    assert!(inverted(&screen));
    let revision = screen.revision();
    screen.set_cursor_shown(false);
    assert!(!inverted(&screen));
    assert_ne!(screen.revision(), revision, "a cached projection must not survive the change");
    let revision = screen.revision();
    screen.set_cursor_shown(false);
    assert_eq!(screen.revision(), revision, "no change, no new projection");
}

/// macOS stores many accented file names decomposed, and emoji carry joiners.
#[test]
fn combining_marks_are_drawn_with_their_base() {
    let mut screen = TerminalScreen::new(12, 1, 10);
    let palette = List::from(&Colors::default());
    let _events = screen.process("tie\u{302}\u{301}ng".as_bytes());
    let rows = screen.display_rows(&palette);
    let text: String = rows[0].iter().map(|run| run.text.as_str()).collect();
    assert!(text.starts_with("tie\u{302}\u{301}ng"), "{text:?}");
}

/// Runs are sized by their columns, so these must add up whatever is drawn.
#[test]
fn a_wide_glyph_has_its_own_two_column_run() {
    let mut screen = TerminalScreen::new(8, 1, 10);
    screen.set_cursor_shown(false);
    let palette = List::from(&Colors::default());
    let _events = screen.process("ab界界x".as_bytes());
    let rows = screen.display_rows(&palette);
    let runs: Vec<_> = rows[0].iter().map(|run| (run.text.as_str(), run.columns)).collect();
    assert_eq!(runs, [("ab", 2), ("界", 2), ("界", 2), ("x ", 2)]);
}
