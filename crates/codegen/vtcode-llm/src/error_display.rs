//! Provider error text shared by every LLM provider.
//!
//! The text is data: it reaches session archives, the desktop app, JSON output,
//! and a parent model through subagent results. It therefore carries no terminal
//! styling; each surface colors its own rendering.

use vtcode_commons::sanitizer::sanitize_provider_diagnostic;

/// Format a provider error as plain, bounded, redacted text.
#[cold]
pub fn format_llm_error(provider: &str, error: &str) -> String {
    let safe_error = sanitize_provider_diagnostic(error);
    format!("{provider} {safe_error}")
}

/// Format a response parse failure as a provider error.
#[cold]
pub(crate) fn format_parse_error(provider: &str, error: &impl std::fmt::Display) -> String {
    format_llm_error(provider, &format!("Parse error: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_error_is_plain_text_even_when_the_provider_sends_escapes() {
        let result = format_llm_error("OpenAI", "\u{1b}[31mUnknown parameter\u{1b}[0m \u{1b}]0;title\u{7}end");
        assert_eq!(result, "OpenAI Unknown parameter end");
    }

    #[test]
    fn llm_error_redacts_a_secret_split_by_escapes() {
        let result = format_llm_error("OpenAI", "bad key sk-proj-abcdefghij\u{1b}[31mklmnopqrstuvwxyz0123456789");
        assert!(!result.contains("klmnopqrstuvwxyz0123456789"), "secret survived: {result}");
    }

    #[test]
    fn parse_error_names_the_provider_and_the_cause() {
        assert_eq!(format_parse_error("gemini", &"unexpected end"), "gemini Parse error: unexpected end");
    }
}
