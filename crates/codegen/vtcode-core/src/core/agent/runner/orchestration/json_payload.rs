//! Decode the JSON-only structured responses of the harness planner and evaluator.

use anyhow::{Context, Error, Result};
use serde::Deserialize;

/// Hard byte cap on raw model output retained in parse-failure diagnostics.
/// Keeps a full response from inflating a tracing record when the model
/// ignores the JSON-only contract and emits prose.
pub(super) const PLANNER_PARSE_FAILURE_SAMPLE_BYTES: usize = 2_048;

/// Bound a failure sample at the cap, stopping before a multi-byte UTF-8
/// character boundary instead of panicking on a truncated one.
pub(super) fn bounded_failure_sample(text: &str) -> String {
    let end = text.floor_char_boundary(PLANNER_PARSE_FAILURE_SAMPLE_BYTES);
    let marker = if end < text.len() { "…" } else { "" };
    format!("{}{marker}", &text[..end])
}

/// Record why a harness structured response failed to decode. Without a raw
/// sample the stop reason is bare, so serializer drift or an unexpected prose
/// wrapper cannot be diagnosed from `parse planner response` alone.
pub(super) fn redacted_failure_sample(text: &str) -> String {
    // Redact with the shared carry window before applying the smaller display
    // cap, otherwise a secret crossing the cap could leave a raw prefix.
    bounded_failure_sample(&vtcode_commons::sanitizer::sanitize_provider_diagnostic(text.trim()))
}

pub(super) fn log_parse_failure(text: &str, parse_error: &Error) {
    let sample = redacted_failure_sample(text);
    tracing::warn!(sample = %sample, error = %parse_error, "structured harness response failed to parse");
}

pub(super) fn parse_json_response<T>(text: &str) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let parsed = parse_json_payload::<T>(text);
    if let Err(error) = &parsed {
        log_parse_failure(text, error);
    }
    parsed
}

pub(super) fn parse_json_payload<T>(text: &str) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(Error::msg("empty model response"));
    }

    if let Ok(parsed) = serde_json::from_str::<T>(trimmed) {
        return Ok(parsed);
    }

    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    let stripped = stripped.strip_suffix("```").map(str::trim).unwrap_or(stripped);
    serde_json::from_str::<T>(stripped).context("decode json payload")
}
