//! Centralized error handling for LLM providers
//! Eliminates duplicate error handling code across providers

use crate::error_display;
use crate::provider::{LLMError, LLMErrorMetadata};
use crate::providers::common::{extract_header, read_provider_error_body};
use reqwest::Response;
use reqwest::header::HeaderMap;
use serde_json::Value;
use vtcode_commons::sanitizer::sanitize_provider_diagnostic;

#[derive(Debug, Clone, Default)]
struct ApiResponseMetadata {
    request_id: Option<String>,
    organization_id: Option<String>,
    retry_after: Option<String>,
}

/// HTTP status codes for common error types
#[cfg(test)]
const STATUS_UNAUTHORIZED: u16 = 401;
#[cfg(test)]
const STATUS_FORBIDDEN: u16 = 403;
#[cfg(test)]
const STATUS_BAD_REQUEST: u16 = 400;
const STATUS_TOO_MANY_REQUESTS: u16 = 429;

/// Common rate limit error patterns (pre-lowercased for efficient matching)
const RATE_LIMIT_PATTERNS: &[&str] = &[
    "insufficient_quota",
    "resource_exhausted",
    "quota",
    "rate limit",
    "rate_limit",
    "ratelimit",
    "ratelimitexceeded",
    "concurrency",
    "frequency",
    "usage limit",
    "too many requests",
    "daily call limit",
    "package has expired",
];

/// Handle HTTP response errors for Anthropic provider
#[cold]
pub(crate) async fn handle_anthropic_http_error(response: Response) -> Result<Response, LLMError> {
    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let metadata = extract_response_metadata(response.headers());
    let error_text = read_provider_error_body(response).await;
    Err(parse_api_error_with_metadata("Anthropic", status, &error_text, metadata))
}

/// Handle HTTP response errors for OpenAI-compatible providers
#[cold]
pub(crate) async fn handle_openai_http_error(
    response: Response,
    provider_name: &'static str,
    _api_key_env_var: &str,
) -> Result<Response, LLMError> {
    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let metadata = extract_response_metadata(response.headers());
    let error_text = read_provider_error_body(response).await;

    // Universal diagnostic logging — helps debug post-tool follow-up failures
    // and transient API issues across all OpenAI-compatible providers.
    tracing::warn!(
        provider = provider_name,
        status = %status,
        body = %sanitize_provider_diagnostic(error_text.as_bytes()),
        "{} HTTP error",
        provider_name
    );

    Err(parse_api_error_with_metadata(provider_name, status, &error_text, metadata))
}

/// Check if an error is a rate limit error based on status code and message
#[cold]
pub(crate) fn is_rate_limit_error(status_code: u16, error_text: &str) -> bool {
    if status_code == STATUS_TOO_MANY_REQUESTS {
        return true;
    }

    // Optimize: Lowercase once and use pre-lowercased patterns
    let lower = error_text.to_lowercase();
    RATE_LIMIT_PATTERNS.iter().any(|pattern| lower.contains(pattern))
}

/// Handle network errors with consistent formatting
#[cold]
pub(crate) fn format_network_error(provider: &str, error: &impl std::fmt::Display) -> LLMError {
    let formatted_error = error_display::format_llm_error(provider, &format!("network error: {error}"));
    LLMError::Network { message: formatted_error, metadata: None }
}

/// Handle JSON parsing errors with consistent formatting
#[cold]
pub(crate) fn format_parse_error(provider: &str, error: &impl std::fmt::Display) -> LLMError {
    let formatted_error = error_display::format_llm_error(provider, &format!("failed to parse response: {error}"));
    LLMError::Provider { message: formatted_error, metadata: None }
}

