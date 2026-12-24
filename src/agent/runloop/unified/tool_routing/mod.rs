#![allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
mod approval_cache;
mod approval_persistence;
mod approval_policy;
mod external_permission;
mod hook_messages;
mod permission_events;
mod permission_prompt;
pub(crate) use external_permission::prompt_external_tool_permission;
mod preflight;
mod shell_approval;
use anyhow::Result;
use std::borrow::Cow;
use std::fmt::Write;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{Notify, RwLock};

use serde_json::Value;
use vtcode_core::acp::{PermissionGrant, ToolPermissionCache};
use vtcode_core::command_safety::parse_bash_lc_commands;
use vtcode_core::config::PermissionsConfig;
use vtcode_core::config::constants::tools;
use vtcode_core::config::loader::ConfigManager;
use vtcode_core::exec::events::PermissionDecision;
use vtcode_core::exec_policy::AskForApproval;
use vtcode_core::hooks::{
    LifecycleHookEngine, PermissionDecisionBehavior, PermissionDecisionScope, PreToolHookDecision,
};
use vtcode_core::permissions::{
    PermissionRequest, PermissionRequestKind, ResolvedPermissionDecision, build_permission_request,
    evaluate_effective_permissions, evaluate_permissions,
};
use vtcode_core::tool_policy::ToolPolicy;
use vtcode_core::tools::registry::{ToolPermissionDecision, ToolRegistry};
use vtcode_core::tools::tool_intent::is_command_run_tool_call;
use vtcode_core::tools::{JustificationExtractor, ToolRiskScorer};
use vtcode_tui_runtime::interfaces::ui::UiSession;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use crate::agent::runloop::unified::auto_permission::{AutoPermissionReviewDecision, review_tool_call};
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::run_loop_context::AutoPermissionRuntimeContext;
use crate::agent::runloop::unified::state::SessionStats;

use super::state::CtrlCState;
use approval_cache::{
    cache_key, permanent_web_fetch_cache_keys, record_approval_blocking, session_approval_cache_keys,
};
use approval_persistence::{persist_shell_approval_prefix_rule, persisted_shell_approval};
use approval_policy::{approval_policy_rejects_prompt, build_tool_risk_context};
use hook_messages::render_hook_messages;
use permission_events::{emit_permission_requested, emit_permission_resolved};
use permission_prompt::{
    extract_shell_approval_command_words, extract_shell_permission_scope_signature, prompt_tool_permission,
    split_command_words_on_operators,
};
use preflight::handle_policy_denied;
use shell_approval::{
    approval_learning_target, exact_shell_approval_target, persistent_approval_target, tool_display_labels,
};

const MAX_PERMISSION_HOOK_UPDATES: usize = 64;
const MAX_PERMISSION_UPDATE_RULES: usize = 128;
const MAX_SEGMENTED_APPROVAL_KEYS: usize = 5;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitlDecision {
    Approved,
    ApprovedSession,
    ApprovedPermanent,
    Denied,
    DeniedOnce,
    Enable,
    Exit,
    Interrupt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToolPermissionFlow {
    Approved { updated_args: Option<Value> },
    Denied,
    Blocked { reason: String },
    Exit,
    Interrupted,
}

enum AutoPermissionPermissionOutcome {
    Allow,
    Block,
    PromptFallback,
    AbortHeadless { reason: String },
}

fn bounded_permission_updates<'a>(
    updates: &'a [vtcode_core::hooks::PermissionUpdateRequest],
    messages: &mut Vec<vtcode_core::hooks::HookMessage>,
) -> &'a [vtcode_core::hooks::PermissionUpdateRequest] {
    if updates.len() <= MAX_PERMISSION_HOOK_UPDATES {
        return updates;
    }

    messages.push(vtcode_core::hooks::HookMessage::warning(format!(
        "PermissionRequest hook returned {} updates; only the first {} were applied.",
        updates.len(),
        MAX_PERMISSION_HOOK_UPDATES
    )));
    &updates[..MAX_PERMISSION_HOOK_UPDATES]
}

fn bounded_permission_rules<'a, T>(
    field: &str,
    rules: &'a [T],
    messages: &mut Vec<vtcode_core::hooks::HookMessage>,
) -> &'a [T] {
    if rules.len() <= MAX_PERMISSION_UPDATE_RULES {
        return rules;
    }

    messages.push(vtcode_core::hooks::HookMessage::warning(format!(
        "PermissionRequest hook returned {} rules for `{field}`; only the first {} were applied.",
        rules.len(),
        MAX_PERMISSION_UPDATE_RULES
    )));
    &rules[..MAX_PERMISSION_UPDATE_RULES]
}

