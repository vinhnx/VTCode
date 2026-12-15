#![expect(
    clippy::let_underscore_must_use,
    reason = "ANSI output cleanup intentionally ignores the best-effort flush result."
)]

//! Shared ANSI escape sequence constants and small builders for VT Code.
//!
//! See `docs/reference/ansi-in-vtcode.md` for the cross-crate integration map.

use std::io::{IsTerminal, Write};
use std::sync::LazyLock;

use crate::utils::parse_bool_env_value;

/// Env override that forces the HITL bell on or off.
const BELL_ENV: &str = "VTCODE_HITL_BELL";

/// Env override that selects the HITL notification mode.
const NOTIFY_ENV: &str = "VTCODE_HITL_NOTIFY";

/// Escape character as a raw byte (ESC = 0x1B = 27)
pub const ESC_BYTE: u8 = 0x1b;

/// Escape character as a `char`
pub const ESC_CHAR: char = '\x1b';

/// Control Sequence Introducer (CSI = ESC[)
pub const CSI: &str = "\x1b[";

/// Operating System Command (OSC = ESC])
pub const OSC: &str = "\x1b]";

/// String Terminator (ST = ESC \)
pub const ST: &str = "\x1b\\";

/// Bell character as a raw byte (BEL = 0x07)
pub(crate) const BEL_BYTE: u8 = 0x07;

/// Bell character as a string slice
const BEL: &str = "\x07";

/// Notification preference (rich OSC vs bell-only)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitlNotifyMode {
    Off,
    Bell,
    Rich,
}

/// Terminal-specific notification capabilities
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalNotifyKind {
    BellOnly,
    Osc9,
    Osc777,
}

/// Explicit terminal notification transport override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyMethodOverride {
    Auto,
    Bell,
    Osc9,
}

static DETECTED_NOTIFY_KIND: LazyLock<TerminalNotifyKind> = LazyLock::new(detect_terminal_notify_kind);

/// Determine whether the bell should play, honoring an env override.
///
/// The override is read through the canonical tri-state boolean helper
/// (`0|false|no|off` disable, `1|true|yes|on` enable, anything else keeps
/// `default_enabled`), so `VTCODE_HITL_BELL=no` no longer counts as enabled.
#[inline]
fn is_bell_enabled(default_enabled: bool) -> bool {
    crate::utils::parse_env_bool(BELL_ENV, default_enabled)
}

#[inline]
fn emit_bell() {
    print!("{BEL}");
    let _ = std::io::stdout().flush();
}

#[inline]
pub fn notify_attention(default_enabled: bool, message: Option<&str>) {
    notify_attention_with_mode(default_enabled, message, NotifyMethodOverride::Auto);
}

#[inline]
pub fn notify_attention_with_mode(default_enabled: bool, message: Option<&str>, method: NotifyMethodOverride) {
    if !is_bell_enabled(default_enabled) {
        return;
    }

    if !std::io::stdout().is_terminal() {
        return;
    }

    let mode = hitl_notify_mode(default_enabled);
    if matches!(mode, HitlNotifyMode::Off) {
        return;
    }

    if matches!(mode, HitlNotifyMode::Rich) {
        let notify_kind = match method {
            NotifyMethodOverride::Auto => *DETECTED_NOTIFY_KIND,
            NotifyMethodOverride::Bell => TerminalNotifyKind::BellOnly,
            NotifyMethodOverride::Osc9 => TerminalNotifyKind::Osc9,
        };
        match notify_kind {
            TerminalNotifyKind::Osc9 => send_osc9_notification(message),
            TerminalNotifyKind::Osc777 => send_osc777_notification(message),
            TerminalNotifyKind::BellOnly => {} // No-op
        }
    }

    emit_bell();
}

