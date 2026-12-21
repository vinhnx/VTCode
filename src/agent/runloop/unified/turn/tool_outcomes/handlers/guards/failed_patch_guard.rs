//! Guard for retrying an `apply_patch` that already failed this turn.
//!
//! A patch that failed against unchanged content cannot succeed when
//! re-emitted byte-for-byte, yet models routinely retry it unchanged
//! (observed 410 exact-duplicate calls in one session, every patch
//! failure immediately retried before any read). Block the identical
//! retry pre-execution and direct the model to the fresh-read recovery
//! path instead of burning a full round-trip on a doomed patch.

use serde_json::Value;
use std::path::PathBuf;
use vtcode_core::config::constants::tools as tool_names;

use super::super::ValidationResult;
use super::common::{extract_read_path, is_read_action, push_guard_failure_messages};
use crate::agent::runloop::unified::turn::context::TurnProcessingContext;

/// Paths whose fresh content a successful call just exposed to the model.
///
/// Only genuine reads count: `read_file`, `unified_file` reads, and bounded
/// `sed -n 'a,bp'` shell ranges (the shell form of a recovery read). Other
/// non-mutating successes (e.g. `code_search` with a `path` arg) do not
/// refresh the model's view of the file and must not clear a recorded
/// patch failure.
pub(crate) fn refreshed_read_paths(canonical_tool_name: &str, args: &Value) -> Vec<PathBuf> {
    if is_read_action(canonical_tool_name, args) {
        return extract_read_path(args).map(PathBuf::from).into_iter().collect();
    }
    if canonical_tool_name == tool_names::EXEC_COMMAND {
        if let Ok(Some(parts)) = vtcode_core::tools::command_args::command_words(args) {
            if let [command, option, _script, path] = parts.as_slice() {
                if command == "sed" && option == "-n" {
                    return vec![PathBuf::from(path)];
                }
            }
        }
    }
    Vec::new()
}

/// Bounded signature for an `apply_patch` call: target path plus a hash of
/// the full patch text, so distinct patches to the same file never collide
/// while identical retries always match.
pub(crate) fn failed_patch_signature(canonical_tool_name: &str, args: &Value) -> Option<String> {
    if canonical_tool_name != tool_names::APPLY_PATCH {
        return None;
    }
    let patch = args
        .get("input")
        .or_else(|| args.get("patch"))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())?;
    // Real apply_patch args carry no top-level `path`; the targets live in
    // the patch payload. Embed them so the read/write forget can match.
    let targets = vtcode_core::tools::mutation_target_paths(canonical_tool_name, args);
    let path = if !targets.is_empty() {
        targets.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join(",")
    } else {
        args.get("path").and_then(Value::as_str).unwrap_or_default().to_string()
    };
    Some(format!("apply_patch::{path}::{}", vtcode_commons::utils::calculate_sha256(patch.as_bytes())))
}

/// Record a failed `apply_patch` execution so the identical retry is
/// blocked by [`enforce_failed_patch_retry_guard`]. Called from the
/// failure path; successes never record.
pub(crate) fn record_failed_patch_attempt(
    ctx: &mut TurnProcessingContext<'_>,
    canonical_tool_name: &str,
    args: &Value,
) {
    if let Some(signature) = failed_patch_signature(canonical_tool_name, args) {
        ctx.harness_state.record_failed_patch_signature(signature);
    }
}

/// Enforce the failed-patch retry guard.
///
/// Returns `Some(ValidationResult::Blocked)` when the identical patch
/// already failed this turn, or `None` when the call may proceed.
pub(crate) fn enforce_failed_patch_retry_guard(
    ctx: &mut TurnProcessingContext<'_>,
    tool_call_id: &str,
    canonical_tool_name: &str,
    args: &Value,
) -> Option<ValidationResult> {
    let signature = failed_patch_signature(canonical_tool_name, args)?;
    if ctx.harness_state.failed_patch_signatures.contains(&signature) {
        let error_content = super::super::super::execution_result::build_error_content(
            "This exact apply_patch already failed in this turn against unchanged content; retrying it unchanged cannot succeed. Read the file fresh (the recovery read is allowed past the read cap) and re-issue the patch from the actual lines.".to_string(),
            None,
            None,
            "failed_patch_retry",
        )
        .to_string();
        let block_reason =
            "Failed-patch guard stopped an identical apply_patch retry; a fresh read is required before re-issuing."
                .to_string();
        push_guard_failure_messages(ctx, tool_call_id, canonical_tool_name, error_content, &block_reason);
        return Some(ValidationResult::Blocked);
    }
    None
}
