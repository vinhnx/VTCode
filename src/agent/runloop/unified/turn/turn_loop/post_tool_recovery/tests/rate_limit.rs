//! Recovery after a provider asks for a wait longer than automatic retries honor.

use super::*;

fn rate_limit_err(retry_after: &str) -> anyhow::Error {
    anyhow::Error::new(LLMError::RateLimit {
        metadata: Some(vtcode_commons::llm::LLMErrorMetadata::new(
            "Anthropic",
            Some(429),
            None,
            None,
            None,
            Some(retry_after.to_string()),
            None,
        )),
    })
}

/// The request loop refuses to wait past the automatic limit, so recovery must
/// not send the same request again right away.
#[tokio::test]
async fn long_rate_limit_stops_with_a_resume_handoff_instead_of_retrying() {
    for (retry_after, expected) in [
        ("60", PostToolFailureRecovery::RetryToolEnabled),
        ("61", PostToolFailureRecovery::StopAfterDirective),
    ] {
        let mut renderer = AnsiRenderer::stdout();
        let mut working_history = vec![uni::Message::tool_response(
            "call-1".to_string(),
            "{\"ok\":true}".to_string(),
        )];
        let recovery = maybe_recover_after_post_tool_llm_failure(
            &mut renderer,
            &mut working_history,
            &rate_limit_err(retry_after),
            1,
            0,
            "execute_llm_request",
            true,
            true,
            false,
        )
        .expect("recovery policy should resolve");
        assert_eq!(recovery, expected, "Retry-After {retry_after}");
        assert_eq!(
            working_history
                .iter()
                .any(|message| message.content.as_text() == POST_TOOL_RESUME_DIRECTIVE),
            expected == PostToolFailureRecovery::StopAfterDirective,
            "Retry-After {retry_after}"
        );
    }
}

fn execution_error_with_retry_after(retry_after: &str) -> anyhow::Error {
    anyhow::Error::new(LLMError::Provider {
        message: "HTTP 402".to_string(),
        metadata: Some(vtcode_commons::llm::LLMErrorMetadata::new(
            "Example",
            Some(402),
            None,
            None,
            None,
            Some(retry_after.to_string()),
            None,
        )),
    })
}

fn context_capacity_err_with_retry_after(retry_after: &str) -> anyhow::Error {
    anyhow::Error::new(LLMError::Provider {
        message: "maximum context length is 114688 tokens".to_string(),
        metadata: Some(vtcode_commons::llm::LLMErrorMetadata::new(
            "Example",
            Some(400),
            None,
            None,
            None,
            Some(retry_after.to_string()),
            None,
        )),
    })
}

/// The compact-and-resend retry for context-capacity failures must honor the
/// same long-wait guard: compaction does not evade a rate-limit wait.
#[tokio::test]
async fn long_wait_stops_context_capacity_recovery_too() {
    for (retry_after, expected) in [
        ("60", PostToolFailureRecovery::RetryToolEnabled),
        ("3600", PostToolFailureRecovery::StopAfterDirective),
    ] {
        let mut renderer = AnsiRenderer::stdout();
        let mut working_history = vec![uni::Message::tool_response(
            "call-1".to_string(),
            "{\"ok\":true}".to_string(),
        )];
        let recovery = maybe_recover_after_post_tool_llm_failure(
            &mut renderer,
            &mut working_history,
            &context_capacity_err_with_retry_after(retry_after),
            1,
            0,
            "execute_llm_request",
            false,
            true,
            false,
        )
        .expect("recovery policy should resolve");
        assert_eq!(recovery, expected, "Retry-After {retry_after}");
        assert_eq!(
            working_history
                .iter()
                .any(|message| message.content.as_text() == POST_TOOL_RESUME_DIRECTIVE),
            expected == PostToolFailureRecovery::StopAfterDirective,
            "Retry-After {retry_after}"
        );
    }
}

/// The tool-free retry for execution-classified failures must honor the same
/// long-wait guard as every other recovery path.
#[tokio::test]
async fn long_wait_stops_tool_free_recovery_for_execution_errors_too() {
    for (retry_after, expected) in [
        ("60", PostToolFailureRecovery::RetryToolFree),
        ("3600", PostToolFailureRecovery::StopAfterDirective),
    ] {
        let mut renderer = AnsiRenderer::stdout();
        let mut working_history = vec![uni::Message::tool_response(
            "call-1".to_string(),
            "{\"ok\":true}".to_string(),
        )];
        let recovery = maybe_recover_after_post_tool_llm_failure(
            &mut renderer,
            &mut working_history,
            &execution_error_with_retry_after(retry_after),
            1,
            0,
            "execute_llm_request",
            true,
            true,
            false,
        )
        .expect("recovery policy should resolve");
        assert_eq!(recovery, expected, "Retry-After {retry_after}");
    }
}
