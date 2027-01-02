mod memory_envelope;
mod progress_ui;
mod recovery_preview;

pub(crate) use self::memory_envelope::refresh_session_memory_envelope;
pub(crate) use self::progress_ui::{
    CompactionProgressGuard, format_already_compact, format_compacted_summary, format_compaction_error_details,
    format_compaction_failed,
};
pub(crate) use self::recovery_preview::build_recovery_context_previews_with_workspace;

pub(crate) use vtcode_core::compaction::memory_envelope::{
    MemoryEnvelopePlacement, SessionMemoryEnvelope, SessionMemoryEnvelopeUpdate, build_session_memory_envelope,
    build_zero_cost_summarized_fork_history, configured_retained_user_messages,
    dedup_repeated_file_reads_for_local_compaction, default_memory_envelope_path_for_session,
    derive_continuity_summary, effective_compaction_threshold, has_latest_memory_envelope,
    insert_memory_envelope_message, latest_memory_envelope_path_for_session_async, load_latest_memory_envelope_async,
    local_compaction_config, persist_memory_envelope_async, read_task_tracker_snapshot_async,
    resolve_effective_compaction_threshold, should_persist_memory_envelope, strip_existing_memory_envelope,
    write_memory_envelope_to_path_async,
};

// Test-only symbols referenced by the runloop compaction test suite.
#[cfg(test)]
pub(crate) use vtcode_core::compaction::memory_envelope::{
    DEDUPED_FILE_READ_NOTE, SESSION_MEMORY_ENVELOPE_SCHEMA_VERSION, inject_latest_memory_envelope,
    latest_memory_envelope_path_for_session, resolve_compaction_threshold,
};
#[cfg(test)]
pub(crate) use vtcode_core::persistent_memory::{GroundedFactRecord, dedup_latest_facts};

use anyhow::Result;
use serde_json::{Value, json};
use std::path::Path;
use vtcode_core::compaction::ManualCompactionOptions;
use vtcode_core::compaction::auto::{AutoCompactionInput, CompactionPass, auto_compact_messages, compact_messages};
use vtcode_core::compaction::memory_envelope::DEFAULT_OUTPUT_RESERVE_TOKENS;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::exec::events::{CompactionMode, CompactionTrigger};
use vtcode_core::hooks::LifecycleHookEngine;
use vtcode_core::llm::provider::{LLMProvider, Message, MessageRole};
use vtcode_core::persistent_memory::normalize_whitespace;

use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::harness::{HarnessEventEmitter, compact_boundary_event};
use crate::agent::runloop::unified::state::SessionStats;
use vtcode_core::core::agent::request_envelope::SegmentBoundaryReason;

const RECOVERY_PREVIEW_MAX_CHARS: usize = 220;
const RECOVERY_PREVIEW_MAX_TOOL_OUTPUTS: usize = 3;
const RECOVERY_PREVIEW_MAX_TOTAL_CHARS: usize = 4 * 1024;
const RECOVERY_PREVIEW_USER_LABEL: &str = "Latest user request";
const RECOVERY_PREVIEW_TOOL_LABEL: &str = "Latest tool output";
const RECOVERY_PREVIEW_ASSISTANT_LABEL: &str = "Latest assistant text";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompactionOutcome {
    pub original_len: usize,
    pub compacted_len: usize,
    pub estimated_tokens_before: Option<usize>,
    pub estimated_tokens_after: Option<usize>,
    pub mode: CompactionMode,
    pub history_artifact_path: Option<String>,
}

/// Provider replay details (including encrypted native compaction state) are
/// not counted by the local message tokenizer, so their size is unavailable.
pub(crate) fn estimate_history_tokens(history: &[Message]) -> Option<usize> {
    history.iter().try_fold(0usize, |total, message| {
        if message.reasoning_details.as_ref().is_some_and(|details| !details.is_empty()) {
            None
        } else {
            total.checked_add(message.estimate_tokens())
        }
    })
}

#[derive(Clone, Copy)]
pub(crate) struct CompactionContext<'a> {
    provider: &'a dyn LLMProvider,
    model: &'a str,
    session_id: &'a str,
    thread_id: &'a str,
    workspace_root: &'a Path,
    vt_cfg: Option<&'a VTCodeConfig>,
    lifecycle_hooks: Option<&'a LifecycleHookEngine>,
    harness_emitter: Option<&'a HarnessEventEmitter>,
}

impl<'a> CompactionContext<'a> {
    pub(crate) fn new(
        provider: &'a dyn LLMProvider,
        model: &'a str,
        session_id: &'a str,
        thread_id: &'a str,
        workspace_root: &'a Path,
        vt_cfg: Option<&'a VTCodeConfig>,
        lifecycle_hooks: Option<&'a LifecycleHookEngine>,
        harness_emitter: Option<&'a HarnessEventEmitter>,
    ) -> Self {
        Self {
            provider,
            model,
            session_id,
            thread_id,
            workspace_root,
            vt_cfg,
            lifecycle_hooks,
            harness_emitter,
        }
    }
}

