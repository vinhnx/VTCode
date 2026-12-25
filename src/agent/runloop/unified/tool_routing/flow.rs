//! Staged permission resolution for one tool call.
//!
//! Stage order is the security contract: PreToolUse hook phase, persisted
//! and policy deny gates, permission-decision and full-auto allowlist
//! denies, full-access and inline-HITL approvals, saved-approval reuse and
//! other allow short-circuits, the auto-permission classifier review, then
//! the interactive ask (PermissionRequest hook, risk-scored prompt,
//! finalize). Earlier stages never see later stages' shortcuts.

use std::path::PathBuf;

use super::*;

mod ask;

use ask::{PermissionAskInputs, run_permission_ask};

/// Values the deny gates establish for every later stage.
struct DenyGateData {
    normalized_tool_name: String,
    policy_decision: ToolPermissionDecision,
    permission_decision: ResolvedPermissionDecision,
    permission_request: PermissionRequest,
    current_dir: PathBuf,
    full_auto_allowlist_active: bool,
}

enum DenyGateOutcome {
    Flow(ToolPermissionFlow),
    Proceed(DenyGateData),
}

/// Prompt-trigger flags computed from the deny-gate data.
struct PromptFlags {
    effective_permission_decision: ResolvedPermissionDecision,
    safety_requires_prompt: bool,
    cached_command_approval: bool,
    requires_rule_prompt: bool,
    requires_sandbox_prompt: bool,
    auto_permission_classifier_review: bool,
    can_reuse_saved_approval: bool,
    shell_approval_reason: Option<String>,
    display_labels: shell_approval::ToolDisplayLabels,
    approval_learning_target: shell_approval::ApprovalLearningTarget,
    exact_shell_approval_target: Option<shell_approval::ApprovalLearningTarget>,
    persistent_approval_target: shell_approval::PersistentApprovalTarget,
}

enum AutoReviewOutcome {
    Flow(ToolPermissionFlow),
    Continue { requires_auto_fallback_prompt: bool },
}

