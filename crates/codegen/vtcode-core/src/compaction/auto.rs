//! The compaction pass shared by every trigger and runtime.
//!
//! [`compact_messages`] compresses the conversation trace (provider-native or
//! local LLM summary), writes a recoverable history artifact, and injects a
//! session memory envelope so the model keeps its conversational continuity.
//! [`auto_compact_messages`] adds the token-pressure gate and the failure
//! latch of *automatic* compaction.

use std::path::Path;

use anyhow::Result;

use crate::compaction::memory_envelope::{
    MemoryEnvelopePersistence, MemoryEnvelopePlacement, SessionMemoryEnvelope, SessionMemoryEnvelopeUpdate,
    dedup_repeated_file_reads_for_local_compaction, effective_compaction_threshold_with_reserve,
    effective_context_budget, persist_memory_envelope_async_with_update, strip_existing_memory_envelope,
};
use crate::compaction::{
    CompactionConfig, CompactionParentContext, CompactionRoutePolicy, CompactionStrategy, ManualCompactionOptions,
    bound_compacted_history_to_context, compact_history_manual_with_parent_context, compacted_history_shrinks,
    manual_compaction_strategy,
};
use crate::exec::events::CompactionMode;
use crate::llm::provider::{LLMProvider, Message};
use vtcode_config::loader::VTCodeConfig;

/// Result of a compaction that replaced the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactedHistory {
    pub original_len: usize,
    pub compacted_len: usize,
    pub mode: CompactionMode,
    pub history_artifact_path: Option<String>,
    /// The session memory envelope produced during compaction.
    /// Used by the caller to write persistent checkpoints.
    pub envelope: Option<SessionMemoryEnvelope>,
}

/// Inputs for [`compact_messages`].
pub struct CompactionPass<'a> {
    pub provider: &'a dyn LLMProvider,
    pub model: &'a str,
    pub session_id: &'a str,
    pub workspace_root: &'a Path,
    pub vt_cfg: Option<&'a VTCodeConfig>,
    /// Files touched so far this session (enrich the memory envelope).
    pub touched_files: &'a [String],
    /// Engine configuration (thresholds, retention, summary prompt overrides).
    pub engine_cfg: CompactionConfig,
    /// Instructions, max output, reasoning and verbosity.
    pub options: ManualCompactionOptions,
    /// Where to place the injected memory envelope in the compacted history.
    pub placement: MemoryEnvelopePlacement,
    /// Also compact a history of at most `engine_cfg.keep_last_messages`.
    /// For automatic compaction this is a pending soft-threshold compaction at
    /// an outer turn boundary. It is set only by the runloop boundary, never by
    /// a tool loop, so no hidden model call is introduced mid-turn.
    pub force: bool,
    /// Live steering state to snapshot with the compaction envelope.
    pub steering_update: Option<&'a SessionMemoryEnvelopeUpdate>,
    /// Parent segment prefix for cache-safe forking (system prompt + ordered
    /// tools from the live request envelope). When supplied, the local-summary
    /// fork reuses the parent's cached prefix instead of re-paying full input
    /// cost. Native strategies ignore it.
    pub parent_context: Option<CompactionParentContext>,
}

/// Inputs for [`auto_compact_messages`].
pub struct AutoCompactionInput<'a> {
    pub pass: CompactionPass<'a>,
    /// Current estimated token usage of the live history (before compaction).
    pub current_token_usage: usize,
    /// Output limit of the next request, excluding prompt/history overhead.
    pub reserved_output_tokens: usize,
    /// Set when automatic compaction fails. Blocks further attempts until a
    /// success, a model switch, or an explicit `/compact`.
    pub auto_compact_suppressed: &'a mut bool,
}

