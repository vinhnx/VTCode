//! Tripwire for the unofficial ChatGPT subscription backend.
//!
//! The ChatGPT subscription path (in-process PKCE login, requests to
//! `chatgpt.com/backend-api/codex`) is an explicit unofficial fallback. When
//! that backend rejects a request with 401, 403, or 404 after the
//! refresh-once retry in `send_authorized`, the path may have been blocked
//! or changed. Surface a clear remediation instead of a generic
//! "Responses API error": install Codex (official sidecar) or use an API key.

use super::super::errors::format_openai_error;
use super::OpenAIProvider;
use crate::error_display;
use crate::provider;
use crate::providers::error_handling::is_rate_limit_error;
use reqwest::StatusCode;
use reqwest::header::HeaderMap;

/// Remediation shown when the ChatGPT subscription backend trips.
pub(crate) const CHATGPT_BACKEND_TRIPWIRE_HINT: &str = "The ChatGPT subscription backend is an unofficial path and may \
     have been blocked or changed. Install Codex and run `vtcode login openai` to switch to the official Codex \
     sidecar, or use an OpenAI API key (`OPENAI_API_KEY`).";

/// Statuses that indicate the unofficial backend rejected VT Code's identity
/// or no longer serves the endpoint.
pub(super) fn is_chatgpt_tripwire_status(status: StatusCode) -> bool {
    matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND)
}

impl OpenAIProvider {
    /// Map a terminal ChatGPT-backend 401/403/404 to an actionable error.
    ///
    /// Returns `None` for any other backend or status so callers keep their
    /// existing handling. Call it after model-not-found fallbacks so a
    /// recoverable 404 still retries with a smaller model.
    pub(super) fn chatgpt_backend_tripwire(
        &self,
        status: StatusCode,
        error_text: &str,
        headers: &HeaderMap,
        client_request_id: &str,
    ) -> Option<provider::LLMError> {
        // Usage/quota limits keep the shared rate-limit handling and retry policy.
        if !self.is_chatgpt_backend()
            || !is_chatgpt_tripwire_status(status)
            || is_rate_limit_error(status.as_u16(), error_text)
        {
            return None;
        }

        tracing::warn!(
            status = %status,
            client_request_id = %client_request_id,
            "ChatGPT subscription backend rejected request; suggesting Codex sidecar or API key"
        );

        let context = format!(
            "ChatGPT subscription backend rejected the request (HTTP {}). {CHATGPT_BACKEND_TRIPWIRE_HINT}",
            status.as_u16()
        );
        let message = error_display::format_llm_error(
            "OpenAI",
            &format_openai_error(status, error_text, headers, &context, Some(client_request_id)),
        );

        Some(match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                provider::LLMError::Authentication { message, metadata: None }
            }
            _ => provider::LLMError::Provider { message, metadata: None },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tripwire_statuses_cover_auth_and_not_found_only() {
        assert!(is_chatgpt_tripwire_status(StatusCode::UNAUTHORIZED));
        assert!(is_chatgpt_tripwire_status(StatusCode::FORBIDDEN));
        assert!(is_chatgpt_tripwire_status(StatusCode::NOT_FOUND));
        assert!(!is_chatgpt_tripwire_status(StatusCode::BAD_REQUEST));
        assert!(!is_chatgpt_tripwire_status(StatusCode::TOO_MANY_REQUESTS));
        assert!(!is_chatgpt_tripwire_status(StatusCode::INTERNAL_SERVER_ERROR));
    }
}
