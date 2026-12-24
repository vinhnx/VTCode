//! Bounded previews of error text for the model and for log records.

use super::{condense_text_bytes, truncate_with_ellipsis};

/// Bound model-facing error echoes of text the caller already sent
/// (old_str, patch context, snippets). Threshold is deliberately high:
/// typical edit mismatches are mid-string whitespace/indent issues, so most
/// real payloads must stay intact. Only pathological multi-KB pastes are
/// reduced to a head/tail.
pub fn condense_error_echo(text: &str) -> String {
    if text.len() > 2_000 {
        condense_text_bytes(text, 800, 800)
    } else {
        text.to_string()
    }
}

/// Display width kept from the first line by [`single_line_error_preview`].
const ERROR_PREVIEW_MAX_WIDTH: usize = 200;

/// One bounded line for log records: the first non-empty line of `text`, plus
/// the number of lines left out.
///
/// Unlike [`condense_error_echo`], which keeps short multi-line text verbatim
/// for the model, this never spreads a log record over several terminal rows.
pub fn single_line_error_preview(text: &str) -> String {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = truncate_with_ellipsis(lines.next().unwrap_or_default(), ERROR_PREVIEW_MAX_WIDTH, "...");
    match lines.count() {
        0 => first,
        1 => format!("{first} (+1 more line)"),
        hidden => format!("{first} (+{hidden} more lines)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_line_error_preview_keeps_one_bounded_line() {
        // A failed patch printed its whole expected snippet over the terminal.
        let patch_error = "failed to locate expected lines in 'src/a.rs':\nfn a() {\n}\n\nFix: re-read the file.";
        assert_eq!(
            single_line_error_preview(patch_error),
            "failed to locate expected lines in 'src/a.rs': (+3 more lines)"
        );
        assert_eq!(single_line_error_preview("\nfirst\nsecond\n"), "first (+1 more line)");
        assert_eq!(single_line_error_preview("only line"), "only line");
        assert_eq!(single_line_error_preview(""), "");

        assert_eq!(single_line_error_preview(&"x".repeat(200)), "x".repeat(200));
        assert_eq!(single_line_error_preview(&"x".repeat(201)), format!("{}...", "x".repeat(197)));
    }
}