/// Parse standard API error response body into LLMError.
///
/// Handles multiple provider error formats:
/// - OpenAI/DeepSeek/ZAI: `{"error": {"message": "..."}}`
/// - Anthropic: `{"type": "error", "error": {"message": "..."}}`
/// - Gemini: `{"error": {"message": "...", "status": "..."}}`
/// - HuggingFace: `{"error": "..."}`
///
/// Falls back to raw body if JSON parsing fails.
///
/// `headers` supply the request id and the `Retry-After` hint the retry loops
/// honor, so callers must capture them before they consume the body.
#[cold]
pub(crate) fn parse_api_error(
    provider_name: &'static str,
    status: reqwest::StatusCode,
    headers: &HeaderMap,
    body: &str,
) -> LLMError {
    parse_api_error_with_metadata(provider_name, status, body, extract_response_metadata(headers))
}

/// The error a provider reports inside a stream it opened with HTTP 200, if
/// `event` is one. Chat streams carry a top-level `error`; Responses streams use
/// an `error` or `response.failed` event.
///
/// Gateways such as OpenRouter put the upstream HTTP status in `error.code`, so
/// a numeric code classifies the error exactly as that status would. OpenAI names
/// its transient failures instead, in `code` or, without one, in `type`.
#[cold]
pub(crate) fn stream_error(provider_name: &'static str, event: &Value) -> LLMError {
    let body = match event.get("response") {
        Some(response) if response.get("error").is_some_and(|error| !error.is_null()) => response,
        _ => event,
    };
    let detail = |key| body.get("error").and_then(|error| error.get(key)).or_else(|| body.get(key));
    let code = detail("code").filter(|code| !code.is_null());
    let status = code
        .and_then(Value::as_u64)
        .and_then(|code| u16::try_from(code).ok())
        .filter(|code| (400..600).contains(code))
        .or_else(|| match code.or_else(|| detail("type")).and_then(Value::as_str) {
            Some("server_error") => Some(500),
            Some("rate_limit_exceeded") => Some(429),
            _ => None,
        })
        .and_then(|code| reqwest::StatusCode::from_u16(code).ok());
    if let Some(status) = status {
        return parse_api_error(provider_name, status, &HeaderMap::new(), &body.to_string());
    }

    let message = sanitize_provider_diagnostic(extract_human_error_message(&body.to_string()).as_bytes());
    LLMError::Provider {
        message: error_display::format_llm_error(provider_name, &message),
        metadata: Some(LLMErrorMetadata::new(
            provider_name,
            None,
            code.and_then(Value::as_str).map(ToOwned::to_owned),
            None,
            None,
            None,
            Some(message),
        )),
    }
}

/// The error Anthropic reports inside a stream it opened with HTTP 200.
///
/// The event has no status, but each documented error type stands for one, so
/// the error is classified exactly as the same failure before the stream.
#[cold]
pub(crate) fn anthropic_stream_error(error_type: &str, message: &str) -> LLMError {
    let status = match error_type {
        "invalid_request_error" => Some(400),
        "authentication_error" => Some(401),
        "billing_error" => Some(402),
        "permission_error" => Some(403),
        "not_found_error" => Some(404),
        "request_too_large" => Some(413),
        "rate_limit_error" => Some(429),
        "api_error" => Some(500),
        "timeout_error" => Some(504),
        "overloaded_error" => Some(529),
        _ => None,
    };
    let code = status.map_or_else(|| Value::from(error_type), Value::from);
    stream_error("Anthropic", &serde_json::json!({ "error": { "code": code, "message": message } }))
}

/// Fail when `event` reports an error. See [`stream_error`].
pub(crate) fn check_stream_event(provider_name: &'static str, event: &Value) -> Result<(), LLMError> {
    let failed = matches!(event.get("type").and_then(Value::as_str), Some("error" | "response.failed"))
        || event.get("error").is_some_and(|error| !error.is_null());
    if failed {
        Err(stream_error(provider_name, event))
    } else {
        Ok(())
    }
}

/// Rate-limit error for providers whose quota wording also covers short
/// per-minute limits.
///
/// The body is left out of the metadata on purpose: the shared classifier reads
/// "quota" as permanent exhaustion, which would stop retries that can succeed.
#[cold]
pub(crate) fn transient_rate_limit_error(
    provider_name: &'static str,
    status: reqwest::StatusCode,
    headers: &HeaderMap,
    body_retry_after: Option<String>,
) -> LLMError {
    let metadata = extract_response_metadata(headers);
    LLMError::RateLimit {
        metadata: Some(LLMErrorMetadata::new(
            provider_name,
            Some(status.as_u16()),
            None,
            metadata.request_id,
            metadata.organization_id,
            metadata.retry_after.or(body_retry_after),
            None,
        )),
    }
}

