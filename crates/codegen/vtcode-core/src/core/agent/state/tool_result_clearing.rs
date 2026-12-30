//! Request-only tool-result clearing for providers without native
//! context-management edits (the local stand-in for Anthropic
//! `clear_tool_uses`).

use crate::llm::provider::Message;
use hashbrown::{HashMap, HashSet};

use super::analyze_request_history;

/// Placeholder body for a cleared tool result. Mirrors Anthropic
/// `clear_tool_uses` semantics as request-only shaping: the durable history
/// and `ThreadEvent` log keep the original payload.
const CLEARED_TOOL_RESULT_NOTE: &str = "Older tool result cleared to bound context growth. Full output remains in session logs; re-run the tool if raw bytes are needed.";

/// Placeholder body for a read result that a later read of the same file
/// covers. It must not invite a re-read: the newer copy is still in context.
const SUPERSEDED_READ_NOTE: &str = "Earlier read of this file cleared because a later read in this conversation covers the same content; use that newer result instead of re-reading.";

/// Clearing trigger when neither the config nor the provider bounds the window.
const UNKNOWN_CAPACITY_TRIGGER_TOKENS: u64 = 40_000;

/// Start clearing at 60% of the capacity left after the request prefix and
/// output reserve, so evidence survives in proportion to the model's window. A
/// configured trigger can only lower that point. Zero capacity is unknown; an
/// explicit zero trigger or opt-out keeps clearing disabled.
///
/// Pass zero `prompt_overhead_tokens` when the consumer measures the whole
/// prompt (Anthropic's native `input_tokens` trigger) instead of history alone.
#[must_use]
pub fn resolve_tool_result_clearing_trigger(
    config: &crate::config::VTCodeConfig,
    provider: &dyn crate::llm::provider::LLMProvider,
    model: &str,
    prompt_overhead_tokens: usize,
    reserved_output_tokens: usize,
) -> u64 {
    let clearing = &config.agent.harness.tool_result_clearing;
    if !clearing.enabled || clearing.trigger_tokens == Some(0) {
        return 0;
    }
    let capacity = crate::compaction::effective_context_budget(Some(config), provider, model);
    if capacity == 0 {
        return clearing.trigger_tokens.unwrap_or(UNKNOWN_CAPACITY_TRIGGER_TOKENS);
    }
    let history_budget = capacity
        .saturating_sub(reserved_output_tokens)
        .saturating_sub(prompt_overhead_tokens) as u64;
    // Divide before multiplying, retaining the remainder to avoid overflow
    // even at the largest representable context budget.
    let cap = (history_budget / 5)
        .saturating_mul(3)
        .saturating_add((history_budget % 5) * 3 / 5)
        .max(1);
    clearing.trigger_tokens.map_or(cap, |configured| configured.min(cap))
}

/// Request-only local stand-in for Anthropic `clear_tool_uses_20250919`.
///
/// Providers without `context_management.edits` never get native tool-result
/// clearing, so long histories keep paying full price for every old tool body
/// on each request. Once estimated history tokens exceed `trigger_tokens`, this
/// rewrites old tool-result *request* messages outside a bounded recent
/// evidence window and the newest `keep_tool_uses` originating batches to a
/// bounded stub. Small results stay intact when a stub would not save tokens.
/// `clear_at_least_tokens` is a floor on reclaimed tokens (not a ceiling):
/// clearing must stub all eligible non-retained results so
/// re-running on full durable history cannot leave a permanently growing tail.
///
/// Contract (same as [`normalize_history_for_request`](super::normalize_history_for_request)):
/// - never mutates durable session history or `ThreadEvent`s;
/// - preserves `role`, `tool_call_id`, `origin_tool`, and message order so
///   provider tool-pairing validation still passes;
/// - idempotent: re-running on already-stubbed output is a no-op below the
///   trigger and cannot re-clear stubs usefully.
///
/// When `clear_tool_inputs` is set, assistant `tool_calls[].function.arguments`
/// and freeform `text` larger than 1 KiB for cleared results are replaced with
/// a JSON placeholder. Small arguments retain usable command/path identity.
pub fn clear_old_tool_results(
    messages: &[Message],
    trigger_tokens: u64,
    keep_tool_uses: u32,
    clear_at_least_tokens: u64,
    clear_tool_inputs: bool,
) -> Vec<Message> {
    clear_old_tool_results_with_recent_batches(
        messages,
        trigger_tokens,
        keep_tool_uses,
        0,
        clear_at_least_tokens,
        clear_tool_inputs,
    )
}

