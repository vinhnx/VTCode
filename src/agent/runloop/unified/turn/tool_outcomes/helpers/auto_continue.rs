//! Auto-continue directives: tracker, recoverable-block, and plan-mode follow-ups.

use super::*;

/// Build the model-facing auto-continue follow-up for incomplete tracker work.
pub(crate) const TRACKER_CONTINUE_FOLLOW_UP_PREFIX: &str = "The task tracker still has incomplete steps:";

pub(crate) fn tracker_continue_follow_up(incomplete: &[String]) -> String {
    let joined = incomplete.join(", ");
    format!(
        "{TRACKER_CONTINUE_FOLLOW_UP_PREFIX} {joined}. This follow-up is the harness resuming \
         the work, so no user reply is needed. The next step is to continue with the next incomplete step \
         using tools and update task_tracker as steps complete. A status-only recap does not advance the \
         tracker. The turn can end when the tracker is complete, or when a user decision or a \
         permission/policy block stops progress."
    )
}

/// Stable opening for recoverable blocked-end auto-continue when no tracker
/// items remain (or none were created). Session evidence: build/auto turns
/// ending with recovery fallback / blocked-tool fuse parked at `Continue…`.
pub(crate) const RECOVERABLE_BLOCKED_CONTINUE_FOLLOW_UP_PREFIX: &str =
    "The previous turn ended on a recoverable block:";

pub(crate) fn recoverable_blocked_continue_follow_up(reason: &str) -> String {
    format!(
        "{RECOVERABLE_BLOCKED_CONTINUE_FOLLOW_UP_PREFIX} {reason} This follow-up is the harness resuming \
         the work, so no user reply is needed. Retry the requested work with tools; if a policy block \
         repeated, switch to a read-only approach or ask the user. A status-only recap does not advance \
         the work. The turn can end when the request is complete, or when a user decision or a \
         permission/policy block stops progress."
    )
}

pub(crate) fn recoverable_blocked_auto_continue_directive(reason: &str) -> String {
    format!(
        "Blocked-end auto-continue: the harness queued this turn after a recoverable block ({reason}). \
         No user reply is needed. Resume the original request; do not restate a status recap as the answer."
    )
}

/// Label of the system directive paired with a session-resume tracker continuation.
pub(crate) const TRACKER_RESUME_DIRECTIVE_LABEL: &str = "Resume continuation";
/// Label of the system directive paired with an in-session tracker auto-continue.
pub(crate) const TRACKER_AUTO_CONTINUE_DIRECTIVE_LABEL: &str = "Tracker auto-continue";

/// System directive paired with a queued tracker continuation. Both the
/// session-resume and in-session paths share this wording so the stated
/// consequence (the harness resumed; a recap does not advance the tracker)
/// cannot drift between them.
pub(crate) fn tracker_continue_directive(label: &str, incomplete: &[String]) -> String {
    format!(
        "{label}: task_tracker still has incomplete steps: {}. The harness queued this continuation, so no \
         user reply is needed. The next step is the next concrete tracker step; a status-only recap does not \
         advance the tracker while work remains.",
        incomplete.join(", ")
    )
}

/// Recoverable blocked-reason shapes for tracker continuation. Planning uses
/// its persisted typed outcome and request allowance instead of diagnostics.
pub(crate) const RECOVERABLE_BLOCK_ALLOW_TOKENS: &[&str] = &[
    "recovery fallback",
    "recovery could not confirm",
    "recovery exhausted",
    "recovery was exhausted",
    // Retain compatibility with stored recovery handoffs in tracker history.
    "did not produce an approval-ready plan",
    "reached the safety cap",
    "safety cap",
    "preview budget",
    "tool preview budget",
    "tool loop budget",
    "tool loop",
    "tool follow-up",
    "tool-free recovery",
    "wall clock",
    "wall-clock",
    "blocked due to repeated",
    "blocked after repeated",
    "without a harness-visible final assistant response",
    "blocked tool-call limit",
    "recovery tool-call limit",
    "consecutive blocked calls",
    "tool-call safety limit",
    "max tool",
    "read cap",
    "budget exhausted",
    "budget ran out",
];

fn matches_recoverable_block_shape(lower: &str) -> bool {
    RECOVERABLE_BLOCK_ALLOW_TOKENS.iter().any(|token| lower.contains(token))
}

fn contains_any_token(lower: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|token| lower.contains(token))
}