/// HTTP error that keeps the provider's own wording, with the status and
/// headers that retry decisions need.
#[cold]
pub(crate) fn provider_http_error(
    provider_name: &'static str,
    status: reqwest::StatusCode,
    headers: &HeaderMap,
    message: String,
) -> LLMError {
    let metadata = extract_response_metadata(headers);
    // The text goes into the metadata too: only it tells an exhausted quota
    // from a short rate limit when both are a 429. Sanitize once here so no
    // caller can put a raw provider body (and its secrets) into either field.
    let message = sanitize_provider_diagnostic(message.as_bytes());
    LLMError::Provider {
        message: message.clone(),
        metadata: Some(LLMErrorMetadata::new(
            provider_name,
            Some(status.as_u16()),
            None,
            metadata.request_id,
            metadata.organization_id,
            metadata.retry_after,
            Some(message),
        )),
    }
}

#[cold]
fn parse_api_error_with_metadata(
    provider_name: &'static str,
    status: reqwest::StatusCode,
    body: &str,
    response_metadata: ApiResponseMetadata,
) -> LLMError {
    // Try to extract a meaningful error message from JSON
    let error_message = sanitize_provider_diagnostic(extract_human_error_message(body).as_bytes());
    let diagnostic = sanitize_provider_diagnostic(body.as_bytes());

    // Categorize by status code
    let status_code = status.as_u16();

    match status_code {
        401 | 403 => LLMError::Authentication {
            message: error_display::format_llm_error(
                provider_name,
                &authentication_error_message(provider_name, &error_message),
            ),
            metadata: Some(LLMErrorMetadata::new(
                provider_name,
                Some(status_code),
                Some("authentication_error".to_string()),
                response_metadata.request_id.clone(),
                response_metadata.organization_id.clone(),
                response_metadata.retry_after.clone(),
                Some(diagnostic.clone()),
            )),
        },
        402 => LLMError::InvalidRequest {
            message: error_display::format_llm_error(provider_name, &format!("insufficient balance: {error_message}")),
            metadata: Some(LLMErrorMetadata::new(
                provider_name,
                Some(status_code),
                Some("insufficient_balance".to_string()),
                response_metadata.request_id.clone(),
                response_metadata.organization_id.clone(),
                response_metadata.retry_after.clone(),
                Some(diagnostic.clone()),
            )),
        },
        422 => LLMError::InvalidRequest {
            message: error_display::format_llm_error(provider_name, &format!("invalid parameters: {error_message}")),
            metadata: Some(LLMErrorMetadata::new(
                provider_name,
                Some(status_code),
                Some("invalid_parameters".to_string()),
                response_metadata.request_id.clone(),
                response_metadata.organization_id.clone(),
                response_metadata.retry_after.clone(),
                Some(diagnostic.clone()),
            )),
        },
        429 => LLMError::RateLimit {
            metadata: Some(LLMErrorMetadata::new(
                provider_name,
                Some(status_code),
                Some("rate_limit_error".to_string()),
                response_metadata.request_id.clone(),
                response_metadata.organization_id.clone(),
                response_metadata.retry_after.clone(),
                Some(error_message.clone()),
            )),
        },
        400 if is_rate_limit_error(status_code, body) => LLMError::RateLimit {
            metadata: Some(LLMErrorMetadata::new(
                provider_name,
                Some(status_code),
                Some("quota_exceeded".to_string()),
                response_metadata.request_id.clone(),
                response_metadata.organization_id.clone(),
                response_metadata.retry_after.clone(),
                Some(error_message.clone()),
            )),
        },
        400 => LLMError::InvalidRequest {
            message: error_display::format_llm_error(provider_name, &format!("invalid request: {error_message}")),
            metadata: Some(LLMErrorMetadata::new(
                provider_name,
                Some(status_code),
                Some("invalid_request".to_string()),
                response_metadata.request_id.clone(),
                response_metadata.organization_id.clone(),
                response_metadata.retry_after.clone(),
                Some(diagnostic.clone()),
            )),
        },
        _ => LLMError::Provider {
            message: error_display::format_llm_error(provider_name, &format!("http {status}: {error_message}")),
            metadata: Some(LLMErrorMetadata::new(
                provider_name,
                Some(status_code),
                None,
                response_metadata.request_id,
                response_metadata.organization_id,
                response_metadata.retry_after,
                Some(diagnostic),
            )),
        },
    }
}

