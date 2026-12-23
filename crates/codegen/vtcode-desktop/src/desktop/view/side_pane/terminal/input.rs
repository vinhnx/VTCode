//! Terminal input translation: keystrokes to PTY bytes, the few chords the grid
//! keeps for itself, wheel deltas, and copy guards.

use crate::desktop::strings::key;

/// Wheel pixels to whole history lines. Sign follows GPUI lists
/// (`scroll_top - delta.y`): wheel-up is positive `delta.y`, which is also
/// Rio's `Delta` direction into history, so no flip is needed. Returns the
/// whole lines plus the kept fractional remainder.
pub(super) fn wheel_line_delta(delta: &gpui_kit::ScrollDelta, row_height: f32, remainder: f32) -> (i32, f32) {
    let dy_px = match delta {
        gpui_kit::ScrollDelta::Pixels(point) => f32::from(point.y),
        gpui_kit::ScrollDelta::Lines(point) => point.y * row_height,
    };
    if !dy_px.is_finite() || !remainder.is_finite() || row_height <= 0.0 {
        return (0, 0.0);
    }
    let total = (remainder + dy_px / row_height).clamp(-10_000.0, 10_000.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped integral -10000..=10000; conversion is exact"
    )]
    let lines = total.trunc() as i32;
    (lines, total - lines as f32)
}

/// Shifted navigation scrolls history instead of reaching the shell.
pub(super) fn scroll_target(keystroke: &gpui_kit::Keystroke) -> Option<rio_vt::crosswords::grid::Scroll> {
    use rio_vt::crosswords::grid::Scroll;
    let modifiers = &keystroke.modifiers;
    if !modifiers.shift || modifiers.platform || modifiers.control || modifiers.alt {
        return None;
    }
    match keystroke.key.as_str() {
        key::PAGE_UP => Some(Scroll::PageUp),
        key::PAGE_DOWN => Some(Scroll::PageDown),
        key::HOME => Some(Scroll::Top),
        key::END => Some(Scroll::Bottom),
        _ => None,
    }
}

/// `cmd` with one key and nothing else, so `cmd-shift-a` stays an app shortcut.
fn is_plain_command(keystroke: &gpui_kit::Keystroke, key: &str) -> bool {
    let modifiers = &keystroke.modifiers;
    modifiers.platform && !modifiers.control && !modifiers.alt && !modifiers.shift && keystroke.key == key
}

pub(super) fn is_copy(keystroke: &gpui_kit::Keystroke) -> bool {
    is_plain_command(keystroke, key::C)
}

pub(super) fn is_select_all(keystroke: &gpui_kit::Keystroke) -> bool {
    is_plain_command(keystroke, key::A)
}

pub(super) fn is_paste(keystroke: &gpui_kit::Keystroke) -> bool {
    is_plain_command(keystroke, key::V)
}

/// Clipboard-bound selection text: blank selections never clobber the clipboard.
pub(super) fn copyable_text(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty())
}

/// Translate one keystroke to terminal input bytes, or `None` for a key the
/// shell has no byte for. Paste is handled by the caller, which owns the
/// clipboard.
pub(super) fn key_bytes(keystroke: &gpui_kit::Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let modifiers = &keystroke.modifiers;
    if modifiers.platform {
        return None;
    }
    // xterm's modifier parameter; 1 means none and is left out.
    let held = 1 + u8::from(modifiers.shift) + 2 * u8::from(modifiers.alt) + 4 * u8::from(modifiers.control);
    let only_alt = held == 3;
    let bytes = match keystroke.key.as_str() {
        key::ENTER if modifiers.alt => b"\x1b\r".to_vec(),
        key::ENTER => b"\r".to_vec(),
        key::BACKSPACE if modifiers.control => vec![0x08],
        key::BACKSPACE if modifiers.alt => vec![0x1b, 0x7f],
        key::BACKSPACE => vec![0x7f],
        key::TAB if modifiers.shift => b"\x1b[Z".to_vec(),
        key::TAB => b"\t".to_vec(),
        key::ESCAPE => b"\x1b".to_vec(),
        // Word motion, as macOS terminals send it: shells bind these and not
        // the xterm form.
        key::LEFT if only_alt => b"\x1bb".to_vec(),
        key::RIGHT if only_alt => b"\x1bf".to_vec(),
        key::UP => letter_key(b'A', held, app_cursor),
        key::DOWN => letter_key(b'B', held, app_cursor),
        key::RIGHT => letter_key(b'C', held, app_cursor),
        key::LEFT => letter_key(b'D', held, app_cursor),
        key::HOME => letter_key(b'H', held, app_cursor),
        key::END => letter_key(b'F', held, app_cursor),
        key::DELETE => numbered_key(3, held),
        key::PAGE_UP => numbered_key(5, held),
        key::PAGE_DOWN => numbered_key(6, held),
        "f1" => letter_key(b'P', held, true),
        "f2" => letter_key(b'Q', held, true),
        "f3" => letter_key(b'R', held, true),
        "f4" => letter_key(b'S', held, true),
        "f5" => numbered_key(15, held),
        "f6" => numbered_key(17, held),
        "f7" => numbered_key(18, held),
        "f8" => numbered_key(19, held),
        "f9" => numbered_key(20, held),
        "f10" => numbered_key(21, held),
        "f11" => numbered_key(23, held),
        "f12" => numbered_key(24, held),
        name if modifiers.control => {
            let mut bytes = if modifiers.alt { vec![0x1b] } else { Vec::new() };
            bytes.push(control_byte(name)?);
            bytes
        }
        key::SPACE => b" ".to_vec(),
        name => {
            if let Some(text) = keystroke.key_char.as_deref().filter(|text| !text.is_empty()) {
                return Some(text.as_bytes().to_vec());
            }
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(single), None) => single.to_string().into_bytes(),
                _ => return None,
            }
        }
    };
    Some(bytes)
}

