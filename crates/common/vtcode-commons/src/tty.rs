//! TTY detection capability shared across VT Code crates.
//!
//! This module owns the canonical [`TtyExt`] extension trait for standard I/O
//! streams. Both `vtcode-core` (`crate::utils::tty`) and `vtcode-ui`
//! (`crate::tui::utils::tty`) re-export it so historical import paths keep
//! resolving; extend the contract here instead of forking it per crate.
//!
//! # Example
//!
//! ```rust
//! use std::io;
//! use vtcode_commons::tty::TtyExt;
//!
//! if io::stdout().is_tty_ext() {
//!     // Terminal-specific features available.
//! }
//! ```

use std::io;
use std::io::IsTerminal;

use crate::color_policy::no_color_env_active;

/// Extension trait for TTY detection on standard I/O streams.
///
/// This trait extends [`IsTerminal`] with convenient methods for checking TTY
/// capabilities with consistent `NO_COLOR` handling.
pub trait TtyExt {
    /// Returns `true` if this stream is connected to a terminal.
    fn is_tty_ext(&self) -> bool;

    /// Returns `true` if this stream supports ANSI color codes.
    ///
    /// This checks both TTY status and the `NO_COLOR` environment variable.
    fn supports_color(&self) -> bool;

    /// Returns `true` if this stream supports interactive features.
    ///
    /// Interactive features include cursor movement, color, and other
    /// terminal capabilities that require a real terminal.
    fn is_interactive(&self) -> bool;
}

/// Shared rule for output streams: color needs a terminal and no `NO_COLOR`
/// opt-out. Kept pure so the truth table is testable without touching the
/// process environment.
fn output_supports_color(is_terminal: bool, no_color: bool) -> bool {
    is_terminal && !no_color
}

impl TtyExt for io::Stdout {
    fn is_tty_ext(&self) -> bool {
        self.is_terminal()
    }

    fn supports_color(&self) -> bool {
        output_supports_color(self.is_terminal(), no_color_env_active())
    }

    fn is_interactive(&self) -> bool {
        self.supports_color()
    }
}

impl TtyExt for io::Stderr {
    fn is_tty_ext(&self) -> bool {
        self.is_terminal()
    }

    fn supports_color(&self) -> bool {
        output_supports_color(self.is_terminal(), no_color_env_active())
    }

    fn is_interactive(&self) -> bool {
        self.supports_color()
    }
}

impl TtyExt for io::Stdin {
    fn is_tty_ext(&self) -> bool {
        self.is_terminal()
    }

    fn supports_color(&self) -> bool {
        // Stdin doesn't output color, but we check if it's interactive
        self.is_terminal()
    }

    fn is_interactive(&self) -> bool {
        self.is_terminal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_is_tty_and_color_for_output_streams() {
        // Absolute values depend on the environment (pty vs pipe), so assert
        // the contract relationship instead: interactive == tty && color.
        for (interactive, tty, color) in [
            (io::stdout().is_interactive(), io::stdout().is_tty_ext(), io::stdout().supports_color()),
            (io::stderr().is_interactive(), io::stderr().is_tty_ext(), io::stderr().supports_color()),
        ] {
            assert_eq!(interactive, tty && color);
        }
    }

    #[test]
    fn output_color_truth_table() {
        assert!(!output_supports_color(false, false));
        assert!(!output_supports_color(false, true));
        assert!(!output_supports_color(true, true));
        assert!(output_supports_color(true, false));
    }

    #[test]
    fn stdin_answers_are_pure_tty_checks() {
        // Stdin never emits color: its answers track raw TTY status rather
        // than consulting NO_COLOR like the output streams.
        assert_eq!(io::stdin().supports_color(), io::stdin().is_tty_ext());
        assert_eq!(io::stdin().is_interactive(), io::stdin().is_tty_ext());
    }
}
