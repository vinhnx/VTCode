//! TTY detection capability shared across VT Code crates.
//!
//! This module owns the canonical [`TtyExt`] extension trait for standard I/O
//! streams and the shared [`TtyCapabilities`] snapshot. Both `vtcode-core` (`crate::utils::tty`) and `vtcode-ui`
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
}

impl TtyExt for io::Stderr {
    fn is_tty_ext(&self) -> bool {
        self.is_terminal()
    }

    fn supports_color(&self) -> bool {
        output_supports_color(self.is_terminal(), no_color_env_active())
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
}

/// TTY capabilities that can be queried for feature detection.
///
/// Single home for the struct both `vtcode-core` (`crate::utils::tty`) and
/// `vtcode-ui` (`crate::tui::utils::tty`) previously defined independently
/// with identical fields and detection logic; both re-export this type so
/// historical import paths keep resolving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TtyCapabilities {
    /// Whether the terminal supports ANSI color codes.
    color: bool,
    /// Whether the terminal supports cursor movement and manipulation.
    cursor: bool,
}

impl TtyCapabilities {
    /// Detect the capabilities of the current terminal.
    ///
    /// This function queries the terminal to determine which features
    /// are available. It should be called once at application startup
    /// and the results cached for later use.
    ///
    /// # Returns
    ///
    /// Returns `Some(TtyCapabilities)` if stderr is a TTY, otherwise `None`.
    pub fn detect() -> Option<Self> {
        let stderr = io::stderr();
        if !stderr.is_terminal() {
            return None;
        }

        Some(Self {
            color: stderr.supports_color(),
            cursor: true, // All TTYs support basic cursor movement
                          // Assume support, will fail gracefully if not
                          // Assume support, will fail gracefully if not
                          // Assume support, will fail gracefully if not
                          // Assume support, will fail gracefully if not
        })
    }

    /// Returns `true` if the terminal supports basic TUI features.
    pub fn is_basic_tui(&self) -> bool {
        self.color && self.cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