fn authentication_error_message(provider_name: &str, error_message: &str) -> String {
    let trimmed = error_message.trim();
    if provider_name.eq_ignore_ascii_case("Moonshot") {
        return format!(
            "authentication failed: {trimmed}. get your API key from https://platform.kimi.ai/console/api-keys; Kimi web or app login credentials do not work for the API."
        );
    }

    if provider_name.eq_ignore_ascii_case("Qwen") {
        return format!(
            "authentication failed: {trimmed}. get your DashScope API key from https://dashscope.console.aliyun.com."
        );
    }

    if provider_name.eq_ignore_ascii_case("StepFun") {
        return format!("authentication failed: {trimmed}. get your API key from https://platform.stepfun.com.");
    }

    format!("authentication failed: {trimmed}")
}

/// Extract the most human-readable error message from a provider's JSON error body.
///
/// Handles all known provider response schemas:
/// - OpenAI/DeepSeek/ZAI/Anthropic: `{"error": {"message": "..."}}`
/// - HuggingFace: `{"error": "..."}`
/// - Gemini: `{"error": {"status": "..."}}`
/// - FastAPI / OpenAI alternate: `{"detail": "..."}`
/// - Generic: `{"message": "..."}`
///
/// Falls back to the raw body if no known field is found.
pub fn extract_human_error_message(body: &str) -> String {
    let Ok(json) = serde_json::from_str::<Value>(body) else {
        return body.to_string();
    };

    // OpenAI/DeepSeek/ZAI/Anthropic: {"error": {"message": "..."}}
    if let Some(msg) = json
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        return msg.to_string();
    }
    // Mistral: {"object":"error","message":{"detail":[{"msg":"..."}]}}
    if let Some(detail) = json.get("message").and_then(|m| m.get("detail")).and_then(|d| d.as_array())
        && let Some(first) = detail.first().and_then(|d| d.get("msg")).and_then(|m| m.as_str())
    {
        return first.to_string();
    }
    // HuggingFace simple: {"error": "..."}
    if let Some(msg) = json.get("error").and_then(|e| e.as_str()).filter(|s| !s.trim().is_empty()) {
        return msg.to_string();
    }
    // FastAPI / OpenAI alternate: {"detail": "..."}
    if let Some(msg) = json.get("detail").and_then(|d| d.as_str()).filter(|s| !s.trim().is_empty()) {
        return msg.to_string();
    }
    // Gemini: {"error": {"status": "..."}}
    if let Some(msg) = json
        .get("error")
        .and_then(|e| e.get("status"))
        .and_then(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        return msg.to_string();
    }
    // Top-level message: {"message": "..."}
    if let Some(msg) = json.get("message").and_then(|m| m.as_str()).filter(|s| !s.trim().is_empty()) {
        return msg.to_string();
    }

    body.to_string()
}