impl AutoCompactionInput<'_> {
    /// Check shared gates before a caller requests copy-on-write history.
    pub(crate) fn should_compact(&self) -> bool {
        let CompactionPass { provider, model, vt_cfg, force, .. } = self.pass;
        if !vt_cfg.is_some_and(|cfg| cfg.agent.harness.auto_compaction_enabled) || *self.auto_compact_suppressed {
            return false;
        }
        let Some(threshold) =
            effective_compaction_threshold_with_reserve(vt_cfg, provider, model, self.reserved_output_tokens)
        else {
            return false;
        };
        let window = effective_context_budget(vt_cfg, provider, model);
        let threshold = CompactionRoutePolicy::resolve(provider.name(), model).apply_threshold_cap(threshold, window);
        force || self.current_token_usage >= threshold
    }
}

/// Compress `history` in place when automatic compaction should fire.
///
/// Returns `None` when compaction is disabled, the history is below the trigger
/// threshold, or the engine produced no change. The caller is responsible for
/// emitting the `thread.compact_boundary` event and resetting token accounting.
pub async fn auto_compact_messages(
    input: AutoCompactionInput<'_>,
    history: &mut Vec<Message>,
) -> Result<Option<CompactedHistory>> {
    if !input.should_compact() {
        return Ok(None);
    }
    let result = compact_messages(input.pass, history).await;
    match &result {
        Ok(Some(_)) => *input.auto_compact_suppressed = false,
        Ok(None) => {}
        Err(_) => *input.auto_compact_suppressed = true,
    }
    result
}

/// Compress `history` in place. Returns `None` and leaves it untouched when
/// the compaction would not shrink it.
pub async fn compact_messages(
    pass: CompactionPass<'_>,
    history: &mut Vec<Message>,
) -> Result<Option<CompactedHistory>> {
    let CompactionPass {
        provider,
        model,
        session_id,
        workspace_root,
        vt_cfg,
        touched_files,
        engine_cfg,
        options,
        placement,
        force,
        steering_update,
        parent_context,
    } = pass;

    // Use the same provider/session intersection as the trigger and preflight
    // paths. This bounds local input and output, while native output remains
    // provider-canonical and is not rewritten by the session budget.
    let context_budget = match effective_context_budget(vt_cfg, provider, model) {
        0 => None,
        budget => Some(budget),
    };
    let mut original = history.clone();
    strip_existing_memory_envelope(&mut original);
    let input = match manual_compaction_strategy(provider, model) {
        CompactionStrategy::Local => dedup_repeated_file_reads_for_local_compaction(&original),
        CompactionStrategy::NativeStandalone | CompactionStrategy::NativeInline => original.clone(),
    };
    if !force && !engine_cfg.always_summarize && input.len() <= engine_cfg.keep_last_messages {
        return Ok(None);
    }

    let (mut compacted, mode) = compact_history_manual_with_parent_context(
        provider,
        model,
        &input,
        &engine_cfg,
        &options,
        context_budget,
        parent_context.as_ref(),
    )
    .await?;
    // Never persist growth as a compaction: when the continuity tail already
    // covers the history, the rebuild keeps every message and the envelope
    // framing only adds more (observed as `86 -> 88`).
    if compacted == input || !compacted_history_shrinks(original.len(), compacted.len(), mode) {
        return Ok(None);
    }

    // Memory-envelope persistence also injects a local system message. A
    // native provider window is an opaque replay contract (for example an
    // Anthropic signed compaction block must stay first), so persist the
    // envelope against a private copy and leave the provider result intact.
    let provider_window = (mode == CompactionMode::Provider).then(|| compacted.clone());
    let envelope = persist_memory_envelope_async_with_update(
        workspace_root,
        session_id,
        vt_cfg,
        &original,
        touched_files,
        &mut compacted,
        MemoryEnvelopePersistence::PersistToDisk,
        placement,
        None,
        steering_update,
    )
    .await?;
    *history = match provider_window {
        Some(window) => window,
        None => bound_compacted_history_to_context(compacted, provider, model, context_budget),
    };
    Ok(Some(CompactedHistory {
        original_len: original.len(),
        compacted_len: history.len(),
        mode,
        history_artifact_path: envelope.as_ref().and_then(|item| item.history_artifact_path.clone()),
        envelope,
    }))
}

#[cfg(test)]
mod tests;