/// Resolve one tool call through the staged permission flow.
pub(super) async fn resolve_tool_permission_flow<S: UiSession + ?Sized>(
    ctx: ToolPermissionsContext<'_, S>,
    tool_name: &str,
    tool_args: Option<&Value>,
    tool_call_id: Option<&str>,
    pipeline_pre_tool_hook_result: Option<PreToolHookPhaseResult>,
) -> Result<ToolPermissionFlow> {
    let ToolPermissionsContext {
        tool_registry,
        renderer,
        handle,
        session,
        active_thread_label,
        default_placeholder,
        ctrl_c_state,
        ctrl_c_notify,
        hooks,
        justification,
        approval_recorder,
        decision_ledger,
        tool_permission_cache,
        permissions_state,
        active_agent_permissions,
        approval_policy,
        skip_confirmations,
        permissions_config,
        auto_permission_runtime,
        session_stats,
        safety_approval_justification,
        harness_emitter,
    } = ctx;

    // PreToolUse hooks may rewrite tool input (e.g. wrapping shell commands in
    // an output compressor). When the pipeline already ran the hook phase
    // upstream (for safety-gateway visibility), it passes the phase result
    // here; otherwise we run the phase ourselves.
    let phase = match pipeline_pre_tool_hook_result {
        Some(precomputed) => precomputed,
        None => run_pre_tool_hook_phase(hooks, renderer, tool_name, tool_args, tool_call_id).await?,
    };
    let (hook_rewritten_args, hook_requires_prompt) = match phase {
        PreToolHookPhaseResult::Deny => return Ok(ToolPermissionFlow::Denied),
        PreToolHookPhaseResult::Proceed { rewritten_args, requires_prompt } => (rewritten_args, requires_prompt),
    };

    let effective_args: Option<Value> = match (&hook_rewritten_args, tool_args) {
        (Some(updated), _) => Some(updated.clone()),
        (None, original) => original.cloned(),
    };
    let effective_args =
        effective_args.map(|args| canonical_run_directory(tool_registry.workspace_root(), tool_name, args));
    let tool_args: Option<&Value> = effective_args.as_ref();

    let skill_digest = shell_approval::load_skill_digest(tool_registry, tool_name, tool_args).await;
    shell_approval::pin_skill_approval(tool_registry, tool_name, tool_args, skill_digest.as_deref());
    let cache_key = cache_key(tool_name, tool_args, skill_digest.as_deref());

    let data = match deny_gates(
        tool_registry,
        tool_name,
        tool_args,
        &cache_key,
        tool_permission_cache,
        &mut *renderer,
        handle,
        ctrl_c_state,
        ctrl_c_notify,
        &mut *session,
        skip_confirmations,
        tool_call_id,
        harness_emitter,
        permissions_state,
        permissions_config,
        active_agent_permissions,
    )
    .await?
    {
        DenyGateOutcome::Flow(flow) => return Ok(flow),
        DenyGateOutcome::Proceed(data) => data,
    };

    // Full access is an explicit session opt-in. Keep explicit policy denies,
    // hook denials, and the full-auto tool allowlist above authoritative.
    if tool_registry.sandbox_config().is_full_access() && !data.full_auto_allowlist_active {
        return Ok(approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args).await);
    }

    // `request_user_input` is itself the user-facing HITL surface. In an
    // inline session it must go directly to the wizard instead of being
    // classified as an ordinary `Other` request and stopped by a second
    // generic permission prompt. Explicit policy/permission denies and the
    // full-auto allowlist have already been enforced above.
    if data.normalized_tool_name == tools::REQUEST_USER_INPUT
        && renderer.supports_inline_ui()
        && data.policy_decision == ToolPermissionDecision::Allow
    {
        return Ok(approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args).await);
    }
    let flags = compute_permission_prompt_flags(
        tool_registry,
        tool_name,
        tool_args,
        &data,
        hook_requires_prompt,
        skip_confirmations,
        safety_approval_justification.is_some(),
        tool_permission_cache,
        &cache_key,
        skill_digest.as_deref(),
    )
    .await?;

    if let Some(flow) = permission_allow_shortcuts(
        tool_registry,
        tool_name,
        tool_args,
        &data,
        &flags,
        tool_permission_cache,
        &cache_key,
        &hook_rewritten_args,
    )
    .await
    {
        return Ok(flow);
    }

    let requires_auto_fallback_prompt = match run_auto_permission_stage(
        &mut *renderer,
        tool_registry,
        tool_name,
        tool_args,
        &data,
        &flags,
        permissions_state,
        permissions_config,
        auto_permission_runtime,
        session_stats,
        &hook_rewritten_args,
    )
    .await?
    {
        AutoReviewOutcome::Flow(flow) => return Ok(flow),
        AutoReviewOutcome::Continue { requires_auto_fallback_prompt } => requires_auto_fallback_prompt,
    };

    if let Some(flow) = permission_ask_gates(
        tool_registry,
        tool_name,
        &data,
        &flags,
        skip_confirmations,
        approval_policy,
        requires_auto_fallback_prompt,
        &hook_rewritten_args,
    )
    .await?
    {
        return Ok(flow);
    }

    run_permission_ask(
        PermissionAskInputs {
            renderer,
            handle,
            session,
            hooks,
            approval_recorder,
            decision_ledger,
            justification,
            default_placeholder,
            ctrl_c_state,
            ctrl_c_notify,
            active_thread_label,
            harness_emitter,
        },
        tool_registry,
        tool_name,
        permissions_state,
        tool_permission_cache,
        &data,
        &flags,
        &cache_key,
        tool_call_id,
        tool_args,
        hook_rewritten_args,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "deny gates own the persisted/policy/allowlist checks"
)]
async fn deny_gates<S: UiSession + ?Sized>(
    tool_registry: &ToolRegistry,
    tool_name: &str,
    tool_args: Option<&Value>,
    cache_key: &str,
    tool_permission_cache: Option<&Arc<RwLock<ToolPermissionCache>>>,
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    session: &mut S,
    skip_confirmations: bool,
    tool_call_id: Option<&str>,
    harness_emitter: Option<&HarnessEventEmitter>,
    permissions_state: Option<&Arc<RwLock<PermissionsConfig>>>,
    permissions_config: Option<&PermissionsConfig>,
    active_agent_permissions: Option<&vtcode_config::core::permissions::AgentPermissionsConfig>,
) -> Result<DenyGateOutcome> {
    // Check tool permission cache for persisted denials up front.
    if let Some(cache) = tool_permission_cache {
        let permission_cache = cache.read().await;
        if permission_cache.is_denied(cache_key) || permission_cache.is_denied(tool_name) {
            return Ok(DenyGateOutcome::Flow(ToolPermissionFlow::Denied));
        }
    }

    let normalized_tool_name = tool_args
        .and_then(|args| {
            tool_registry
                .preflight_validate_call(tool_name, args)
                .ok()
                .map(|outcome| outcome.normalized_tool_name)
        })
        .unwrap_or_else(|| tool_name.to_string());

    // Evaluate the tool policy against the intent-qualified name where the
    // tool has distinct permission classes.
    let policy_eval_name = policy_evaluation_name(tool_name, tool_args);
    let policy_decision = tool_registry.evaluate_tool_policy(policy_eval_name.as_ref()).await?;
    if policy_decision == ToolPermissionDecision::Deny {
        if tool_registry.sandbox_config().is_full_access() {
            return Ok(DenyGateOutcome::Flow(ToolPermissionFlow::Denied));
        }
        if let Some(flow) = handle_policy_denied(
            tool_registry,
            tool_name,
            tool_args,
            tool_permission_cache,
            renderer,
            handle,
            ctrl_c_state,
            ctrl_c_notify,
            session,
            skip_confirmations,
            tool_call_id,
            harness_emitter,
        )
        .await?
        {
            return Ok(DenyGateOutcome::Flow(flow));
        }
    }

    let current_dir = tool_registry.workspace_root();
    let permission_request = build_permission_request(current_dir, current_dir, &normalized_tool_name, tool_args);
    let permission_decision = if let Some(state) = permissions_state {
        let permissions_snapshot = state.read().await;
        resolve_permission_decision(
            &permissions_snapshot,
            active_agent_permissions,
            current_dir,
            current_dir,
            &permission_request,
        )
    } else {
        let default_permissions = PermissionsConfig::default();
        resolve_permission_decision(
            permissions_config.unwrap_or(&default_permissions),
            active_agent_permissions,
            current_dir,
            current_dir,
            &permission_request,
        )
    };

    if permission_decision == ResolvedPermissionDecision::Deny {
        return Ok(DenyGateOutcome::Flow(ToolPermissionFlow::Denied));
    }

    let full_auto_allowlist_active = tool_registry.current_full_auto_allowlist().await.is_some();
    if full_auto_allowlist_active && !tool_registry.is_allowed_in_full_auto(&normalized_tool_name).await {
        return Ok(DenyGateOutcome::Flow(ToolPermissionFlow::Denied));
    }
    Ok(DenyGateOutcome::Proceed(DenyGateData {
        normalized_tool_name,
        policy_decision,
        permission_decision,
        permission_request,
        current_dir: current_dir.clone(),
        full_auto_allowlist_active,
    }))
}

