//! Terminal rendering utilities extracted from `vtcode-core`.

pub mod ansi;
pub mod diff;
pub mod message_style;
pub mod transcript;

/// Terminal dimensions as `(columns, rows)`, queried on stdout, stderr, then
/// stdin via the `terminal_size` crate; `None` when none of them is a TTY.
/// Deliberately not `crossterm::terminal::size()`, which reads `/dev/tty` and
/// so reports a width even when output is redirected.
pub(crate) fn terminal_size() -> Option<(u16, u16)> {
    ::terminal_size::terminal_size().map(|(::terminal_size::Width(w), ::terminal_size::Height(h))| (w, h))
}
