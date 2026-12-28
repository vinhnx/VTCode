//! Common helpers for turn processing extracted to reduce duplication

use crate::agent::runloop::unified::state::CtrlCState;
use anyhow::Result;
use std::time::Duration;
use vtcode_commons::sanitizer::sanitize_provider_diagnostic;
use vtcode_core::llm::provider::LLMError;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

/// Centralized error display with consistent formatting.
///
/// Shows two lines for LLM errors:
/// 1. Human-friendly error message (extracted from the JSON body)
/// 2. Full JSON response body for debugging
pub(crate) fn display_error(renderer: &mut AnsiRenderer, category: &str, error: &anyhow::Error) -> Result<()> {
    renderer.line_if_not_empty(MessageStyle::Output)?;
    renderer.line(MessageStyle::Error, &format!("{}: {}", category, error_message_for_user(error)))?;
    // For local-inference readiness failures, surface the managed recovery path
    // (the error message already contains the exact `ollama pull`/`lms load`/
    // `/local start` command — this adds the interactive `/local` entrypoint).
    if let Some(llm_err) = error.downcast_ref::<LLMError>()
        && let Some(code) = local_readiness_code(llm_err)
        && (code == "local_server_down" || code == "local_model_missing")
    {
        renderer
            .line(MessageStyle::Info, "Use /local to manage local inference servers (status, start, troubleshoot).")?;
    }
    // Show full JSON body for LLM errors when available and different from the message
    if let Some(llm_err) = error.downcast_ref::<LLMError>()
        && let Some(raw_body) = llm_error_raw_body(llm_err)
    {
        let human = llm_error_human_message(llm_err);
        if raw_body != human {
            renderer.line(MessageStyle::Error, &format!("Full response: {raw_body}"))?;
        }
    }
    Ok(())
}

/// Return the structured error code from an `LLMError`'s metadata, if present.
fn local_readiness_code(error: &LLMError) -> Option<&str> {
    error.metadata().and_then(|meta| meta.code.as_deref())
}

pub(crate) fn error_message_for_user(error: &anyhow::Error) -> String {
    let message = error
        .downcast_ref::<LLMError>()
        .map(llm_error_human_message)
        .unwrap_or_else(|| error.to_string());
    sanitize_error_for_display(&message)
}

/// Extract the human-friendly error message from an LLMError.
///
/// For errors with metadata containing a raw body, this tries to parse a
/// human-readable message from the JSON. For errors that already have a
/// formatted `message` field, it returns that directly. The result is sanitized
/// here because some providers put their reply in `message` unchanged.
fn llm_error_human_message(error: &LLMError) -> String {
    let raw = error.metadata().and_then(|meta| meta.message.as_deref());
    let message = match error {
        // RateLimit keeps no formatted `message` field, so it always uses the
        // metadata body (parsed) or the Display fallback.
        LLMError::RateLimit { .. } => raw
            .map(vtcode_core::llm::providers::error_handling::extract_human_error_message)
            .unwrap_or_else(|| error.to_string()),
        // Other variants keep a formatted `message`; prefer the parsed body
        // only when it differs from the raw text.
        LLMError::Authentication { message, .. }
        | LLMError::InvalidRequest { message, .. }
        | LLMError::Network { message, .. }
        | LLMError::Provider { message, .. } => match raw {
            Some(raw) => {
                let human = vtcode_core::llm::providers::error_handling::extract_human_error_message(raw);
                if human != raw { human } else { message.clone() }
            }
            None => message.clone(),
        },
    };
    sanitize_provider_diagnostic(message)
}

/// Extract the raw body string from LLMError metadata, if available.
fn llm_error_raw_body(error: &LLMError) -> Option<String> {
    error.metadata().and_then(|meta| meta.message.clone())
}

/// Centralized status message display
pub(crate) fn display_status(renderer: &mut AnsiRenderer, message: &str) -> Result<()> {
    renderer.line(MessageStyle::Info, message)
}

/// Check if operation should continue based on ctrl-c state
pub(crate) fn should_continue_operation(ctrl_c_state: &CtrlCState) -> bool {
    !ctrl_c_state.is_cancel_requested() && !ctrl_c_state.is_exit_requested()
}

/// Sanitize a raw error message for user display.
///
/// Strips internal implementation details that leak from `anyhow` error chains
/// and long stack traces, but preserves the full error content (including API
/// response bodies and detail fields) so users can see complete debugging info.
pub(crate) fn sanitize_error_for_display(raw: &str) -> String {
    // Strip anyhow chain noise (stack traces, "Caused by:" indented lines)
    // but keep the first meaningful line intact — it contains all the detail.
    let first_line = raw
        .lines()
        .find(|l| {
            let trimmed = l.trim();
            !trimmed.is_empty()
                && !trimmed.starts_with("Caused by:")
                && !trimmed.starts_with("Stack backtrace")
                && !trimmed.starts_with("   ")
        })
        .unwrap_or(raw)
        .trim();

    first_line.to_string()
}

