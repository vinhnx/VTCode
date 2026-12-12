//! TTY detection and capability utilities using Rust's `IsTerminal` trait.
//!
//! The canonical [`TtyExt`] trait lives in [`vtcode_commons::tty`] and is
//! re-exported here so existing `vtcode_core::utils::tty::*` import paths
//! keep resolving. [`TtyCapabilities`] and [`is_interactive_session`] are re-exported from the
//! same module; [`terminal_size()`] remains a core-side helper.
//!
//! # Example
//!
//! ```rust
//! use vtcode_core::utils::tty::TtyExt;
//! use std::io;
//!
//! // Check if stdout is a TTY
//! if io::stdout().is_tty_ext() {
//!     // Apply terminal-specific features
//! }
//! ```

pub use vtcode_commons::tty::TtyExt;

pub use vtcode_commons::tty::{TtyCapabilities, is_interactive_session};

/// Get the current terminal dimensions.
///
/// Returns `Some((width, height))` if the terminal size can be determined,
/// otherwise `None`.
pub fn terminal_size() -> Option<(u16, u16)> {
    terminal_size::terminal_size().map(|(terminal_size::Width(w), terminal_size::Height(h))| (w, h))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::io::IsTerminal;

    use super::*;

    #[test]
    fn test_tty_detection() {
        // These tests verify the TTY detection logic works
        // Note: In actual test environments, these may vary
        let stdout = io::stdout();
        let stderr = io::stderr();
        let stdin = io::stdin();

        // Just verify the methods don't panic
        let _ = stdout.is_terminal();
        let _ = stderr.is_terminal();
        let _ = stdin.is_terminal();
    }

    #[test]
    fn test_capabilities_detection() {
        // Test that capability detection doesn't panic
        let caps = TtyCapabilities::detect();
        // In a test environment, this might be None
        // Just verify the method works
        let _ = caps.is_some() || caps.is_none();
    }

    #[test]
    fn test_interactive_session() {
        // Test interactive session detection
        let _ = is_interactive_session();
    }
}