/// Request-only clearing that also protects the newest assistant tool-call
/// batches by originating message order. Count-based protection is additive;
/// unmatched results retain the compatibility wrapper's count-based fallback.
pub fn clear_old_tool_results_with_recent_batches(
    messages: &[Message],
    trigger_tokens: u64,
    keep_tool_uses: u32,
    keep_recent_tool_batches: u32,
    clear_at_least_tokens: u64,
    clear_tool_inputs: bool,
) -> Vec<Message> {
    if trigger_tokens == 0 || messages.is_empty() {
        return messages.to_vec();
    }

    let estimated_tokens: u64 = messages
        .iter()
        .map(|message| message.estimate_tokens() as u64)
        .fold(0u64, u64::saturating_add);
    if estimated_tokens < trigger_tokens {
        return messages.to_vec();
    }

    let tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == crate::llm::provider::MessageRole::Tool)
        .map(|(index, _)| index)
        .collect();
    let keep = keep_tool_uses as usize;
    if tool_indices.len() <= keep {
        return messages.to_vec();
    }

    let mut cleared_tokens = 0u64;
    let analysis = analyze_request_history(messages);
    // Superseded reads are never charged to the evidence window and are
    // cleared even inside it, so duplicate copies cannot crowd out distinct
    // evidence. The explicit `keep_tool_uses` / recent-batch protection still
    // wins: those batches stay byte-identical.
    let superseded = super::superseded_reads::superseded_read_results(messages, &analysis);
    let mut retained_batches: HashSet<usize> = tool_indices
        .iter()
        .rev()
        .take(keep)
        .filter_map(|index| analysis.result_batch_by_index.get(index).copied())
        .collect();
    // Analysis records assistant messages in source order, independently of
    // completion order and reused call IDs.
    retained_batches.extend((0..analysis.batches.len()).rev().take(keep_recent_tool_batches as usize));
    let protected_batches = retained_batches.clone();
    // Two batches can be only two short searches. Clearing everything before
    // them discards the source needed for the pending edit, provoking rereads
    // that the navigation guards correctly bound. Reserve half of the
    // already capacity-capped trigger for recent complete evidence batches.
    // This window stays bounded when rebuilding from full durable history.
    let evidence_budget = trigger_tokens / 2;
    let mut batch_tokens: Vec<u64> = analysis
        .batches
        .iter()
        .map(|batch| messages[batch.assistant_index].estimate_tokens() as u64)
        .collect();
    for (&result_index, &batch_index) in &analysis.result_batch_by_index {
        if superseded.contains(&result_index) {
            continue;
        }
        batch_tokens[batch_index] =
            batch_tokens[batch_index].saturating_add(messages[result_index].estimate_tokens() as u64);
    }
    let mut retained_tokens = 0u64;
    for (batch_index, &tokens) in batch_tokens.iter().enumerate().rev() {
        let next_tokens = retained_tokens.saturating_add(tokens);
        if next_tokens > evidence_budget {
            break;
        }
        retained_tokens = next_tokens;
        retained_batches.insert(batch_index);
    }
    let mut cleared_result_count = 0usize;
    let mut cleared_calls_by_assistant: HashMap<usize, HashSet<&str>> = HashMap::new();
    // Stub every eligible non-kept tool result (oldest-first). `clear_at_least_tokens`
    // is a floor on reclaimed tokens; stopping early would leave a permanently
    // growing tail on the next request that re-shapes full durable history.
    let mut out = messages.to_vec();
    for &tool_index in &tool_indices[..tool_indices.len() - keep] {
        let batch_index = analysis.result_batch_by_index.get(&tool_index);
        let is_superseded =
            superseded.contains(&tool_index) && !batch_index.is_some_and(|index| protected_batches.contains(index));
        if !is_superseded && batch_index.is_some_and(|index| retained_batches.contains(index)) {
            continue;
        }
        let original = &messages[tool_index];
        let original_tokens = original.estimate_tokens() as u64;
        let stub = build_cleared_tool_result_stub(
            original,
            if is_superseded {
                SUPERSEDED_READ_NOTE
            } else {
                CLEARED_TOOL_RESULT_NOTE
            },
        );
        let stub_tokens = stub.estimate_tokens() as u64;
        if stub_tokens >= original_tokens {
            continue;
        }
        if let Some(&batch_index) = batch_index
            && let Some(call_id) = original.tool_call_id.as_deref()
        {
            cleared_calls_by_assistant
                .entry(analysis.batches[batch_index].assistant_index)
                .or_default()
                .insert(call_id);
        }
        out[tool_index] = stub;
        cleared_result_count += 1;
        cleared_tokens = cleared_tokens.saturating_add(original_tokens.saturating_sub(stub_tokens));
    }

    // The floor is advisory: every eligible result is already stubbed. A
    // protected batch or small results can leave less reclaimable than the
    // configured floor.
    if cleared_tokens < clear_at_least_tokens {
        tracing::debug!(
            cleared_tokens,
            clear_at_least_tokens,
            "tool-result clearing reclaimed less than the configured floor"
        );
    }

    if clear_tool_inputs {
        for (assistant_index, original_message) in out.iter_mut().enumerate() {
            let Some(cleared_call_ids) = cleared_calls_by_assistant.remove(&assistant_index) else {
                continue;
            };
            let mut message = original_message.clone();
            let Some(tool_calls) = message.tool_calls.as_mut() else {
                continue;
            };
            for call in tool_calls.iter_mut() {
                if cleared_call_ids.contains(call.id.as_str()) {
                    if let Some(function) = call.function.as_mut()
                        && function.arguments.len() > RETAINED_TOOL_INPUT_BYTES
                    {
                        // Valid JSON placeholder: providers send `arguments`
                        // verbatim; prose would break OpenAI tool-call parsing.
                        function.arguments = CLEARED_TOOL_INPUT_PLACEHOLDER.to_string();
                    }
                    // Freeform custom tool payloads ride in `text`, not
                    // `function.arguments` (see ToolCall::custom).
                    if call.text.as_ref().is_some_and(|text| text.len() > RETAINED_TOOL_INPUT_BYTES) {
                        call.text = Some(CLEARED_TOOL_INPUT_PLACEHOLDER.to_string());
                    }
                    call.thought_signature = None;
                }
            }
            // Tiny arguments can be cheaper than the JSON placeholder. Do
            // not spend more tokens on inputs than the results reclaimed.
            let input_growth =
                (message.estimate_tokens() as u64).saturating_sub(original_message.estimate_tokens() as u64);
            if input_growth <= cleared_tokens {
                *original_message = message;
                cleared_tokens = cleared_tokens.saturating_sub(input_growth);
            }
        }
    }

    tracing::debug!(
        original_tokens = estimated_tokens,
        projected_tokens = out
            .iter()
            .map(|message| message.estimate_tokens() as u64)
            .fold(0u64, u64::saturating_add),
        cleared_result_count,
        protected_batch_count = retained_batches.len(),
        first_changed_message_index = messages.iter().zip(&out).position(|(before, after)| before != after),
        "local tool-result clearing projection"
    );
    out
}
/// JSON placeholder for cleared tool-call inputs (must stay valid JSON).
pub(crate) const CLEARED_TOOL_INPUT_PLACEHOLDER: &str = "{\"cleared\":\"tool_input\"}";
// Keep ordinary command/path arguments intact instead of teaching providers
// to emit synthetic arguments that cannot pass the tool's declared schema.
const RETAINED_TOOL_INPUT_BYTES: usize = 1024;

/// Whether request assembly should apply local [`clear_old_tool_results`].
///
/// Local clearing and Anthropic `clear_tool_uses` are mutually exclusive:
/// native edits already reclaim tool bodies on the wire, so applying both
/// would double-shape the same history.
pub fn should_apply_local_tool_result_clearing(
    provider_name: &str,
    context_edits: bool,
    clearing_enabled: bool,
) -> bool {
    clearing_enabled && !(provider_name.eq_ignore_ascii_case("anthropic") && context_edits)
}

fn build_cleared_tool_result_stub(original: &Message, note: &str) -> Message {
    let mut stub = original.clone();
    // serde_json (not `{:?}`) so non-ASCII tool names / call ids stay valid JSON.
    let body = serde_json::json!({
        "cleared": "tool_result",
        "reason": "tool_result_clearing",
        "note": note,
        "tool": original.origin_tool.as_deref().unwrap_or("tool"),
        "tool_call_id": original.tool_call_id.as_deref().unwrap_or(""),
    })
    .to_string();
    stub.content = crate::llm::provider::MessageContent::Text(body);
    stub
}
