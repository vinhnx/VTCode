//! Before-index compaction, the test-only from-index entry, and the
//! auto-compaction trigger, extracted from `compaction/mod.rs`.

use super::*;

pub(super) async fn compact_history_before_index_in_place(
    context: CompactionContext<'_>,
    state: CompactionState<'_>,
    preserve_from_index: usize,
    plan: CompactionPlan,
) -> Result<Option<CompactionOutcome>> {
    let CompactionContext {
        provider,
        model,
        session_id,
        thread_id,
        workspace_root,
        vt_cfg,
        lifecycle_hooks,
        harness_emitter,
    } = context;
    let CompactionState {
        history,
        session_stats,
        context_manager,
        steering_update,
    } = state;

    if preserve_from_index == 0 {
        return Ok(None);
    }

    if preserve_from_index >= history.len() {
        return compact_history_segment_in_place(
            CompactionContext {
                provider,
                model,
                session_id,
                thread_id,
                workspace_root,
                vt_cfg,
                lifecycle_hooks,
                harness_emitter,
            },
            CompactionState::new(history, session_stats, context_manager)
                .with_optional_steering_update(steering_update),
            plan,
        )
        .await;
    }

    let original_len = history.len();
    let estimated_tokens_before = estimate_history_tokens(history);
    let mut prefix = history[..preserve_from_index].to_vec();
    let suffix = history[preserve_from_index..].to_vec();
    let Some(prefix_outcome) = compact_history_segment_in_place_with_boundary(
        CompactionContext {
            provider,
            model,
            session_id,
            thread_id,
            workspace_root,
            vt_cfg,
            lifecycle_hooks,
            harness_emitter: None,
        },
        CompactionState::new(&mut prefix, session_stats, context_manager)
            .with_optional_steering_update(steering_update),
        plan,
        false,
    )
    .await?
    else {
        return Ok(None);
    };

    let segment_transition = session_stats.begin_request_segment(plan.boundary_reason);
    history.clear();
    history.extend(prefix);
    history.extend(suffix);

    let compacted_len = history.len();
    let estimated_tokens_after = estimate_history_tokens(history);
    let history_artifact_path = prefix_outcome.history_artifact_path.clone();
    if let Some(harness_emitter) = harness_emitter {
        let event = compact_boundary_event(
            thread_id.to_string(),
            plan.trigger,
            prefix_outcome.mode,
            original_len,
            compacted_len,
            history_artifact_path.clone(),
            Some(&segment_transition),
        );
        if let Err(err) = harness_emitter.emit(event) {
            tracing::debug!(error = %err, "harness compact boundary event emission failed");
        }
    }

    Ok(Some(CompactionOutcome {
        original_len,
        compacted_len,
        estimated_tokens_before,
        estimated_tokens_after,
        mode: prefix_outcome.mode,
        history_artifact_path,
    }))
}

#[cfg(test)]
pub(crate) async fn compact_history_from_index_in_place(
    provider: &dyn LLMProvider,
    model: &str,
    session_id: &str,
    workspace_root: &Path,
    vt_cfg: Option<&VTCodeConfig>,
    history: &mut Vec<Message>,
    start_index: usize,
    session_stats: &mut SessionStats,
    context_manager: &mut ContextManager,
) -> Result<Option<CompactionOutcome>> {
    if start_index >= history.len() {
        return Ok(None);
    }
    let estimated_tokens_before = estimate_history_tokens(history);
    let context = CompactionContext::new(provider, model, session_id, session_id, workspace_root, vt_cfg, None, None);

    if start_index == 0 {
        return compact_history_segment_in_place(
            context,
            CompactionState::new(history, session_stats, context_manager),
            CompactionPlan {
                trigger: vtcode_core::exec::events::CompactionTrigger::Manual,
                boundary_reason: SegmentBoundaryReason::Compaction,
                envelope_mode: CompactionEnvelopeMode {
                    persistence: MemoryEnvelopePersistence::InMemoryOnly,
                    placement: MemoryEnvelopePlacement::Start,
                },
            },
        )
        .await;
    }

    let prefix = history[..start_index].to_vec();
    let mut suffix = history[start_index..].to_vec();
    let Some(suffix_outcome) = compact_history_segment_in_place_with_boundary(
        context,
        CompactionState::new(&mut suffix, session_stats, context_manager),
        CompactionPlan {
            trigger: vtcode_core::exec::events::CompactionTrigger::Manual,
            boundary_reason: SegmentBoundaryReason::Compaction,
            envelope_mode: CompactionEnvelopeMode {
                persistence: MemoryEnvelopePersistence::InMemoryOnly,
                placement: MemoryEnvelopePlacement::Start,
            },
        },
        false,
    )
    .await?
    else {
        return Ok(None);
    };

    let _segment_transition = session_stats.begin_request_segment(SegmentBoundaryReason::Compaction);
    history.clear();
    history.extend(prefix);
    history.extend(suffix);
    let estimated_tokens_after = estimate_history_tokens(history);

    Ok(Some(CompactionOutcome {
        original_len: start_index + suffix_outcome.original_len,
        compacted_len: start_index + suffix_outcome.compacted_len,
        estimated_tokens_before,
        estimated_tokens_after,
        mode: suffix_outcome.mode,
        history_artifact_path: suffix_outcome.history_artifact_path,
    }))
}