/// Deny tokens for tracker auto-continue.
/// They mirror production blocked-reason constants and true-handoff vocabulary:
/// `RECOVERY_CONTRACT_VIOLATION_REASON` ("final tool-free synthesis pass" /
/// "attempted more tool calls"), `PENDING_VERIFICATION_BLOCK_REASON`
/// ("verification is still pending"), `POST_TOOL_CONTEXT_COMPACTION_FAILED_REASON`
/// ("compaction could not reduce"), and UNMATCHED_TOOL_RESULT. Known production
/// reasons are decided by `turn_loop::KNOWN_BLOCK_REASONS`; these tokens decide
/// stored and enriched reasons, and `substring_classifier_agrees_with_the_table`
/// fails when a constant's wording drifts away from them.
const RECOVERABLE_BLOCK_BASE_DENY_TOKENS: &[&str] = &[
    "permission",
    "user input",
    "request_user_input",
    "interview",
    "verification is still pending",
    "unverified assistant responses",
    "anti-blind",
    "verification checkpoint",
    "verification gate",
    "compaction could not reduce",
    "unmatched tool result",
    "attempted more tool calls",
    "final tool-free synthesis pass",
];

/// Tracker auto-continue deny tokens beyond [`RECOVERABLE_BLOCK_BASE_DENY_TOKENS`].
const TRACKER_AUTO_CONTINUE_EXTRA_DENY_TOKENS: &[&str] = &[
    "safety fuse",
    "manual intervention",
    "context exceeded",
    "stale recovery state",
    "awaiting approval",
    "approval-ready plan remains",
];

/// Budget-only verification block: `verification is still pending` caused by
/// wall-clock or loop budget exhaustion (fresh turn gets fresh execution
/// budget, so a verifier can run). Other verification blocks (failing
/// verifier, safety, permission) stay terminal.
pub(crate) fn is_budget_exhausted_verification_block(lower: &str) -> bool {
    lower.contains("verification is still pending")
        && (lower.contains("wall-clock budget")
            || lower.contains("tool loop budget")
            || lower.contains("budget exhausted")
            || lower.contains("budget ran out"))
}

/// Hard-handoff signals that veto a budget-exhausted verification auto-retry.
/// Compound reasons cannot auto-queue past a permission/interview wait.
/// `extra_deny` carries the tracker's additional terminal handoff tokens.
fn verification_block_has_hard_deny(lower: &str, extra_deny: &[&str]) -> bool {
    RECOVERABLE_BLOCK_BASE_DENY_TOKENS
        .iter()
        .filter(|token| {
            !matches!(
                **token,
                "verification is still pending"
                    | "unverified assistant responses"
                    | "anti-blind"
                    | "verification checkpoint"
                    | "verification gate"
            )
        })
        .chain(extra_deny.iter())
        .any(|token| lower.contains(token))
}

pub(crate) fn is_pending_verification_block(reason: &str) -> bool {
    reason.contains(crate::agent::runloop::unified::turn::turn_loop::PENDING_VERIFICATION_BLOCK_REASON)
        || reason
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("verification is still pending:")
}

/// Verification recovery owns its separate turn/failure limits. Pending-gate
/// wording must not veto it, but genuine policy and user handoffs still win.
pub(crate) fn verification_block_allows_auto_recovery(reason: &str, final_text: &str) -> bool {
    use vtcode_core::core::agent::completion;

    is_pending_verification_block(reason)
        && !verification_block_has_hard_deny(&reason.to_ascii_lowercase(), TRACKER_AUTO_CONTINUE_EXTRA_DENY_TOKENS)
        && !completion::tracker_final_text_is_policy_handoff(final_text)
        && !completion::tracker_final_text_requires_user_input(final_text)
}
/// Whether a blocked/completed turn reason is recoverable for tracker auto-queue
/// (budget/preview/tool-free recovery) rather than a user-input handoff.
///
/// Matches **production blocked-reason constants** (turn_loop / post_tool
/// recovery), not paraphrases. Unknown / missing reasons are not auto-queued
/// when the turn did not complete.
pub(crate) fn tracker_auto_continue_is_recoverable_block(reason: Option<&str>) -> bool {
    // A hard per-turn budget stop is a handoff, not permission to start the
    // same work again with a fresh budget. Explicit user input can resume it.
    if reason.is_some_and(|reason| {
        crate::agent::runloop::unified::run_loop_context::budget_exhaustion_cause(reason).is_some()
    }) {
        return false;
    }
    // A provider refusal is terminal for the refused request: resending it is
    // refused again. Checked before the substring classifiers because the
    // notice may quote provider or response text containing any token.
    if reason.is_some_and(refusal::is_refusal_notice) {
        return false;
    }
    let Some(reason) = reason else {
        // Only used when the outer gate already marked the turn Completed.
        // Blocked { reason: None } must not auto-queue.
        return false;
    };
    // The harness's own reasons carry their intended decision; only unknown
    // or enriched text needs the substring tokens below.
    if let Some(kind) = crate::agent::runloop::unified::turn::turn_loop::known_block_kind(reason) {
        return kind == crate::agent::runloop::unified::turn::turn_loop::BlockKind::Recoverable;
    }
    substring_block_is_recoverable(reason)
}