#[allow(
    clippy::too_many_arguments,
    reason = "flag computation joins registry, cache, and safety state"
)]
async fn compute_permission_prompt_flags(
    tool_registry: &ToolRegistry,
    tool_name: &str,
    tool_args: Option<&Value>,
    data: &DenyGateData,
    hook_requires_prompt: bool,
    skip_confirmations: bool,
    safety_approval_justification: bool,
    tool_permission_cache: Option<&Arc<RwLock<ToolPermissionCache>>>,
    cache_key: &str,
    skill_digest: Option<&str>,
) -> Result<PromptFlags> {
    let effective_permission_decision =
        if data.full_auto_allowlist_active && data.permission_decision == ResolvedPermissionDecision::Ask {
            ResolvedPermissionDecision::Auto
        } else {
            data.permission_decision
        };
    let requires_protected_write_prompt = data.permission_request.requires_protected_write_prompt();
    let display_labels = tool_display_labels(tool_name, tool_args);
    let approval_learning_target =
        approval_learning_target(&data.normalized_tool_name, tool_args, &display_labels.learning_label, skill_digest);

    // An explicit, skill-scoped permanent approval is the user's own review of
    // that skill's content, so it carries the same authority as an explicit
    // tool Allow. The legacy tool-level key is not skill-scoped and is ignored.
    let skill_approval_persisted = data.normalized_tool_name == tools::LOAD_SKILL
        && shell_approval::is_skill_approval_key(&approval_learning_target.approval_key)
        && tool_registry
            .has_persisted_approval(&approval_learning_target.approval_key)
            .await;
    // An explicit web-fetch domain grant (exact host or parent domain) is the
    // user's own review of that destination, so it satisfies the safety gate
    // the same way an explicit tool Allow does. The grant must name the
    // fetched host or a parent domain of it; the tool-level key never counts.
    let web_fetch_domain_persisted = (data.normalized_tool_name == tools::WEB_FETCH
        || data.normalized_tool_name == tools::FETCH_URL)
        && shell_approval::is_web_fetch_domain_approval_key(&approval_learning_target.approval_key)
        && (tool_registry
            .has_persisted_approval(&approval_learning_target.approval_key)
            .await
            || match &approval_learning_target.parent_domain_key {
                Some(parent_key) => tool_registry.has_persisted_approval(parent_key).await,
                None => false,
            });
    // Auto-approve ("skip confirmations") is the user's standing approval for
    // shell commands in every agent mode, matching the `exec_command` Allow
    // overlay Build/Auto already carry. Explicit denies, the command policy,
    // the sandbox, and safety flags on non-command tools still apply. Decide
    // on the preflight-normalized name only: raw aliases such as `bash` count
    // as runs regardless of args, so they must not widen the exemption.
    let skip_command_confirmation = skip_confirmations
        && !data.full_auto_allowlist_active
        && tool_args.is_some_and(|args| is_command_run_tool_call(&data.normalized_tool_name, args));
    // The safety gateway flagged this call as requiring approval (destructive,
    // network access, etc.). Force a prompt unless the user explicitly set the
    // tool to Allow — explicit Allow means the user already reviewed the risk.
    let safety_requires_prompt = safety_approval_justification
        && data.policy_decision != ToolPermissionDecision::Allow
        && !skill_approval_persisted
        && !web_fetch_domain_persisted
        && !skip_command_confirmation;
    let raw_requires_rule_prompt = hook_requires_prompt
        || data.permission_decision == ResolvedPermissionDecision::Ask
        || requires_protected_write_prompt
        || safety_requires_prompt;

    let persisted_shell_approval = persisted_shell_approval(tool_registry, &data.normalized_tool_name, tool_args).await;

    let mut shell_approval_reason = tool_registry
        .shell_run_approval_reason(&data.normalized_tool_name, tool_args)
        .await?;
    if persisted_shell_approval.is_some() {
        shell_approval_reason = None;
    }
    if let Some(reason) = shell_approval_reason.as_deref() {
        tracing::debug!(
            tool = %tool_name,
            reason = %reason,
            "Shell execution requires interactive approval"
        );
    }

    let exact_shell_approval_target = exact_shell_approval_target(
        &data.normalized_tool_name,
        tool_args,
        &display_labels.learning_label,
        skill_digest,
    );
    let persistent_approval_target =
        persistent_approval_target(&data.normalized_tool_name, tool_args, &display_labels.learning_label, skill_digest);

    let cached_command_approval = if let Some(cache) = tool_permission_cache {
        let permission_cache = cache.read().await;
        session_approval_cache_keys(
            tool_name,
            cache_key,
            &approval_learning_target,
            exact_shell_approval_target.as_ref(),
        )
        .chain(permanent_web_fetch_cache_keys(&approval_learning_target))
        .any(|key| permission_cache.can_use_cached(key))
    } else {
        false
    };
    if cached_command_approval {
        shell_approval_reason = None;
    }

    let raw_requires_sandbox_prompt = shell_approval_reason.is_some();
    let policy_requires_prompt = data.policy_decision == ToolPermissionDecision::Prompt;
    let full_auto_promptable = data.full_auto_allowlist_active
        && (raw_requires_rule_prompt || raw_requires_sandbox_prompt || policy_requires_prompt);
    let requires_rule_prompt = raw_requires_rule_prompt && !data.full_auto_allowlist_active;
    let auto_permission_classifier_review = (effective_permission_decision == ResolvedPermissionDecision::Auto
        && !auto_permission_safe_builtin_allow(&data.current_dir, &data.permission_request))
        || full_auto_promptable;
    let requires_sandbox_prompt = raw_requires_sandbox_prompt && !auto_permission_classifier_review;
    // Check saved approval regardless of permission-config "Ask" — the user's
    // explicit permanent/session approval overrides the config-level prompt.
    // However, when the safety gateway flagged this call as needing approval,
    // saved approvals must not short-circuit the prompt — the gateway's risk
    // assessment may differ from the original approval context.
    // In full-auto mode, allow reuse when the session cache confirms a prior
    // approval for this exact command — the user already said yes.
    // A session-cached domain grant for this host (or its parent domain) is
    // likewise an explicit user review, so it may satisfy a safety-flagged
    // fetch even though the persisted check above only covers permanent
    // grants. Deny/policy gates run before this computation and still win.
    let web_fetch_domain_cached =
        if data.normalized_tool_name == tools::WEB_FETCH || data.normalized_tool_name == tools::FETCH_URL {
            match tool_permission_cache {
                Some(cache) => {
                    let permission_cache = cache.read().await;
                    session_approval_cache_keys(
                        tool_name,
                        cache_key,
                        &approval_learning_target,
                        exact_shell_approval_target.as_ref(),
                    )
                    .chain(permanent_web_fetch_cache_keys(&approval_learning_target))
                    .any(|key| {
                        shell_approval::is_web_fetch_domain_approval_key(key) && permission_cache.can_use_cached(key)
                    })
                }
                None => false,
            }
        } else {
            false
        };
    let can_reuse_saved_approval = (!safety_requires_prompt || web_fetch_domain_cached)
        && (!auto_permission_classifier_review || cached_command_approval);
    Ok(PromptFlags {
        effective_permission_decision,
        safety_requires_prompt,
        cached_command_approval,
        requires_rule_prompt,
        requires_sandbox_prompt,
        auto_permission_classifier_review,
        can_reuse_saved_approval,
        shell_approval_reason,
        display_labels,
        approval_learning_target,
        exact_shell_approval_target,
        persistent_approval_target,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "allow short-circuits join cached, persisted, and policy approvals"
)]
async fn permission_allow_shortcuts(
    tool_registry: &ToolRegistry,
    tool_name: &str,
    tool_args: Option<&Value>,
    data: &DenyGateData,
    flags: &PromptFlags,
    tool_permission_cache: Option<&Arc<RwLock<ToolPermissionCache>>>,
    cache_key: &str,
    hook_rewritten_args: &Option<Value>,
) -> Option<ToolPermissionFlow> {
    if flags.can_reuse_saved_approval
        && let Some(flow) = reuse_saved_approval(
            tool_registry,
            tool_name,
            &data.normalized_tool_name,
            tool_args,
            cache_key,
            tool_permission_cache,
            &flags.approval_learning_target,
            flags.exact_shell_approval_target.as_ref(),
            hook_rewritten_args.clone(),
        )
        .await
    {
        return Some(flow);
    }

    // If the session permission cache confirmed a prior approval for this
    // exact command, skip the popup even when reuse_saved_approval returned
    // None (e.g. the persisted approval store doesn't have it yet).
    if flags.cached_command_approval && !flags.safety_requires_prompt {
        return Some(approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args.clone()).await);
    }

    if should_allow_without_prompt(
        &data.current_dir,
        &data.permission_request,
        flags.effective_permission_decision,
        flags.requires_rule_prompt,
        flags.requires_sandbox_prompt,
    ) {
        return Some(approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args.clone()).await);
    }

    if data.policy_decision == ToolPermissionDecision::Allow
        && !flags.requires_rule_prompt
        && !flags.requires_sandbox_prompt
        && !flags.auto_permission_classifier_review
        && !data.full_auto_allowlist_active
    {
        return Some(approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args.clone()).await);
    }
    None
}