fn extract_response_metadata(headers: &HeaderMap) -> ApiResponseMetadata {
    ApiResponseMetadata {
        request_id: extract_header(headers, &["request-id", "x-request-id", "openai-request-id"]),
        organization_id: extract_header(
            headers,
            &["anthropic-organization-id", "openai-organization", "x-organization-id"],
        ),
        retry_after: extract_header(headers, &["retry-after"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_http_error_redacts_secrets_from_message_and_metadata() {
        let error = provider_http_error(
            "Ollama",
            reqwest::StatusCode::BAD_GATEWAY,
            &HeaderMap::new(),
            "upstream rejected token: abcdefgh".to_string(),
        );

        let debug = format!("{error:?}");
        match error {
            LLMError::Provider { message, metadata } => {
                assert!(message.contains("[REDACTED_SECRET]"), "{message}");
                assert!(!message.contains("abcdefgh"), "{message}");
                assert_eq!(metadata.as_ref().and_then(|meta| meta.message.as_deref()), Some(message.as_str()));
                assert!(!debug.contains("abcdefgh"), "{debug}");
            }
            other => panic!("expected provider error, got {other:?}"),
        }
    }

    #[test]
    fn test_rate_limit_detection() {
        assert!(is_rate_limit_error(429, ""));
        assert!(is_rate_limit_error(400, "insufficient_quota"));
        assert!(is_rate_limit_error(400, "RESOURCE_EXHAUSTED"));
        assert!(is_rate_limit_error(400, "rate limit exceeded"));
        assert!(!is_rate_limit_error(400, "invalid request"));
        assert!(!is_rate_limit_error(200, ""));
    }

    #[test]
    fn test_status_codes() {
        assert_eq!(STATUS_UNAUTHORIZED, 401);
        assert_eq!(STATUS_FORBIDDEN, 403);
        assert_eq!(STATUS_BAD_REQUEST, 400);
        assert_eq!(STATUS_TOO_MANY_REQUESTS, 429);
    }

    #[test]
    fn parse_openai_rate_limit_error_preserves_provider_message() {
        let error = parse_api_error(
            "OpenAI",
            reqwest::StatusCode::TOO_MANY_REQUESTS,
            &HeaderMap::new(),
            r#"{"error":{"message":"Project rate limit exceeded for this model.","type":"rate_limit_error"}}"#,
        );

        match error {
            LLMError::RateLimit { metadata } => {
                assert_eq!(
                    metadata.as_ref().and_then(|meta| meta.message.as_deref()),
                    Some("Project rate limit exceeded for this model.")
                );
            }
            other => panic!("expected rate limit error, got {other:?}"),
        }
    }

    #[test]
    fn parse_moonshot_auth_error_includes_platform_key_guidance() {
        let error = parse_api_error(
            "Moonshot",
            reqwest::StatusCode::UNAUTHORIZED,
            &HeaderMap::new(),
            r#"{"error":{"message":"Invalid Authentication","type":"invalid_authentication_error"}}"#,
        );

        match error {
            LLMError::Authentication { message, metadata } => {
                assert!(message.contains("Invalid Authentication"));
                assert!(message.contains("platform.kimi.ai/console/api-keys"));
                assert!(!message.contains("/secret add"), "raw error should not embed CLI hint: {message}");
                assert_eq!(metadata.as_ref().and_then(|meta| meta.code.as_deref()), Some("authentication_error"));
            }
            other => panic!("expected authentication error, got {other:?}"),
        }
    }

    #[test]
    fn stream_errors_with_a_transient_code_are_retryable() {
        use vtcode_commons::error_category::{ErrorCategory, classify_anyhow_error};

        let category = |event: Value| {
            let error = check_stream_event("OpenAI", &event).expect_err("an error event");
            classify_anyhow_error(&anyhow::Error::new(error))
        };
        let message = "The server had an error while processing your request";
        for event in [
            serde_json::json!({"type": "error", "code": "server_error", "message": message}),
            serde_json::json!({"type": "response.failed", "response": {"error": {"code": "server_error", "message": message}}}),
            serde_json::json!({"error": {"type": "server_error", "code": null, "message": message}}),
        ] {
            assert_eq!(category(event.clone()), ErrorCategory::ServiceUnavailable, "{event}");
        }
        let limited = serde_json::json!({"type": "error", "code": "rate_limit_exceeded", "message": "Slow down."});
        assert_eq!(category(limited), ErrorCategory::RateLimit);

        for code in ["insufficient_quota", "invalid_prompt"] {
            let event = serde_json::json!({"type": "error", "code": code, "message": "No."});
            assert!(!category(event).is_retryable(), "{code}");
        }
    }

    #[test]
    fn extract_openai_error_message() {
        let body = r#"{"error":{"message":"Model not found","type":"invalid_request_error"}}"#;
        assert_eq!(extract_human_error_message(body), "Model not found");
    }

    #[test]
    fn extract_detail_field() {
        let body = r#"{"detail":"The 'gpt-5.4' model is not supported with this method."}"#;
        assert_eq!(extract_human_error_message(body), "The 'gpt-5.4' model is not supported with this method.");
    }

    #[test]
    fn extract_huggingface_error_string() {
        let body = r#"{"error":"Model is currently loading"}"#;
        assert_eq!(extract_human_error_message(body), "Model is currently loading");
    }

    #[test]
    fn extract_top_level_message() {
        let body = r#"{"message":"Unauthorized access"}"#;
        assert_eq!(extract_human_error_message(body), "Unauthorized access");
    }

    #[test]
    fn extract_gemini_status() {
        let body = r#"{"error":{"status":"PERMISSION_DENIED","code":403}}"#;
        assert_eq!(extract_human_error_message(body), "PERMISSION_DENIED");
    }

    #[test]
    fn extract_falls_back_to_raw_body() {
        let body = "Internal Server Error";
        assert_eq!(extract_human_error_message(body), body);
    }

    #[test]
    fn extract_falls_back_for_unknown_json_schema() {
        let body = r#"{"code":500,"status":"error"}"#;
        assert_eq!(extract_human_error_message(body), body);
    }

    // --- authentication_error_message (via parse_api_error) ---

    #[test]
    fn stepfun_401_includes_platform_url_and_no_cli_hint() {
        let err = parse_api_error(
            "StepFun",
            reqwest::StatusCode::UNAUTHORIZED,
            &HeaderMap::new(),
            r#"{"error":{"message":"Incorrect API key provided"}}"#,
        );
        match err {
            LLMError::Authentication { message, .. } => {
                assert!(message.contains("https://platform.stepfun.com"), "missing platform URL: {message}");
                assert!(!message.contains("/secret add"), "raw error should not embed CLI hint: {message}");
            }
            _ => panic!("expected Authentication error, got: {err:?}"),
        }
    }

    #[test]
    fn moonshot_401_includes_platform_url_and_no_cli_hint() {
        let err = parse_api_error(
            "Moonshot",
            reqwest::StatusCode::UNAUTHORIZED,
            &HeaderMap::new(),
            r#"{"error":{"message":"Invalid API key"}}"#,
        );
        match err {
            LLMError::Authentication { message, .. } => {
                assert!(
                    message.contains("https://platform.kimi.ai/console/api-keys"),
                    "missing platform URL: {message}"
                );
                assert!(!message.contains("/secret add"), "raw error should not embed CLI hint: {message}");
            }
            _ => panic!("expected Authentication error, got: {err:?}"),
        }
    }

    #[test]
    fn qwen_401_includes_platform_url_and_no_cli_hint() {
        let err = parse_api_error(
            "Qwen",
            reqwest::StatusCode::UNAUTHORIZED,
            &HeaderMap::new(),
            r#"{"error":{"message":"Invalid API key"}}"#,
        );
        match err {
            LLMError::Authentication { message, .. } => {
                assert!(message.contains("https://dashscope.console.aliyun.com"), "missing platform URL: {message}");
                assert!(!message.contains("/secret add"), "raw error should not embed CLI hint: {message}");
            }
            _ => panic!("expected Authentication error, got: {err:?}"),
        }
    }

    #[test]
    fn openai_401_has_generic_auth_message() {
        let err = parse_api_error(
            "OpenAI",
            reqwest::StatusCode::UNAUTHORIZED,
            &HeaderMap::new(),
            r#"{"error":{"message":"Incorrect API key provided"}}"#,
        );
        match err {
            LLMError::Authentication { message, .. } => {
                assert!(message.contains("authentication failed"), "missing auth prefix: {message}");
                assert!(message.contains("Incorrect API key provided"));
            }
            _ => panic!("expected Authentication error, got: {err:?}"),
        }
    }
}