/// Exponential backoff calculation with jitter, via the canonical [`RetryPolicy`](vtcode_commons::retry::RetryPolicy) curve.
#[must_use]
pub(crate) fn calculate_backoff(attempt: usize, base_ms: u64, max_ms: u64) -> Duration {
    // Concurrent turns and subagents must not retry provider rate limits in lockstep.
    let attempt = u32::try_from(attempt).unwrap_or(u32::MAX);
    vtcode_commons::retry::RetryPolicy::from_retries(
        u32::MAX,
        Duration::from_millis(base_ms),
        Duration::from_millis(max_ms),
        2.0,
    )
    .with_jitter(vtcode_commons::retry::RetryPolicy::DEFAULT_JITTER)
    .delay_for_attempt(attempt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_anyhow_chain() {
        let raw = "Failed to read config\n\nCaused by:\n    0: IO error\n    1: file not found";
        let result = sanitize_error_for_display(raw);
        assert_eq!(result, "Failed to read config");
    }

    #[test]
    fn sanitize_preserves_full_colon_chain() {
        let raw = "outer context: middle1: middle2: actual root cause";
        let result = sanitize_error_for_display(raw);
        assert_eq!(result, raw);
    }

    #[test]
    fn sanitize_preserves_short_message() {
        let raw = "connection refused";
        let result = sanitize_error_for_display(raw);
        assert_eq!(result, "connection refused");
    }

    #[test]
    fn sanitize_preserves_long_error_body() {
        let raw = format!(
            "OpenAI Responses API error (status 400) Body: {{\"detail\":\"The 'gpt-5.4' model is not supported. {}\"}}",
            "x".repeat(300)
        );
        let result = sanitize_error_for_display(&raw);
        assert_eq!(result, raw);
    }

    #[test]
    fn user_error_message_prefers_llm_rate_limit_metadata() {
        let error = anyhow::Error::new(LLMError::RateLimit {
            metadata: Some(vtcode_core::llm::provider::LLMErrorMetadata::new(
                "OpenAI",
                Some(429),
                Some("rate_limit_error".to_string()),
                Some("req_123".to_string()),
                None,
                None,
                Some("Project rate limit exceeded for model gpt-5.2.".to_string()),
            )),
        });

        assert_eq!(error_message_for_user(&error), "Project rate limit exceeded for model gpt-5.2.");
    }

    #[test]
    fn user_error_extracts_detail_field_from_json_body() {
        let body = r#"{"detail":"The 'gpt-5.4' model is not supported with this method."}"#;
        let error = anyhow::Error::new(LLMError::InvalidRequest {
            message: "Invalid request".to_string(),
            metadata: Some(vtcode_core::llm::provider::LLMErrorMetadata::new(
                "OpenAI",
                Some(400),
                Some("invalid_request".to_string()),
                None,
                None,
                None,
                Some(body.to_string()),
            )),
        });

        assert_eq!(error_message_for_user(&error), "The 'gpt-5.4' model is not supported with this method.");
    }

    #[test]
    fn user_error_extracts_nested_error_message_from_json_body() {
        let body = r#"{"error":{"message":"Model not found","type":"invalid_request_error","code":"model_not_found"}}"#;
        let error = anyhow::Error::new(LLMError::Provider {
            message: "Provider error".to_string(),
            metadata: Some(vtcode_core::llm::provider::LLMErrorMetadata::new(
                "OpenAI",
                Some(404),
                None,
                None,
                None,
                None,
                Some(body.to_string()),
            )),
        });

        assert_eq!(error_message_for_user(&error), "Model not found");
    }

    #[test]
    fn user_error_is_plain_and_redacted_after_the_body_is_decoded() {
        let head = concat!("sk-", "proj-abcdefghij");
        let tail = "klmnopqrstuvwxyz0123456789";
        // JSON escaping hides both the control byte and the key until decoding.
        let body = format!(r#"{{"error":{{"message":"bad key {head}\u001b[31m{tail}"}}}}"#);
        let metadata =
            vtcode_core::llm::provider::LLMErrorMetadata::new("OpenAI", Some(400), None, None, None, None, Some(body));
        let decoded = LLMError::InvalidRequest {
            message: "Invalid request".to_string(),
            metadata: Some(metadata),
        };
        // Stream errors carry the provider text without any metadata.
        let direct = LLMError::Provider {
            message: format!("bad key {head}{tail}"),
            metadata: None,
        };

        let raw_body = llm_error_raw_body(&decoded).expect("the body is kept for the full-response line");
        assert_eq!(raw_body, r#"{"error":{"message":"bad key [REDACTED_SECRET]"}}"#);
        for error in [decoded, direct] {
            assert_eq!(error_message_for_user(&anyhow::Error::new(error)), "bad key [REDACTED_SECRET]");
        }
    }

    #[test]
    fn raw_body_extracted_from_metadata() {
        let body = r#"{"detail":"Some error detail"}"#;
        let llm_err = LLMError::InvalidRequest {
            message: "Invalid request".to_string(),
            metadata: Some(vtcode_core::llm::provider::LLMErrorMetadata::new(
                "OpenAI",
                Some(400),
                None,
                None,
                None,
                None,
                Some(body.to_string()),
            )),
        };

        let raw = llm_error_raw_body(&llm_err);
        assert_eq!(raw.as_deref(), Some(body));
    }

    #[test]
    fn raw_body_none_when_no_metadata() {
        let llm_err = LLMError::Provider { message: "some error".to_string(), metadata: None };
        assert!(llm_error_raw_body(&llm_err).is_none());
    }

    #[test]
    fn calculate_backoff_is_capped_exponential_with_jitter() {
        // Exact pins on the doubling curve (base 1000ms, cap 30s).
        assert_eq!(calculate_backoff(0, 1000, 30_000), Duration::from_millis(1000));
        assert_eq!(calculate_backoff(1, 1000, 30_000), Duration::from_millis(2031));
        assert_eq!(calculate_backoff(2, 1000, 30_000), Duration::from_millis(4062));
        // The cap plus jitter bound holds at any scale, including overflow bait.
        for attempt in [5, 100, usize::MAX] {
            let delay = calculate_backoff(attempt, 1000, 30_000);
            assert!(
                (Duration::from_millis(30_000)..=Duration::from_millis(34_500)).contains(&delay),
                "attempt {attempt} escaped the cap: {delay:?}"
            );
        }
    }
}