/// Substring classification for blocked reasons the typed table does not
/// decide: stored reasons from older sessions, enriched compound reasons, and
/// reasons quoting other text. Fail-closed: any deny token wins.
pub(crate) fn substring_block_is_recoverable(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    // Budget-exhausted verification blocks can resume on a fresh turn with
    // fresh execution budget. Still deny when harder handoff signals are
    // present (permission / safety / compaction / contract violation).
    if is_budget_exhausted_verification_block(&reason) {
        return !verification_block_has_hard_deny(&reason, TRACKER_AUTO_CONTINUE_EXTRA_DENY_TOKENS);
    }
    // Deny production constants that must never auto-queue (true handoffs).
    // RECOVERY_CONTRACT_VIOLATION_REASON: "...final tool-free synthesis pass...attempted more tool calls."
    // PENDING_VERIFICATION_BLOCK_REASON: "...verification is still pending."
    // POST_TOOL_CONTEXT_COMPACTION_FAILED_REASON: "context exceeded...compaction could not reduce"
    // STALE_APPROVED_PLAN_PAUSE_BLOCK_REASON: "stale recovery state"
    // UNMATCHED_TOOL_RESULT / planning interview-approval handoffs / permission / safety fuse.
    if contains_any_token(&reason, RECOVERABLE_BLOCK_BASE_DENY_TOKENS)
        || contains_any_token(&reason, TRACKER_AUTO_CONTINUE_EXTRA_DENY_TOKENS)
    {
        return false;
    }
    matches_recoverable_block_shape(&reason)
}

/// Pure gate for outer-loop tracker auto-continue after a turn end.
///
/// `auto_continue_enabled` is the raw kill-switch (do not pre-AND
/// `planning_active` — this gate owns that check).
/// `final_text_is_safety_handoff` is true when the turn's final assistant
/// text is a permission/policy/safety handoff — those never auto-queue, even
/// on `Completed` ends with incomplete tracker work.
/// `final_text_requires_user_input` is true when the final text asks the user
/// a genuine question/decision — Completed ends must not auto-queue past the ask.
///
/// Completed turns require incomplete tracker work. Recoverable **blocked**
/// ends continue even without tracker items: session evidence shows
/// recovery-fallback and blocked-tool fuse turns parking at the user
/// `Continue…` prompt in build/auto when no tracker is active.
pub(crate) fn should_queue_tracker_auto_continue(
    auto_continue_enabled: bool,
    planning_active: bool,
    turn_completed: bool,
    blocked_reason: Option<&str>,
    is_verification_block: bool,
    incomplete_items: Option<&[String]>,
    cross_turn_turns: u8,
    final_text_is_safety_handoff: bool,
    final_text_requires_user_input: bool,
) -> bool {
    if !auto_continue_enabled || planning_active || cross_turn_turns == 0 {
        return false;
    }
    if final_text_is_safety_handoff || final_text_requires_user_input {
        return false;
    }
    if turn_completed {
        return incomplete_items.is_some_and(|items| !items.is_empty());
    }
    if blocked_reason.is_none() {
        return false;
    }
    if is_verification_block {
        // The dedicated verifier-first path owns its smaller cross-turn and
        // consecutive-failure limits, including budget-only verification ends.
        return false;
    }
    tracker_auto_continue_is_recoverable_block(blocked_reason)
}

/// Pure gate for resume auto-queue of incomplete tracker work.
pub(crate) fn should_queue_tracker_resume_continuation(
    auto_continue_enabled: bool,
    tracker_adoption_allowed: bool,
    cross_turn_turns: u8,
    incomplete_items: Option<&[String]>,
) -> bool {
    auto_continue_enabled
        && tracker_adoption_allowed
        && cross_turn_turns > 0
        && incomplete_items.is_some_and(|items| !items.is_empty())
}