pub(crate) struct CompactionState<'a> {
    history: &'a mut Vec<Message>,
    session_stats: &'a mut SessionStats,
    context_manager: &'a mut ContextManager,
    steering_update: Option<SessionMemoryEnvelopeUpdate>,
}

impl<'a> CompactionState<'a> {
    pub(crate) fn new(
        history: &'a mut Vec<Message>,
        session_stats: &'a mut SessionStats,
        context_manager: &'a mut ContextManager,
    ) -> Self {
        Self {
            history,
            session_stats,
            context_manager,
            steering_update: None,
        }
    }

    pub(crate) fn with_steering_update(mut self, steering_update: SessionMemoryEnvelopeUpdate) -> Self {
        self.steering_update = Some(steering_update);
        self
    }
}

/// Why the history is compacted, with what only that reason needs.
pub(crate) enum CompactionRequest {
    /// The `/compact` command. `native_only` refuses a provider without a
    /// standalone compaction endpoint (OpenAI `/responses/compact`).
    Manual {
        options: ManualCompactionOptions,
        native_only: bool,
    },
    /// The session model or provider changed, so the new model starts from a
    /// summary rather than the raw trace of the outgoing model.
    ModelSwitch,
    /// One-shot safety action of post-tool recovery. It compacts only the
    /// messages before `preserve_from_index` and bypasses the automatic
    /// gates; the recovery state machine bounds it to one attempt.
    Recovery { preserve_from_index: usize },
    /// Token pressure, or a pending soft-threshold compaction.
    Auto,
}

#[allow(
    clippy::cast_sign_loss,
    reason = "Intentional compatibility, platform, or test-only suppression."
)] // context_size is usize (non-negative), ratio is positive
pub(crate) fn build_server_compaction_context_management(
    configured_threshold: Option<u64>,
    provider_context_size: usize,
    session_context_budget: usize,
) -> Option<Value> {
    resolve_effective_compaction_threshold(configured_threshold, provider_context_size, session_context_budget).map(
        |compact_threshold| {
            json!([{
                "type": "compaction",
                "compact_threshold": compact_threshold,
            }])
        },
    )
}

pub(crate) async fn build_summarized_fork_history(
    provider: &dyn LLMProvider,
    model: &str,
    source_session_id: &str,
    target_session_id: &str,
    workspace_root: &Path,
    vt_cfg: Option<&VTCodeConfig>,
    source_history: &[Message],
    prefer_saved_summary: bool,
) -> Result<Vec<Message>> {
    if source_history.is_empty() {
        return Ok(Vec::new());
    }

    let mut source_history = source_history.to_vec();
    let source_envelope = load_latest_memory_envelope_async(workspace_root, source_session_id).await;
    if let Some(envelope) = source_envelope.as_ref() {
        strip_existing_memory_envelope(&mut source_history);
        insert_memory_envelope_message(&mut source_history, envelope, MemoryEnvelopePlacement::Start);
    }

    let context_budget = match vtcode_core::compaction::effective_context_budget(vt_cfg, provider, model) {
        0 => None,
        budget => Some(budget),
    };
    let mut compacted = if prefer_saved_summary && source_envelope.is_some() {
        build_zero_cost_summarized_fork_history(
            &source_history,
            source_envelope.as_ref(),
            configured_retained_user_messages(vt_cfg),
        )
    } else {
        let compaction_input = dedup_repeated_file_reads_for_local_compaction(&source_history);
        vtcode_core::compaction::compact_history_with_budget(
            provider,
            model,
            &compaction_input,
            &local_compaction_config(vt_cfg, true),
            context_budget,
        )
        .await?
    };

    let _ = persist_memory_envelope_async(
        workspace_root,
        target_session_id,
        vt_cfg,
        &source_history,
        &[],
        &mut compacted,
        source_envelope.as_ref(),
    )
    .await?;
    compacted = vtcode_core::compaction::bound_compacted_history_to_context(compacted, provider, model, context_budget);

    Ok(compacted)
}