fn hitl_notify_mode(default_enabled: bool) -> HitlNotifyMode {
    if let Ok(raw) = std::env::var(NOTIFY_ENV) {
        let v = raw.trim().to_ascii_lowercase();
        return match v.as_str() {
            "bell" => HitlNotifyMode::Bell,
            "rich" | "osc" | "notify" => HitlNotifyMode::Rich,
            // Canonical falsy values (including `no`) switch notifications off;
            // unknown values keep the lenient bell fallback.
            _ if parse_bool_env_value(&v) == Some(false) => HitlNotifyMode::Off,
            _ => HitlNotifyMode::Bell,
        };
    }

    if default_enabled {
        HitlNotifyMode::Rich
    } else {
        HitlNotifyMode::Off
    }
}

fn detect_terminal_notify_kind() -> TerminalNotifyKind {
    if let Ok(explicit_kind) = std::env::var("VTCODE_NOTIFY_KIND") {
        let explicit = explicit_kind.trim().to_ascii_lowercase();
        return match explicit.as_str() {
            "osc9" => TerminalNotifyKind::Osc9,
            "osc777" => TerminalNotifyKind::Osc777,
            "bell" | "off" => TerminalNotifyKind::BellOnly,
            _ => TerminalNotifyKind::BellOnly,
        };
    }

    let term = std::env::var("TERM").unwrap_or_default().to_ascii_lowercase();
    let term_program = std::env::var("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();
    let has_kitty = std::env::var("KITTY_WINDOW_ID").is_ok();
    let has_iterm = std::env::var("ITERM_SESSION_ID").is_ok();
    let has_wezterm = std::env::var("WEZTERM_PANE").is_ok();
    let has_vte = std::env::var("VTE_VERSION").is_ok();

    detect_terminal_notify_kind_from(&term, &term_program, has_kitty, has_iterm, has_wezterm, has_vte)
}

fn send_osc777_notification(message: Option<&str>) {
    let body = sanitize_notification_text(message.unwrap_or("Human approval required"));
    let title = sanitize_notification_text("VT Code");
    let payload = build_osc777_payload(&title, &body);
    print!("{payload}{BEL}");
    let _ = std::io::stdout().flush();
}

fn send_osc9_notification(message: Option<&str>) {
    let body = sanitize_notification_text(message.unwrap_or("Human approval required"));
    let payload = build_osc9_payload(&body);
    print!("{payload}{BEL}");
    let _ = std::io::stdout().flush();
}

fn sanitize_notification_text(raw: &str) -> String {
    const MAX_LEN: usize = 200;
    let cleaned = raw.chars().filter(|c| *c >= ' ' && *c != '\u{007f}').collect::<String>();
    let cleaned = crate::formatting::truncate_byte_budget(&cleaned, MAX_LEN, "");
    cleaned.replace(';', ":")
}

fn detect_terminal_notify_kind_from(
    term: &str,
    term_program: &str,
    has_kitty: bool,
    has_iterm: bool,
    has_wezterm: bool,
    has_vte: bool,
) -> TerminalNotifyKind {
    if term.contains("kitty") || has_kitty {
        return TerminalNotifyKind::Osc777;
    }

    // Ghostty doesn't officially support OSC 9 or OSC 777 notifications
    // Use bell-only to avoid "unknown error" messages
    if term_program.contains("ghostty") {
        return TerminalNotifyKind::BellOnly;
    }

    if term_program.contains("iterm")
        || term_program.contains("wezterm")
        || term_program.contains("warp")
        || term_program.contains("apple_terminal")
        || has_iterm
        || has_wezterm
    {
        return TerminalNotifyKind::Osc9;
    }

    if has_vte {
        return TerminalNotifyKind::Osc777;
    }

    TerminalNotifyKind::BellOnly
}

fn build_osc777_payload(title: &str, body: &str) -> String {
    format!("{OSC}777;notify;{title};{body}")
}

fn build_osc9_payload(body: &str) -> String {
    format!("{OSC}9;{body}")
}

#[cfg(test)]
mod redraw_tests {
    use super::*;

    #[test]
    fn terminal_mapping_is_deterministic() {
        assert_eq!(
            detect_terminal_notify_kind_from("xterm-kitty", "", false, false, false, false),
            TerminalNotifyKind::Osc777
        );
        // Ghostty doesn't support OSC 9/777, use bell-only to avoid "unknown error"
        assert_eq!(
            detect_terminal_notify_kind_from("xterm-ghostty", "ghostty", false, false, false, false),
            TerminalNotifyKind::BellOnly
        );
        assert_eq!(
            detect_terminal_notify_kind_from("xterm-256color", "wezterm", false, false, false, false),
            TerminalNotifyKind::Osc9
        );
        assert_eq!(
            detect_terminal_notify_kind_from("xterm-256color", "", false, false, false, true),
            TerminalNotifyKind::Osc777
        );
        assert_eq!(
            detect_terminal_notify_kind_from("xterm-256color", "", false, false, false, false),
            TerminalNotifyKind::BellOnly
        );
    }

    #[test]
    fn osc_payload_format_is_stable() {
        assert_eq!(build_osc9_payload("done"), format!("{OSC}9;done"));
        assert_eq!(build_osc777_payload("VT Code", "finished"), format!("{OSC}777;notify;VT Code;finished"));
    }

    #[test]
    fn notification_sanitization_does_not_split_utf8() {
        let raw = format!("{}界", "a".repeat(199));

        assert_eq!(sanitize_notification_text(&raw), "a".repeat(199));
    }
}

// === Reset ===
pub const RESET: &str = "\x1b[0m";

// === Device Status / Attributes ===
/// Primary Device Attributes (DA1) — request
pub const DEVICE_ATTRIBUTES_REQUEST: &str = "\x1b[c";
/// Contour VT extension — query the terminal's color-scheme mode (`CSI ? 996 n`).
/// Supported terminals answer with a color-scheme report ([`COLOR_SCHEME_REPORT_PREFIX`]).
pub const COLOR_SCHEME_MODE_REQUEST: &str = "\x1b[?996n";
/// Contour VT extension — color-scheme report (`CSI ? 997 ; Ps n`), where
/// `Ps` 1 means dark mode and `Ps` 2 means light mode.
pub const COLOR_SCHEME_REPORT_PREFIX: &str = "\x1b[?997;";
/// Contour VT extension — enable unsolicited color-scheme reports
/// (`CSI ? 2031 h`); the terminal then emits [`COLOR_SCHEME_REPORT_PREFIX`]
/// DSRs whenever its palette changes.
pub const COLOR_SCHEME_REPORTS_ENABLE: &str = "\x1b[?2031h";
/// Contour VT extension — disable unsolicited color-scheme reports (`CSI ? 2031 l`).
pub const COLOR_SCHEME_REPORTS_DISABLE: &str = "\x1b[?2031l";
/// Terminal visibility report (`CSI ? 999 ; Ps n`), where `Ps` 1 means the
/// view may be observed and `Ps` 2 means it is not visible. Consumers treat
/// every other value as visible (fail-visible).
pub const VISIBILITY_REPORT_PREFIX: &str = "\x1b[?999;";
/// Terminal visibility reports — enable unsolicited visibility reports
/// (`CSI ? 2033 h`); the terminal then emits [`VISIBILITY_REPORT_PREFIX`]
/// DSRs whenever the effective visibility state changes.
pub const VISIBILITY_REPORTS_ENABLE: &str = "\x1b[?2033h";
/// Terminal visibility reports — disable unsolicited visibility reports (`CSI ? 2033 l`).
pub const VISIBILITY_REPORTS_DISABLE: &str = "\x1b[?2033l";

// === OSC Sequences (Operating System Commands) ===
/// Set window title — OSC 2 ; Pt BEL
pub const OSC_SET_TITLE_PREFIX: &str = "\x1b]2;";
/// Set icon name — OSC 1 ; Pt BEL
pub const OSC_SET_ICON_PREFIX: &str = "\x1b]1;";
/// Hyperlink — OSC 8
const OSC_HYPERLINK_PREFIX: &str = "\x1b]8;";

// === Helper Functions ===

/// Build a portable in-place redraw prefix (`CR` + `EL2`).
///
/// This is the common CLI pattern for one-line progress updates.
pub const REDRAW_LINE_PREFIX: &str = "\r\x1b[2K";

#[inline]
pub fn redraw_line_prefix() -> &'static str {
    REDRAW_LINE_PREFIX
}