async fn persisted_approval_hit_key(
    tool_registry: &ToolRegistry,
    primary_target: &shell_approval::ApprovalLearningTarget,
    exact_shell_target: Option<&shell_approval::ApprovalLearningTarget>,
) -> Option<String> {
    // Check every key the target contributes: the exact invocation first, then
    // any learned family key. A persisted family key (e.g. a safe `awk` read
    // family) auto-approves equivalent safe invocations whose exact arguments
    // differ. The candidate's family is only attached when
    // `learned_shell_pattern` proved it read-only, so a mutating sibling can
    // never match.
    for (key, _) in primary_target.iter_keys() {
        if tool_registry.has_persisted_approval(key).await {
            return Some(key.to_string());
        }
    }

    // A persisted parent-domain grant (`web_fetch:example.com`) covers every
    // subdomain of that domain, so check it after the exact/pattern keys.
    if let Some(parent_key) = &primary_target.parent_domain_key
        && tool_registry.has_persisted_approval(parent_key).await
    {
        return Some(parent_key.clone());
    }

    let exact_target = exact_shell_target?;
    tool_registry
        .has_persisted_approval(&exact_target.approval_key)
        .await
        .then(|| exact_target.approval_key.clone())
}

async fn persist_approval_cache_key(
    tool_registry: &ToolRegistry,
    tool_name: &str,
    approval_key: &str,
    log_message: &str,
) {
    if let Err(err) = tool_registry.persist_approval_cache_key(approval_key).await {
        tracing::warn!(
            tool = %tool_name,
            approval_key = %approval_key,
            error = %err,
            message = %log_message,
            "Failed to persist approval cache key"
        );
    }
}

/// Persist an approval key and, when it carries the default permission scope,
/// its scope-less variant too. Older cache entries predate scope suffixes, so
/// writing both forms keeps lookups working across the legacy boundary.
async fn persist_approval_key_with_default_scope(
    tool_registry: &ToolRegistry,
    tool_name: &str,
    approval_key: &str,
    log_message: &str,
) {
    persist_approval_cache_key(tool_registry, tool_name, approval_key, log_message).await;
    if let Some(no_scope_key) = strip_default_scope_suffix(approval_key) {
        persist_approval_cache_key(tool_registry, tool_name, no_scope_key, log_message).await;
    }
}

/// Context for tool permission checks to reduce argument count
pub(crate) struct ToolPermissionsContext<'a, S: UiSession + ?Sized> {
    pub tool_registry: &'a ToolRegistry,
    pub renderer: &'a mut AnsiRenderer,
    pub handle: &'a InlineHandle,
    pub session: &'a mut S,
    pub active_thread_label: Option<&'a str>,
    pub default_placeholder: Option<String>,
    pub ctrl_c_state: &'a Arc<CtrlCState>,
    pub ctrl_c_notify: &'a Arc<Notify>,
    pub hooks: Option<&'a LifecycleHookEngine>,
    pub justification: Option<&'a vtcode_core::tools::ToolJustification>,
    pub approval_recorder: Option<&'a vtcode_core::tools::ApprovalRecorder>,
    pub decision_ledger: Option<&'a Arc<RwLock<vtcode_core::core::decision_tracker::DecisionTracker>>>,
    pub tool_permission_cache: Option<&'a Arc<RwLock<ToolPermissionCache>>>,
    pub permissions_state: Option<&'a Arc<RwLock<PermissionsConfig>>>,
    pub active_agent_permissions: Option<&'a vtcode_config::core::permissions::AgentPermissionsConfig>,
    pub approval_policy: AskForApproval,
    pub skip_confirmations: bool,
    pub permissions_config: Option<&'a PermissionsConfig>,
    pub auto_permission_runtime: Option<AutoPermissionRuntimeContext<'a>>,
    pub session_stats: Option<&'a mut SessionStats>,
    /// Justification from the safety gateway when it flagged this call as
    /// requiring approval. Folded into the HITL prompt trigger so that
    /// high-risk implicit-allow tools (auto-approved by the low-risk heuristic)
    /// still get gated by the gateway's risk/destructive assessment.
    pub safety_approval_justification: Option<String>,
    /// Optional event emitter for permission request/resolved telemetry.
    pub harness_emitter: Option<&'a HarnessEventEmitter>,
}

