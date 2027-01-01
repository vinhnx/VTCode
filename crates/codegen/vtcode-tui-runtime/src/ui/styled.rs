//! Styled terminal output helpers.
//!
//! `Styles` is re-exported from `vtcode-commons::styling`.
//! Print convenience functions remain here because they depend on `anstream`.

use anstream::{eprintln as styled_eprintln, println as styled_println};

pub use vtcode_commons::styling::Styles;

/// Print a styled warning message
pub fn warning(message: &str) {
    let diagnostic = vtcode_commons::diagnostics::legacy_ui_diagnostic(
        vtcode_commons::diagnostics::DiagnosticSeverity::Warning,
        message,
    );
    styled_eprintln!("{}{}{}", Styles::render(&Styles::warning()), diagnostic.text(), Styles::render_reset());
}

/// Print a styled info message
pub fn info(message: &str) {
    styled_println!("{}{}{}", Styles::render(&Styles::info()), message, Styles::render_reset());
}

#[cfg(test)]
mod tests {}