/// Format a one-line in-place update payload.
///
/// Equivalent to: `\\r\\x1b[2K{content}`.
#[inline]
pub fn format_redraw_line(content: &str) -> String {
    format!("{}{}", redraw_line_prefix(), content)
}

#[inline]
#[must_use]
pub fn starts_with_ansi(text: &str) -> bool {
    text.starts_with(ESC_CHAR)
}

#[inline]
#[must_use]
pub fn display_width(text: &str) -> usize {
    crate::preview::display_width(&crate::ansi::strip_ansi(text))
}

pub fn truncate_to_width(text: &str, max_width: usize, ellipsis: &str) -> String {
    let stripped = crate::ansi::strip_ansi(text);
    if crate::preview::display_width(&stripped) <= max_width {
        return text.to_string();
    }

    let truncated_plain = crate::preview::truncate_with_ellipsis(&stripped, max_width, ellipsis);

    if starts_with_ansi(text) {
        let mut ansi_prefix = String::new();
        for ch in text.chars() {
            ansi_prefix.push(ch);
            if ch == '\x1b' {
                continue;
            }
            if ch.is_alphabetic() && ansi_prefix.contains('\x1b') {
                break;
            }
        }
        format!("{ansi_prefix}{truncated_plain}{RESET}")
    } else {
        truncated_plain
    }
}