mod decisions;

mod flow;

use flow::resolve_tool_permission_flow;

use decisions::{
    apply_permission_hook_updates, approve_tool_permission_no_cache, auto_permission_safe_builtin_allow,
    build_permission_suggestions, finalize_permission_decision, map_permission_decision, policy_evaluation_name,
    resolve_auto_permission, resolve_permission_decision, reuse_saved_approval, should_allow_without_prompt,
    strip_default_scope_suffix,
};
#[cfg(test)]
use decisions::{persist_segment_approval_cache_keys, persisted_segment_approval_hit_key};

/// Outcome of the PreToolUse hook phase.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PreToolHookPhaseResult {
    /// A hook denied the tool call; downstream checks must refuse it.
    Deny,
    /// Hooks allowed or did not decide; carries rewritten args (if any) and
    /// whether a hook requested the mandatory prompt path.
    Proceed {
        rewritten_args: Option<Value>,
        requires_prompt: bool,
    },
}

/// Run the PreToolUse hook phase, surfacing Deny decisions explicitly so
/// callers can refuse the tool call.
pub(crate) async fn run_pre_tool_hook_phase(
    hooks: Option<&LifecycleHookEngine>,
    renderer: &mut AnsiRenderer,
    tool_name: &str,
    tool_args: Option<&Value>,
    tool_call_id: Option<&str>,
) -> Result<PreToolHookPhaseResult> {
    let mut rewritten: Option<Value> = None;
    let mut requires_prompt = false;
    if let Some(hooks) = hooks {
        match hooks.run_pre_tool_use(tool_name, tool_args, tool_call_id).await {
            Ok(outcome) => {
                render_hook_messages(renderer, &outcome.messages)?;
                rewritten = outcome.updated_input;
                match outcome.decision {
                    PreToolHookDecision::Allow => {}
                    PreToolHookDecision::Deny => return Ok(PreToolHookPhaseResult::Deny),
                    PreToolHookDecision::Ask => requires_prompt = true,
                    PreToolHookDecision::Continue => {}
                }
            }
            Err(err) => {
                renderer.line(MessageStyle::Error, &format!("Failed to run pre-tool hooks: {err}"))?;
            }
        }
    }
    Ok(PreToolHookPhaseResult::Proceed { rewritten_args: rewritten, requires_prompt })
}

/// Run the PreToolUse hook phase and return the phase result for
/// [`ensure_tool_permission_with_call_id`]. The tool pipeline calls this
/// before safety validation so the gateway evaluates rewritten arguments,
/// then forwards the result into the permission flow.
pub(crate) async fn pipeline_pre_tool_hooks(
    hooks: Option<&LifecycleHookEngine>,
    renderer: &mut AnsiRenderer,
    tool_name: &str,
    args_val: &Value,
    tool_call_id: &str,
) -> Result<Option<PreToolHookPhaseResult>> {
    let phase = run_pre_tool_hook_phase(hooks, renderer, tool_name, Some(args_val), Some(tool_call_id)).await?;
    Ok(Some(phase))
}

/// Runs the full permission flow for a tool call.
///
/// `pipeline_pre_tool_hook_result` carries the PreToolUse hook phase result
/// when the caller (the tool pipeline) already ran it before safety
/// validation, so hooks see exactly one invocation per call and the safety
/// gateway evaluates the rewritten arguments. Pass `None` when the caller has
/// not run the hook phase.
pub(crate) async fn ensure_tool_permission_with_call_id<S: UiSession + ?Sized>(
    ctx: ToolPermissionsContext<'_, S>,
    tool_name: &str,
    tool_args: Option<&Value>,
    tool_call_id: Option<&str>,
    pipeline_pre_tool_hook_result: Option<PreToolHookPhaseResult>,
) -> Result<ToolPermissionFlow> {
    let tool_registry = ctx.tool_registry;
    let flow =
        resolve_tool_permission_flow(ctx, tool_name, tool_args, tool_call_id, pipeline_pre_tool_hook_result).await;
    // Only an approved call may leave a `load_skill` content pin behind.
    if tool_name == tools::LOAD_SKILL && !matches!(flow, Ok(ToolPermissionFlow::Approved { .. })) {
        tool_registry.clear_skill_approval();
    }
    flow
}
