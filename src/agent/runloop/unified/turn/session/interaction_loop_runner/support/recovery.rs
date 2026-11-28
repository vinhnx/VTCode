//! Stalled-turn recovery prompts and fallback payload previews.

use super::*;

pub(crate) fn fallback_args_preview(args: &Value) -> String {
    let serialized = serde_json::to_string(args).unwrap_or_else(|_| "{\"action\":\"list\"}".to_string());
    let mut chars = serialized.chars();
    let mut preview = String::with_capacity(FALLBACK_ARGS_PREVIEW_LIMIT + 3);
    for _ in 0..FALLBACK_ARGS_PREVIEW_LIMIT {
        if let Some(ch) = chars.next() {
            preview.push(ch);
        } else {
            return serialized;
        }
    }
    if chars.next().is_some() {
        preview.push_str("...");
    }
    preview
}

pub(crate) fn stalled_follow_up_recovery_prompt(stall_reason: &str, has_fallback_hint: bool) -> String {
    let clean_stall_reason = stall_reason
        .replace("Tools remain disabled while the recovery response is finalized.", "")
        .replace("Tools remain disabled while the recovery response is finalized", "");
    let clean_stall_reason = clean_stall_reason.trim();
    if has_fallback_hint {
        format!(
            "Continue from the last stalled turn. Stall reason: {clean_stall_reason}. Tools are fully enabled for this turn. Use the recovered fallback hint as the first adjusted strategy, review previous outputs, adjust your approach to avoid the prior blocker, and continue toward the objective."
        )
    } else {
        format!(
            "Continue from the last stalled turn. Stall reason: {clean_stall_reason}. Tools are fully enabled for this turn. Review previous outputs, adjust your approach to avoid the prior blocker, and continue toward the objective."
        )
    }
}

/// Verifier-first resume directive for a stall with the verification gate
/// still pending. Unlike the generic stalled-follow-up directive (which pushes
/// toward a conclusion), this keeps the original task alive: verify the
/// pending edits with the detected project command first, then resume.
/// `default_verifier` should come from `resolve_harness_verifier_command`;
/// `None` names the generic build/test/lint description rather than a
/// command that may not exist in this workspace.
pub(crate) fn stalled_verification_resume_directive(default_verifier: Option<&str>) -> String {
    let verifier = verifier_reference(default_verifier);
    format!(
        "Previous turn stalled with edits still awaiting verification. Run {verifier} with `exec_command`, \
        standalone or as a pure `&&` chain of verifiers, and once it exits 0 resume the original request from where \
        it stalled. {VERIFIER_SHELL_FORM_NOTE} The turn cannot complete while the gate is pending, so a completion \
        claim before a verifier passes ends the turn blocked; a failed verifier grants a bounded number of fix-up \
        edits before the next verification."
    )
}