/// Build an OSC sequence to set the terminal window title
#[inline]
pub fn set_window_title(title: &str) -> String {
    format!("{OSC_SET_TITLE_PREFIX}{title}{BEL}")
}

/// Build an OSC sequence to set the terminal icon name.
///
/// This is the text label terminals show in taskbars, docks, and tab
/// overviews (for example iTerm2, Windows Terminal, Kitty, Ghostty, and
/// WezTerm). It pairs with [`set_window_title`]: emulators that keep icon
/// and title separate honor `OSC 1`, while `OSC 0` aliases both.
#[inline]
pub fn set_icon_name(name: &str) -> String {
    format!("{OSC_SET_ICON_PREFIX}{name}{BEL}")
}

/// Build combined icon (`OSC 1`) plus title (`OSC 2`) sequences.
///
/// Emitting both explicitly keeps the built-in profile/tab icon label in
/// sync on emulators that distinguish icon from title, instead of relying
/// on every emulator aliasing `OSC 0` the same way.
#[inline]
pub fn set_terminal_title_and_icon(title: &str) -> String {
    format!("{}{}", set_icon_name(title), set_window_title(title))
}

/// Build an iTerm2 proprietary sequence that switches the current session
/// to a named profile (`OSC 1337 ; SetProfile=`).
///
/// This is iTerm2-only: other terminals ignore the proprietary `1337`
/// sequence. It is the only programmatic way to change the graphical tab
/// icon, which iTerm2 takes from the session profile (no escape sequence
/// can set profile artwork directly).
#[inline]
pub fn set_iterm2_profile(profile_name: &str) -> String {
    format!("{OSC}1337;SetProfile={profile_name}{BEL}")
}

/// Build an OSC 8 hyperlink open sequence
#[inline]
pub fn hyperlink_open(url: &str) -> String {
    format!("{OSC_HYPERLINK_PREFIX};{url}{ST}")
}