/// Arrow for the wheel in full-screen programs.
pub(super) fn cursor_bytes(app_cursor: bool, final_byte: u8) -> Vec<u8> {
    letter_key(final_byte, 1, app_cursor)
}

/// Keys that end in a letter: `ESC O x` or `ESC [ x` bare, `ESC [ 1 ; m x`
/// with modifiers.
fn letter_key(final_byte: u8, held: u8, application: bool) -> Vec<u8> {
    if held > 1 {
        return format!("\x1b[1;{held}{}", char::from(final_byte)).into_bytes();
    }
    vec![0x1b, if application { b'O' } else { b'[' }, final_byte]
}

/// Keys that end in `~`: `ESC [ n ~`, or `ESC [ n ; m ~` with modifiers.
fn numbered_key(number: u8, held: u8) -> Vec<u8> {
    if held > 1 {
        format!("\x1b[{number};{held}~").into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    }
}

/// Control code for the keys that have one. No guess for the rest: a wrong
/// control code can kill the foreground job.
fn control_byte(key: &str) -> Option<u8> {
    let key = if key == key::SPACE { " " } else { key };
    let mut chars = key.chars();
    let key = chars.next().filter(|_| chars.next().is_none())?;
    match key {
        '?' => Some(0x7f),
        '/' => Some(0x1f),
        'a'..='z' | 'A'..='Z' | ' ' | '@' | '[' | '\\' | ']' | '^' | '_' => u8::try_from(key as u32 & 0x1f).ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translated(chord: &'static str, app_cursor: bool) -> Option<Vec<u8>> {
        let keystroke = gpui_kit::Keystroke::parse(chord).unwrap().with_simulated_ime();
        key_bytes(&keystroke, app_cursor)
    }

    #[test]
    fn terminal_keys_translate_printables_edits_and_arrows() {
        assert_eq!(translated("a", false).unwrap(), b"a");
        assert_eq!(translated("shift-a", false).unwrap(), b"A");
        assert_eq!(translated("space", false).unwrap(), b" ");
        assert_eq!(translated("enter", false).unwrap(), b"\r");
        assert_eq!(translated("backspace", false).unwrap(), [0x7f]);
        assert_eq!(translated("delete", false).unwrap(), b"\x1b[3~");
        assert_eq!(translated("tab", false).unwrap(), b"\t");
        assert_eq!(translated("escape", false).unwrap(), b"\x1b");
        assert_eq!(translated("left", false).unwrap(), b"\x1b[D");
        assert_eq!(translated("left", true).unwrap(), b"\x1bOD");
        assert_eq!(translated("up", true).unwrap(), b"\x1bOA");
        assert_eq!(translated("home", false).unwrap(), b"\x1b[H");
        assert_eq!(translated("end", false).unwrap(), b"\x1b[F");
        assert_eq!(translated("pageup", false).unwrap(), b"\x1b[5~");
        assert_eq!(translated("pagedown", false).unwrap(), b"\x1b[6~");
        assert_eq!(translated("f1", false).unwrap(), b"\x1bOP");
        assert_eq!(translated("f5", false).unwrap(), b"\x1b[15~");
        assert_eq!(translated("f12", false).unwrap(), b"\x1b[24~");
    }

    #[test]
    fn terminal_keys_translate_control_codes_and_reserve_the_rest() {
        assert_eq!(translated("ctrl-a", false).unwrap(), [0x01]);
        assert_eq!(translated("ctrl-c", false).unwrap(), [0x03]);
        assert_eq!(translated("ctrl-h", false).unwrap(), [0x08]);
        assert_eq!(translated("ctrl-m", false).unwrap(), [0x0d]);
        assert_eq!(translated("ctrl-space", false).unwrap(), [0x00]);
        assert_eq!(translated("ctrl-shift-a", false).unwrap(), [0x01]);
        assert_eq!(translated("ctrl-?", false).unwrap(), [0x7f]);
        assert_eq!(translated("ctrl-2", false), None);
        assert_eq!(translated("ctrl-/", false).unwrap(), [0x1f]);
        assert_eq!(translated("ctrl-alt-c", false).unwrap(), [0x1b, 0x03]);
        assert_eq!(translated("cmd-v", false), None);
        assert_eq!(translated("cmd-c", false), None);
        assert_eq!(translated("cmd-a", false), None);
    }

    #[test]
    fn modifiers_reach_the_shell_on_navigation_keys() {
        for (chord, bytes) in [
            ("shift-tab", "\x1b[Z"),
            ("alt-left", "\x1bb"),
            ("alt-right", "\x1bf"),
            ("ctrl-left", "\x1b[1;5D"),
            ("shift-up", "\x1b[1;2A"),
            ("ctrl-shift-end", "\x1b[1;6F"),
            ("ctrl-delete", "\x1b[3;5~"),
            ("alt-backspace", "\x1b\x7f"),
            ("shift-f5", "\x1b[15;2~"),
            ("ctrl-f1", "\x1b[1;5P"),
        ] {
            assert_eq!(translated(chord, true).unwrap(), bytes.as_bytes(), "{chord}");
        }
        assert_eq!(translated("home", true).unwrap(), b"\x1bOH");
        assert_eq!(translated("end", true).unwrap(), b"\x1bOF");
    }

    #[test]
    fn clipboard_chords_leave_shifted_variants_to_the_app() {
        let parse = |chord: &'static str| gpui_kit::Keystroke::parse(chord).unwrap();
        assert!(is_copy(&parse("cmd-c")) && is_paste(&parse("cmd-v")) && is_select_all(&parse("cmd-a")));
        assert!(!is_copy(&parse("cmd-shift-c")));
        assert!(!is_paste(&parse("cmd-shift-v")));
        assert!(!is_select_all(&parse("cmd-shift-a")), "cmd-shift-a adds context");
    }

    #[test]
    fn terminal_copy_skips_blank_text() {
        assert_eq!(copyable_text(None), None);
        assert_eq!(copyable_text(Some(String::new())), None);
        assert_eq!(copyable_text(Some("  \n  ".into())), None);
        assert_eq!(copyable_text(Some("x".into())), Some("x".into()));
    }

    #[test]
    fn terminal_scroll_chords_need_plain_shift() {
        use rio_vt::crosswords::grid::Scroll;
        let target =
            |chord: &'static str| scroll_target(&gpui_kit::Keystroke::parse(chord).unwrap().with_simulated_ime());
        assert!(matches!(target("shift-pageup"), Some(Scroll::PageUp)));
        assert!(matches!(target("shift-pagedown"), Some(Scroll::PageDown)));
        assert!(matches!(target("shift-home"), Some(Scroll::Top)));
        assert!(matches!(target("shift-end"), Some(Scroll::Bottom)));
        assert!(target("pageup").is_none());
        assert!(target("cmd-shift-pageup").is_none());
        assert!(target("shift-a").is_none());
    }

    #[test]
    fn terminal_wheel_delta_accumulates_fractional_rows() {
        use gpui_kit::{ScrollDelta, point, px};
        // Wheel-up is positive delta.y and scrolls into history (positive lines).
        let pixels = |dy: f32| ScrollDelta::Pixels(point(px(0.), px(dy)));
        assert_eq!(wheel_line_delta(&pixels(42.), 21.0, 0.0), (2, 0.0));
        assert_eq!(wheel_line_delta(&pixels(-21.), 21.0, 0.0), (-1, 0.0));
        // Sub-line events accumulate instead of dying: 0.4 + 0.4 + 0.4 rows.
        let (lines, rem) = wheel_line_delta(&pixels(8.4), 21.0, 0.0);
        assert_eq!(lines, 0);
        assert!((rem - 0.4).abs() < 0.001);
        let (lines, rem) = wheel_line_delta(&pixels(8.4), 21.0, rem);
        assert_eq!(lines, 0);
        let (lines, rem) = wheel_line_delta(&pixels(8.4), 21.0, rem);
        assert_eq!(lines, 1);
        assert!(rem < 0.21 && rem > 0.19);
        // Inexact line deltas scale by the terminal row height, not the UI's.
        assert_eq!(wheel_line_delta(&ScrollDelta::Lines(point(0.0, 3.0)), 21.0, 0.0), (3, 0.0));
        // Poison in, zero out: no NaN remainder, no jump.
        assert_eq!(wheel_line_delta(&pixels(f32::NAN), 21.0, 0.0), (0, 0.0));
        assert_eq!(wheel_line_delta(&pixels(42.), 21.0, f32::INFINITY), (0, 0.0));
        assert_eq!(wheel_line_delta(&pixels(42.), 0.0, 0.0), (0, 0.0));
    }
}