#[allow(
    clippy::too_many_arguments,
    reason = "auto-review joins runtime, stats, and permission state"
)]
async fn run_auto_permission_stage(
    renderer: &mut AnsiRenderer,
    tool_registry: &ToolRegistry,
    tool_name: &str,
    tool_args: Option<&Value>,
    data: &DenyGateData,
    flags: &PromptFlags,
    permissions_state: Option<&Arc<RwLock<PermissionsConfig>>>,
    permissions_config: Option<&PermissionsConfig>,
    auto_permission_runtime: Option<AutoPermissionRuntimeContext<'_>>,
    session_stats: Option<&mut SessionStats>,
    hook_rewritten_args: &Option<Value>,
) -> Result<AutoReviewOutcome> {
    let mut requires_auto_fallback_prompt = false;
    // When the safety gateway flagged this call as needing approval, the
    // auto-permission classifier must not override that decision — the
    // gateway's risk/destructive assessment is the authoritative signal.
    if flags.auto_permission_classifier_review && !flags.safety_requires_prompt {
        let outcome = if let Some(state) = permissions_state {
            let guard = state.read().await;
            resolve_auto_permission(
                renderer,
                tool_registry,
                &data.normalized_tool_name,
                tool_args,
                &data.permission_request,
                &guard,
                auto_permission_runtime,
                session_stats,
                !data.full_auto_allowlist_active,
            )
            .await?
        } else {
            let default_permissions = PermissionsConfig::default();
            resolve_auto_permission(
                renderer,
                tool_registry,
                &data.normalized_tool_name,
                tool_args,
                &data.permission_request,
                permissions_config.unwrap_or(&default_permissions),
                auto_permission_runtime,
                session_stats,
                !data.full_auto_allowlist_active,
            )
            .await?
        };
        match outcome {
            AutoPermissionPermissionOutcome::Allow => {
                return Ok(AutoReviewOutcome::Flow(
                    approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args.clone()).await,
                ));
            }
            AutoPermissionPermissionOutcome::Block => return Ok(AutoReviewOutcome::Flow(ToolPermissionFlow::Denied)),
            AutoPermissionPermissionOutcome::PromptFallback => {
                requires_auto_fallback_prompt = true;
            }
            AutoPermissionPermissionOutcome::AbortHeadless { reason } => {
                return Ok(AutoReviewOutcome::Flow(ToolPermissionFlow::Blocked { reason }));
            }
        }
    }
    Ok(AutoReviewOutcome::Continue { requires_auto_fallback_prompt })
}