/// Build an OSC 8 hyperlink close sequence
#[inline]
pub fn hyperlink_close() -> String {
    format!("{OSC_HYPERLINK_PREFIX};{ST}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraw_prefix_matches_cli_pattern() {
        assert_eq!(redraw_line_prefix(), "\r\x1b[2K");
    }

    #[test]
    fn redraw_line_formats_expected_sequence() {
        assert_eq!(format_redraw_line("Done"), "\r\x1b[2KDone");
    }

    #[test]
    fn icon_and_title_payloads_use_distinct_osc_codes() {
        assert_eq!(set_icon_name("VT"), "\x1b]1;VT\x07");
        assert_eq!(set_window_title("Code"), "\x1b]2;Code\x07");
    }

    #[test]
    fn terminal_title_and_icon_emits_both_sequences_in_order() {
        let combined = set_terminal_title_and_icon("demo-project");
        assert_eq!(combined, "\x1b]1;demo-project\x07\x1b]2;demo-project\x07");

        let cleared = set_terminal_title_and_icon("");
        assert_eq!(cleared, "\x1b]1;\x07\x1b]2;\x07");
    }

    #[test]
    fn iterm2_profile_switch_uses_proprietary_sequence() {
        assert_eq!(set_iterm2_profile("VT Code"), "\x1b]1337;SetProfile=VT Code\x07");
        assert_eq!(set_iterm2_profile("Default"), "\x1b]1337;SetProfile=Default\x07");
    }

    #[test]
    fn width_helpers_measure_cells_not_bytes_and_ignore_ansi() {
        assert_eq!(display_width("\x1b[1m日本\x1b[0m"), 4);
        // Two chars (4 bytes) fit a 3-cell budget; bytes would have truncated them.
        assert_eq!(truncate_to_width("éé", 3, "…"), "éé");
        assert_eq!(truncate_to_width("日本語", 5, "…"), "日本…");
        assert_eq!(truncate_to_width("\x1b[1mabcdef\x1b[0m", 4, "…"), format!("\x1b[1mabc…{RESET}"));
    }

    #[test]
    fn bell_override_uses_the_canonical_boolean_set() {
        let guard = crate::env_lock::lock();
        let previous = std::env::var_os(BELL_ENV);

        for value in ["0", "false", "no", "NO", " off "] {
            guard.set_var(BELL_ENV, value);
            assert!(!is_bell_enabled(true), "{value:?} should disable the bell");
        }

        for value in ["1", "true", "yes", "on"] {
            guard.set_var(BELL_ENV, value);
            assert!(is_bell_enabled(false), "{value:?} should enable the bell");
        }

        // Unknown values behave like an unset variable and keep the caller default.
        for value in ["debug", "maybe"] {
            guard.set_var(BELL_ENV, value);
            assert!(is_bell_enabled(true), "{value:?} should keep the default on");
            assert!(!is_bell_enabled(false), "{value:?} should keep the default off");
        }

        guard.remove_var(BELL_ENV);
        assert!(is_bell_enabled(true));
        assert!(!is_bell_enabled(false));

        guard.restore_var(BELL_ENV, previous);
    }

    #[test]
    fn notify_mode_override_honors_canonical_falsy_values() {
        let guard = crate::env_lock::lock();
        let previous = std::env::var_os(NOTIFY_ENV);

        for value in ["off", "0", "false", "no", "NO"] {
            guard.set_var(NOTIFY_ENV, value);
            assert_eq!(hitl_notify_mode(true), HitlNotifyMode::Off, "{value:?} should disable notifications");
        }

        guard.set_var(NOTIFY_ENV, "bell");
        assert_eq!(hitl_notify_mode(true), HitlNotifyMode::Bell);

        for value in ["rich", "osc", "notify"] {
            guard.set_var(NOTIFY_ENV, value);
            assert_eq!(hitl_notify_mode(false), HitlNotifyMode::Rich, "{value:?} should request rich notifications");
        }

        guard.remove_var(NOTIFY_ENV);
        assert_eq!(hitl_notify_mode(true), HitlNotifyMode::Rich);
        assert_eq!(hitl_notify_mode(false), HitlNotifyMode::Off);

        guard.restore_var(NOTIFY_ENV, previous);
    }
}