pub(crate) async fn maybe_auto_compact_history(
    context: CompactionContext<'_>,
    state: CompactionState<'_>,
) -> Result<Option<CompactionOutcome>> {
    let CompactionContext {
        provider,
        model,
        session_id,
        thread_id,
        workspace_root,
        vt_cfg,
        harness_emitter,
        ..
    } = context;
    let CompactionState {
        history,
        session_stats,
        context_manager,
        steering_update,
    } = state;

    let current_prompt_pressure_tokens = context_manager.current_token_usage();
    let force_compaction = context_manager.compaction_pending();
    if let Some(hard_threshold) = effective_compaction_threshold(vt_cfg, provider, model)
        && current_prompt_pressure_tokens < hard_threshold
        && !force_compaction
    {
        context_manager.mark_compaction_pending_at_soft_threshold(Some(hard_threshold));
        return Ok(None);
    }

    // Delegate to the shared compaction orchestrator (used by both runloops).
    // It enforces the `auto_compaction_enabled` gate, the token threshold, and
    // the engine + memory-envelope + artifact compression in one place.
    let mut compacted_history = history.clone();
    let parent_context = session_stats.compaction_parent_context(provider.name(), model);
    let manual_options = vtcode_core::compaction::ManualCompactionOptions {
        allow_reasoning_effort_downgrade: vt_cfg.is_some_and(|config| config.agent.allow_reasoning_effort_downgrade),
        ..Default::default()
    };
    let Some(outcome) = auto_compact_messages(
        AutoCompactionInput {
            provider,
            model,
            session_id,
            workspace_root,
            vt_cfg,
            current_token_usage: current_prompt_pressure_tokens,
            reserved_output_tokens: provider
                .sampling_overrides(model)
                .max_tokens
                .map_or(vtcode_core::compaction::memory_envelope::DEFAULT_OUTPUT_RESERVE_TOKENS, |value| {
                    value as usize
                }),
            touched_files: &session_stats.recent_touched_files(),
            engine_cfg: local_compaction_config(vt_cfg, false),
            manual_options,
            placement: MemoryEnvelopePlacement::BeforeLastUserOrSummary,
            prefire: Some(&session_stats.prefire),
            auto_compact_suppressed: &mut session_stats.auto_compact_suppressed,
            force_compaction,
            steering_update: steering_update.as_ref(),
            parent_context,
        },
        &mut compacted_history,
    )
    .await?
    else {
        return Ok(None);
    };
    let estimated_tokens_before = estimate_history_tokens(history);
    let estimated_tokens_after = estimate_history_tokens(&compacted_history);

    // Binary-specific post-step: reset response-chain and token tracking, then
    // emit the canonical `thread.compact_boundary` event.
    session_stats.clear_previous_response_chain_for(provider.name(), model);
    context_manager.reset_token_pressure_after_compaction();
    let segment_transition = session_stats.begin_request_segment(SegmentBoundaryReason::Compaction);
    *history = compacted_history;
    if let Some(harness_emitter) = harness_emitter {
        let event = compact_boundary_event(
            thread_id.to_string(),
            vtcode_core::exec::events::CompactionTrigger::Auto,
            outcome.mode,
            outcome.original_len,
            outcome.compacted_len,
            outcome.history_artifact_path.clone(),
            Some(&segment_transition),
        );
        let _ = harness_emitter.emit(event);
    }
    tracing::info!(
        provider = %provider.name(),
        model = %model,
        original_len = outcome.original_len,
        compacted_len = outcome.compacted_len,
        compaction_mode = %outcome.mode.as_str(),
        "Applied automatic conversation compaction"
    );
    Ok(Some(CompactionOutcome {
        original_len: outcome.original_len,
        compacted_len: outcome.compacted_len,
        estimated_tokens_before,
        estimated_tokens_after,
        mode: outcome.mode,
        history_artifact_path: outcome.history_artifact_path,
    }))
}