/// Compact the history in place. Returns `None`, with the history untouched,
/// when there is nothing to compact or the result would not be shorter.
pub(crate) async fn compact_history(
    context: CompactionContext<'_>,
    state: CompactionState<'_>,
    request: CompactionRequest,
) -> Result<Option<CompactionOutcome>> {
    let CompactionContext { provider, model, vt_cfg, .. } = context;
    let CompactionState {
        history,
        session_stats,
        context_manager,
        steering_update,
    } = state;

    let mut options = ManualCompactionOptions::default();
    let mut compacted_end = history.len();
    let (trigger, boundary_reason) = match request {
        CompactionRequest::Manual { options: requested, native_only } => {
            if native_only && !provider.supports_manual_openai_compaction(model) {
                anyhow::bail!(provider.manual_openai_compaction_unavailable_message(model));
            }
            options = requested;
            (CompactionTrigger::Manual, SegmentBoundaryReason::Compaction)
        }
        CompactionRequest::ModelSwitch => (CompactionTrigger::ModelSwitch, SegmentBoundaryReason::Model),
        CompactionRequest::Recovery { preserve_from_index } => {
            compacted_end = preserve_from_index.min(history.len());
            (CompactionTrigger::Recovery, SegmentBoundaryReason::Recovery)
        }
        CompactionRequest::Auto => {
            if let Some(hard_threshold) = effective_compaction_threshold(vt_cfg, provider, model)
                && context_manager.current_token_usage() < hard_threshold
                && !context_manager.compaction_pending()
            {
                context_manager.mark_compaction_pending_at_soft_threshold(Some(hard_threshold));
                return Ok(None);
            }
            (CompactionTrigger::Auto, SegmentBoundaryReason::Compaction)
        }
    };
    options.allow_reasoning_effort_downgrade =
        vt_cfg.is_some_and(|config| config.agent.allow_reasoning_effort_downgrade);

    let automatic = trigger == CompactionTrigger::Auto;
    let asked_for = matches!(trigger, CompactionTrigger::Manual | CompactionTrigger::ModelSwitch);
    let touched_files = session_stats.recent_touched_files();
    let pass = CompactionPass {
        provider,
        model,
        session_id: context.session_id,
        workspace_root: context.workspace_root,
        vt_cfg,
        touched_files: &touched_files,
        engine_cfg: local_compaction_config(vt_cfg, asked_for),
        options,
        placement: if automatic {
            MemoryEnvelopePlacement::BeforeLastUserOrSummary
        } else {
            MemoryEnvelopePlacement::Start
        },
        force: automatic && context_manager.compaction_pending(),
        steering_update: steering_update.as_ref(),
        parent_context: session_stats.compaction_parent_context(provider.name(), model),
    };
    let mut compacted = history[..compacted_end].to_vec();
    let result = if automatic {
        let input = AutoCompactionInput {
            pass,
            current_token_usage: context_manager.current_token_usage(),
            reserved_output_tokens: provider
                .sampling_overrides(model)
                .max_tokens
                .map_or(DEFAULT_OUTPUT_RESERVE_TOKENS, |value| value as usize),
            auto_compact_suppressed: &mut session_stats.auto_compact_suppressed,
        };
        auto_compact_messages(input, &mut compacted).await?
    } else {
        compact_messages(pass, &mut compacted).await?
    };
    let Some(result) = result else {
        return Ok(None);
    };

    if let Some(hooks) = context.lifecycle_hooks {
        for message in hooks
            .run_pre_compact(trigger, result.mode, result.original_len, result.compacted_len)
            .await
        {
            tracing::debug!(message = %message.text, "pre-compact hook message");
        }
    }

    let preserved = &history[compacted_end..];
    compacted.extend_from_slice(preserved);
    let outcome = CompactionOutcome {
        original_len: result.original_len + preserved.len(),
        compacted_len: compacted.len(),
        estimated_tokens_before: estimate_history_tokens(history),
        estimated_tokens_after: estimate_history_tokens(&compacted),
        mode: result.mode,
        history_artifact_path: result.history_artifact_path,
    };
    *history = compacted;

    // Recovery and model-switch compaction carry different segment reasons,
    // but every committed compaction starts a fresh cache-health streak.
    session_stats.record_compaction_boundary();
    let segment_transition = session_stats.begin_request_segment(boundary_reason);
    session_stats.clear_previous_response_chain_for(provider.name(), model);
    context_manager.reset_token_pressure_after_compaction();
    tracing::info!(
        provider = %provider.name(),
        model = %model,
        trigger = ?trigger,
        original_len = outcome.original_len,
        compacted_len = outcome.compacted_len,
        compaction_mode = %outcome.mode.as_str(),
        grounded_fact_count = result.envelope.as_ref().map_or(0, |item| item.grounded_facts.len()),
        "Applied conversation compaction"
    );
    if let Some(harness_emitter) = context.harness_emitter {
        let event = compact_boundary_event(
            context.thread_id.to_string(),
            trigger,
            outcome.mode,
            outcome.original_len,
            outcome.compacted_len,
            outcome.history_artifact_path.clone(),
            Some(&segment_transition),
        );
        if let Err(err) = harness_emitter.emit(event) {
            tracing::debug!(error = %err, "harness compact boundary event emission failed");
        }
    }
    Ok(Some(outcome))
}

#[cfg(test)]
mod tests;