async fn permission_ask_gates(
    tool_registry: &ToolRegistry,
    tool_name: &str,
    data: &DenyGateData,
    flags: &PromptFlags,
    skip_confirmations: bool,
    approval_policy: AskForApproval,
    requires_auto_fallback_prompt: bool,
    hook_rewritten_args: &Option<Value>,
) -> Result<Option<ToolPermissionFlow>> {
    // skip_confirmations bypasses the normal HITL prompt flow, but must NOT
    // bypass a safety-gateway NeedsApproval on non-command tools (file writes,
    // dotfile protection, network, computer use); see `skip_command_confirmation`.
    if skip_confirmations && !data.full_auto_allowlist_active && !flags.safety_requires_prompt {
        return Ok(Some(approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args.clone()).await));
    }

    let should_prompt = flags.requires_rule_prompt
        || flags.requires_sandbox_prompt
        || requires_auto_fallback_prompt
        || (data.policy_decision == ToolPermissionDecision::Prompt && !flags.auto_permission_classifier_review);
    if !should_prompt {
        return Ok(Some(approve_tool_permission_no_cache(tool_registry, tool_name, hook_rewritten_args.clone()).await));
    }

    if approval_policy_rejects_prompt(
        approval_policy,
        flags.requires_rule_prompt
            || requires_auto_fallback_prompt
            || data.policy_decision == ToolPermissionDecision::Prompt,
        flags.requires_sandbox_prompt,
    ) {
        return Ok(Some(ToolPermissionFlow::Denied));
    }
    Ok(None)
}
