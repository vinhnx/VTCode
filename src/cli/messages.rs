// DRY helpers for user-facing CLI messages.
//
// Conventions:
//   warn()    — yellow "Warning: ..." for non-fatal issues
//   ok()      — green "Done: ..." for success
//   hint()    — dim "  -> ..." for follow-up actions beneath an error/warn
//
// Fatal errors have no helper here: return them as plain text and let
// `panic_hook::print_error_report` add the one "Error:" prefix.

use vtcode_core::utils::colors::style;

/// Yellow warning prefix.
pub fn warn(msg: &str) -> String {
    format!("{}", style(format!("Warning: {msg}")).yellow())
}

/// Green success prefix.
pub fn ok(msg: &str) -> String {
    format!("{}", style(format!("Done: {msg}")).green())
}

/// Dim follow-up hint, indented with arrow.
pub fn hint(msg: &str) -> String {
    format!("{}", style(format!("  -> {msg}")).dim())
}
