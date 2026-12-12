//! Interactive ask stage of the permission flow: PermissionRequest hook,
//! risk-scored prompt, and decision finalization.

use super::*;

/// Borrowed inputs for the interactive ask stage.
pub(super) struct PermissionAskInputs<'a, S: UiSession + ?Sized> {
    pub(super) renderer: &'a mut AnsiRenderer,
    pub(super) handle: &'a InlineHandle,
    pub(super) session: &'a mut S,
    pub(super) hooks: Option<&'a LifecycleHookEngine>,
    pub(super) approval_recorder: Option<&'a vtcode_core::tools::ApprovalRecorder>,
    pub(super) decision_ledger: Option<&'a Arc<RwLock<vtcode_core::core::decision_tracker::DecisionTracker>>>,
    pub(super) justification: Option<&'a vtcode_core::tools::ToolJustification>,
    pub(super) default_placeholder: Option<String>,
    pub(super) ctrl_c_state: &'a Arc<CtrlCState>,
    pub(super) ctrl_c_notify: &'a Arc<Notify>,
    pub(super) active_thread_label: Option<&'a str>,
    pub(super) harness_emitter: Option<&'a HarnessEventEmitter>,
}

pub(super) async fn run_permission_ask<S: UiSession + ?Sized>(
    inputs: PermissionAskInputs<'_, S>,
    tool_registry: &ToolRegistry,
    tool_name: &str,
    permissions_state: Option<&Arc<RwLock<PermissionsConfig>>>,
    tool_permission_cache: Option<&Arc<RwLock<ToolPermissionCache>>>,
    data: &DenyGateData,
    flags: &PromptFlags,
    cache_key: &str,
    tool_call_id: Option<&str>,
    tool_args: Option<&Value>,
    hook_rewritten_args: Option<Value>,
) -> Result<ToolPermissionFlow> {
    let PermissionAskInputs {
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
    } = inputs;
    let prompt_kind = permission_prompt::tool_permission_prompt_kind(tool_name);
    let permission_suggestions = build_permission_suggestions(prompt_kind, Some(&flags.persistent_approval_target));
    if let Some(hooks) = hooks {
        match hooks
            .run_permission_request(tool_name, tool_args, &data.permission_request, &permission_suggestions)
            .await
        {
            Ok(outcome) => {
                render_hook_messages(renderer, &outcome.messages)?;
                if let Some(decision) = outcome.decision {
                    let update_messages = if let Some(permissions_state) = permissions_state {
                        apply_permission_hook_updates(
                            tool_registry,
                            permissions_state,
                            decision.behavior,
                            &decision.permission_updates,
                        )
                        .await
                    } else if !decision.permission_updates.is_empty() {
                        vec![vtcode_core::hooks::HookMessage::warning(
                            "PermissionRequest hook returned permission updates without runtime permission state; ignoring updates.",
                        )]
                    } else {
                        Vec::new()
                    };
                    render_hook_messages(renderer, &update_messages)?;

                    return finalize_permission_decision(
                        tool_registry,
                        tool_name,
                        &data.normalized_tool_name,
                        tool_args,
                        cache_key,
                        tool_permission_cache,
                        approval_recorder,
                        &flags.approval_learning_target,
                        flags.exact_shell_approval_target.as_ref(),
                        &flags.persistent_approval_target,
                        map_permission_decision(decision.behavior, decision.scope, decision.interrupt),
                        decision.updated_input.or_else(|| hook_rewritten_args.clone()),
                    )
                    .await;
                }
            }
            Err(err) => {
                renderer.line(MessageStyle::Error, &format!("Failed to run permission request hooks: {err}"))?
            }
        }
    }

    let mut risk_context = build_tool_risk_context(&data.normalized_tool_name, tool_args);

    if let Some(recorder) = approval_recorder {
        risk_context.recent_approvals =
            recorder.get_approval_count(&flags.approval_learning_target.approval_key).await as usize;
    }
    let risk_level = ToolRiskScorer::calculate_risk(&risk_context);

    // Extract justification from decision ledger if not provided
    let extracted_justification = if justification.is_none() {
        if let Some(ledger_ref) = decision_ledger {
            let ledger = ledger_ref.read().await;
            if let Some(latest) = ledger.latest_decision() {
                JustificationExtractor::extract_from_decision(latest, tool_name, &risk_level)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let final_justification = justification.or(extracted_justification.as_ref());
    let permission_start = Instant::now();
    emit_permission_requested(harness_emitter, tool_name, tool_call_id);
    let decision = match prompt_tool_permission(
        &flags.display_labels.prompt_label,
        tool_name,
        tool_args,
        &flags.approval_learning_target,
        renderer,
        handle,
        session,
        ctrl_c_state,
        ctrl_c_notify,
        default_placeholder,
        flags.shell_approval_reason.as_deref(),
        final_justification,
        Some(&flags.persistent_approval_target),
        approval_recorder,
        active_thread_label.filter(|label| *label != "main"),
        flags.safety_requires_prompt,
    )
    .await
    {
        Ok(d) => d,
        Err(e) => {
            let wait_ms = permission_start.elapsed().as_millis() as u64;
            emit_permission_resolved(harness_emitter, tool_name, tool_call_id, PermissionDecision::Cancelled, wait_ms);
            return Err(e);
        }
    };
    let wait_ms = permission_start.elapsed().as_millis() as u64;
    emit_permission_resolved(
        harness_emitter,
        tool_name,
        tool_call_id,
        permission_events::map_hitl_to_permission_decision(&decision),
        wait_ms,
    );
    finalize_permission_decision(
        tool_registry,
        tool_name,
        &data.normalized_tool_name,
        tool_args,
        cache_key,
        tool_permission_cache,
        approval_recorder,
        &flags.approval_learning_target,
        flags.exact_shell_approval_target.as_ref(),
        &flags.persistent_approval_target,
        decision,
        hook_rewritten_args,
    )
    .await
}
