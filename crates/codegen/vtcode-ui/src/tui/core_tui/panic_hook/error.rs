use std::io::Write as _;

use anstyle::{AnsiColor, Effects, Style};
use vtcode_commons::color_policy::{ColorOutputPolicySource, current_color_output_policy};
use vtcode_commons::tty::TtyExt;

use super::restore::restore_tui;
use super::state::{self};

/// The one shape for a fatal error: an `Error:` prefix, then the message and
/// its cause chain in the terminal's own text color so long details stay
/// readable. Only the prefix is styled, and only when `color` is set; secrets
/// are redacted before any styling.
fn format_error_report(error: &anyhow::Error, color: bool) -> String {
    let text = vtcode_commons::diagnostics::startup_text(format_args!("Error: {error:?}"));
    match text.strip_prefix("Error:") {
        Some(message) if color => {
            let style = Style::new().fg_color(Some(AnsiColor::Red.into())).effects(Effects::BOLD);
            format!("{style}Error:{style:#}{message}")
        }
        _ => text,
    }
}

/// Whether stderr may carry color: an explicit `--color always` wins, a
/// disabled policy always loses, and otherwise stderr must be a terminal.
fn stderr_color_enabled() -> bool {
    let policy = current_color_output_policy();
    policy.enabled && (policy.source == ColorOutputPolicySource::CliColorAlways || std::io::stderr().supports_color())
}

/// Print an application error using color-eyre when enabled, otherwise fallback formatting.
pub fn print_error_report(error: anyhow::Error) {
    let _ = restore_tui();

    if cfg!(debug_assertions) && state::is_color_eyre_enabled() {
        state::maybe_prepare_color_eyre_hooks();
        let report = color_eyre::eyre::eyre!("{error:#}");
        vtcode_commons::diagnostics::stderr(format_args!("{report:?}"));
        return;
    }

    // The process is exiting; a closed stderr leaves nothing to report to.
    let _ = writeln!(std::io::stderr(), "{}", format_error_report(&error, stderr_color_enabled()));
}

/// A guard struct that automatically registers and unregisters TUI state
/// with the panic hook system.
///
/// This ensures that terminal restoration only happens when the TUI was actually active.
pub struct TuiPanicGuard;

impl TuiPanicGuard {
    pub(crate) fn new() -> Self {
        state::mark_tui_initialized();
        Self
    }
}

impl Default for TuiPanicGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TuiPanicGuard {
    fn drop(&mut self) {
        state::mark_tui_deinitialized();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_error_reports_keep_the_cause_chain_without_escapes() {
        let error = anyhow::anyhow!("connection \u{1b}[2mrefused\u{1b}[0m").context("failed to load the model list");
        let report = format_error_report(&error, false);
        assert!(report.starts_with("Error: failed to load the model list"), "{report}");
        assert!(report.contains("connection refused"), "{report}");
        assert!(!report.contains('\u{1b}'), "{report:?}");
    }

    #[test]
    fn colored_error_reports_style_only_the_prefix() {
        let report = format_error_report(&anyhow::anyhow!("no such file"), true);
        let (prefix, message) = report.split_once(' ').expect("prefix and message");
        assert_eq!(vtcode_commons::ansi::strip_ansi(prefix), "Error:");
        assert!(prefix.contains('\u{1b}'), "{report:?}");
        assert!(message.starts_with("no such file"), "{report:?}");
        assert!(!message.contains('\u{1b}'), "{report:?}");
    }

    #[test]
    fn test_panic_guard_initialization() {
        state::TUI_INITIALIZED.store(false, std::sync::atomic::Ordering::SeqCst);

        {
            let _guard = TuiPanicGuard::new();
            assert!(state::TUI_INITIALIZED.load(std::sync::atomic::Ordering::SeqCst));
        }

        assert!(!state::TUI_INITIALIZED.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn test_guard_lifecycle() {
        state::TUI_INITIALIZED.store(false, std::sync::atomic::Ordering::SeqCst);

        {
            let _guard = TuiPanicGuard::new();
            assert!(state::TUI_INITIALIZED.load(std::sync::atomic::Ordering::SeqCst));
        }

        assert!(!state::TUI_INITIALIZED.load(std::sync::atomic::Ordering::SeqCst));
    }
}