/// Runtime gates for an automatic planning continuation. Cross-turn queue
/// consumption remains caller-owned; zero disables automatic continuation.
#[derive(Clone, Copy)]
pub(crate) struct PlanningAutoContinueGates {
    pub enabled: bool,
    pub planning_active: bool,
    pub plan_ready_for_approval: bool,
    pub turn_completed: bool,
    pub verification_blocked: bool,
    pub refused: bool,
    pub hard_budget_exhausted: bool,
    pub stop_requested: bool,
    pub cross_turn_turns: u8,
}

/// Continue only admitted synthesis/repair work with shared allowance left.
/// Diagnostic wording cannot authorize a continuation or cross a human gate.
pub(crate) fn should_queue_plan_mode_auto_continue(
    recovery: &vtcode_core::exec::events::planning::PlanningRecoverySnapshot,
    gates: PlanningAutoContinueGates,
) -> bool {
    use vtcode_core::exec::events::planning::PlanningOutcome;
    gates.enabled
        && gates.planning_active
        && !gates.plan_ready_for_approval
        && !gates.turn_completed
        && !gates.verification_blocked
        && !gates.refused
        && !gates.hard_budget_exhausted
        && !gates.stop_requested
        && gates.cross_turn_turns > 0
        && matches!(recovery.outcome, PlanningOutcome::Synthesizing | PlanningOutcome::Repairing)
        && recovery.requests_used
            < crate::agent::runloop::unified::planning_workflow::recovery_state::MAX_PLANNING_RECOVERY_REQUESTS
}

/// User-facing plan progress line (title + phase/status only).
pub(crate) fn plan_progress_line(
    title: &str,
    ready_for_approval: bool,
    open_decisions: usize,
    step_count: usize,
) -> String {
    let label = title.trim();
    let name = if label.is_empty() { None } else { Some(label) };
    if ready_for_approval {
        return match name {
            Some(name) if step_count > 0 => format!("• Plan {name} — ready for approval ({step_count} steps)"),
            Some(name) => format!("• Plan {name} — ready for approval"),
            None if step_count > 0 => format!("• Plan — ready for approval ({step_count} steps)"),
            None => "• Plan — ready for approval".to_string(),
        };
    }
    if open_decisions > 0 {
        return match name {
            Some(name) => format!("• Plan {name} — open decisions: {open_decisions}"),
            None => format!("• Plan — open decisions: {open_decisions}"),
        };
    }
    match name {
        Some(name) => format!("• Plan {name} — research/synthesis"),
        None => "• Plan — research/synthesis".to_string(),
    }
}

/// Stable opening marker for the harness-generated plan-mode auto-continue
/// directive. The planning exit trigger treats any user message carrying this
/// marker as machine-generated (not a genuine user turn), so the two sites
/// must share one literal instead of drifting.
pub(crate) const PLAN_MODE_AUTO_CONTINUE_MARKER: &str = "Plan-mode auto-continue:";

/// Shared tail of every plan-mode continuation message. States the
/// consequence (planning stays read-only, the harness resumed the turn, code
/// changes wait for approval) and the next step. It deliberately contains the
/// stay phrase `continue planning` and no implementation cue, so even without
/// the [`PLAN_MODE_AUTO_CONTINUE_MARKER`] guard it could never read as an
/// exit-and-implement intent.
const PLAN_MODE_CONTINUE_DIRECTIVE_TAIL: &str = "Planning stays active and read-only, so the next step is to continue \
planning: repair the retained draft from saved evidence and specific validator feedback, then emit one compact \
`<proposed_plan>`. Research stays closed during automatic continuation. The harness queued this continuation, \
so no user reply is needed, and code changes wait for plan approval.";

/// Follow-up prompt for plan-mode auto-continue turns.
pub(crate) fn plan_mode_continue_follow_up() -> String {
    format!(
        "{PLAN_MODE_AUTO_CONTINUE_MARKER} no validated persisted plan is ready for approval yet. \
{PLAN_MODE_CONTINUE_DIRECTIVE_TAIL}"
    )
}

/// System directive paired with an in-session plan-mode auto-continue.
pub(crate) fn plan_mode_auto_continue_directive() -> String {
    format!(
        "{PLAN_MODE_AUTO_CONTINUE_MARKER} planning remains active and no validated plan is ready for approval. \
{PLAN_MODE_CONTINUE_DIRECTIVE_TAIL}"
    )
}
