//! Thinking block-binding controls (`thinking-binding-controls-2026-08-01`).
//!
//! On models that preserve thinking across turns, each thinking block is bound
//! to the `system` / `tools` / message prefix that produced it. Replaying the
//! block after any earlier part of the conversation changed fails that check.
//! With `thinking.block_binding.prefix_mismatch_behavior` unset the outcome is
//! undefined (a 400 or not); setting it makes the outcome deterministic, and
//! the response then reports every affected block in `input_transformations`.

use serde_json::{Value, json};
use vtcode_config::core::ThinkingPrefixMismatchBehavior;

use super::capabilities::{preserves_thinking_across_turns, thinking_is_on};

/// Beta that accepts `thinking.block_binding` and adds `input_transformations`
/// to responses. A request that sends the field without it gets a 400.
pub(super) const THINKING_BINDING_CONTROLS_BETA: &str = "thinking-binding-controls-2026-08-01";

const THINKING_DROPPED: &str = "thinking_dropped";
const THINKING_MISMATCH_ALLOWED: &str = "thinking_mismatch_allowed";
const MODEL_BINDING_MISMATCH: &str = "model_binding_mismatch";

/// Sets `thinking.block_binding` on the serialized request when every gate
/// holds: the behavior is not `off`, the endpoint is the first-party Claude
/// API (Anthropic-compatible endpoints reject the unknown field), the model
/// preserves thinking across turns, and thinking is `adaptive` (the only type
/// that accepts the field; `between_tools` takes no other field).
pub(super) fn apply_block_binding(
    body: &mut Value,
    behavior: ThinkingPrefixMismatchBehavior,
    first_party_endpoint: bool,
    resolved_model: &str,
    default_model: &str,
) {
    let Some(wire_value) = behavior.wire_value() else {
        return;
    };
    if !first_party_endpoint || !preserves_thinking_across_turns(resolved_model, default_model) {
        return;
    }
    let Some(body) = body.as_object_mut() else {
        return;
    };
    if !body.contains_key("thinking") && thinking_is_on(None, resolved_model, default_model) {
        body.insert("thinking".to_owned(), json!({ "type": "adaptive" }));
    }
    let Some(thinking) = body.get_mut("thinking").and_then(Value::as_object_mut) else {
        return;
    };
    if thinking.get("type").and_then(Value::as_str) == Some("adaptive") {
        thinking.insert("block_binding".to_owned(), json!({ "prefix_mismatch_behavior": wire_value }));
    }
}

/// Whether the serialized request needs the binding-controls beta header.
/// Derived from the final body so the header always matches what is sent,
/// including bodies rewritten for a refusal retry.
pub(super) fn requires_beta(body: &Value) -> bool {
    body.get("thinking")
        .and_then(|thinking| thinking.get("block_binding"))
        .is_some()
}

/// Counts of one response's `input_transformations` entries.
#[derive(Debug, Default, PartialEq, Eq)]
struct TransformationSummary<'a> {
    entries: usize,
    /// Blocks dropped because the replayed prefix (or account) changed.
    unexpected_drops: usize,
    /// Blocks that failed the prefix check but still reached the model.
    mismatch_allowed: usize,
    /// Blocks dropped because the conversation switched models (expected).
    model_switch_drops: usize,
    first_unexpected_path: Option<&'a str>,
    first_unexpected_reason: Option<&'a str>,
}

impl TransformationSummary<'_> {
    fn has_unexpected(&self) -> bool {
        self.unexpected_drops > 0 || self.mismatch_allowed > 0
    }
}

fn summarize(transformations: Option<&Value>) -> Option<TransformationSummary<'_>> {
    let entries = transformations
        .and_then(Value::as_array)
        .filter(|entries| !entries.is_empty())?;
    let mut summary = TransformationSummary {
        entries: entries.len(),
        ..TransformationSummary::default()
    };
    for entry in entries {
        let reason = entry.get("reason").and_then(Value::as_str);
        let unexpected = match entry.get("type").and_then(Value::as_str) {
            Some(THINKING_DROPPED) if reason == Some(MODEL_BINDING_MISMATCH) => {
                summary.model_switch_drops += 1;
                false
            }
            Some(THINKING_DROPPED) => {
                summary.unexpected_drops += 1;
                true
            }
            Some(THINKING_MISMATCH_ALLOWED) => {
                summary.mismatch_allowed += 1;
                true
            }
            _ => false,
        };
        if unexpected && summary.first_unexpected_path.is_none() {
            summary.first_unexpected_path = entry.get("path").and_then(Value::as_str);
            summary.first_unexpected_reason = reason;
        }
    }
    Some(summary)
}

/// How many distinct history edits are remembered for warn-once deduplication.
const WARNED_EDIT_CAPACITY: usize = 32;

/// Recently warned history edits, oldest first. `drop_block` applies to one
/// request only, so a stale block is dropped again on every later request of
/// the conversation; warning once per distinct edit keeps the signal without
/// repeating it every turn. Remembering a bounded set (not just the latest)
/// keeps concurrent sessions and subagents from re-warning each other's
/// edits.
static WARNED_EDITS: parking_lot::Mutex<std::collections::VecDeque<String>> =
    parking_lot::Mutex::new(std::collections::VecDeque::new());

/// Records `signature` and reports whether it was not warned recently.
fn is_new_edit(signature: String) -> bool {
    let mut warned = WARNED_EDITS.lock();
    if warned.iter().any(|seen| *seen == signature) {
        return false;
    }
    if warned.len() == WARNED_EDIT_CAPACITY {
        warned.pop_front();
    }
    warned.push_back(signature);
    true
}

impl TransformationSummary<'_> {
    fn edit_signature(&self, model: &str) -> String {
        format!(
            "{model}|{}|{}|{}|{}",
            self.first_unexpected_path.unwrap_or(""),
            self.first_unexpected_reason.unwrap_or(""),
            self.unexpected_drops,
            self.mismatch_allowed
        )
    }
}

/// Logs the response's `input_transformations` entries without their content.
///
/// A dropped or mismatch-allowed block caused by a prefix change means the
/// harness edited history it already sent: that is a warning, once per
/// distinct edit. Repeats of the same edit and drops caused by a model switch
/// are expected and logged at debug level.
pub(super) fn log_input_transformations(model: &str, transformations: Option<&Value>) {
    let Some(summary) = summarize(transformations) else {
        return;
    };
    if summary.has_unexpected() && is_new_edit(summary.edit_signature(model)) {
        tracing::warn!(
            provider = "anthropic",
            model,
            entries = summary.entries,
            dropped = summary.unexpected_drops,
            mismatch_allowed = summary.mismatch_allowed,
            model_switch_drops = summary.model_switch_drops,
            first_path = summary.first_unexpected_path.unwrap_or(""),
            first_reason = summary.first_unexpected_reason.unwrap_or(""),
            "thinking blocks failed the preserved-thinking prefix check: replayed history changed after they were produced"
        );
    } else {
        tracing::debug!(
            provider = "anthropic",
            model,
            entries = summary.entries,
            model_switch_drops = summary.model_switch_drops,
            dropped = summary.unexpected_drops,
            mismatch_allowed = summary.mismatch_allowed,
            "input_transformations: no new history edit"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONNET_5_5: &str = "claude-sonnet-5-5";

    fn adaptive_body() -> Value {
        json!({ "model": SONNET_5_5, "thinking": { "type": "adaptive", "display": "updates" } })
    }

    #[test]
    fn adaptive_preserved_thinking_request_gets_configured_behavior() {
        for (behavior, wire) in [
            (ThinkingPrefixMismatchBehavior::DropBlock, "drop_block"),
            (ThinkingPrefixMismatchBehavior::Error, "error"),
        ] {
            let mut body = adaptive_body();
            apply_block_binding(&mut body, behavior, true, SONNET_5_5, SONNET_5_5);
            assert_eq!(
                body["thinking"],
                json!({
                    "type": "adaptive",
                    "display": "updates",
                    "block_binding": { "prefix_mismatch_behavior": wire },
                })
            );
            assert!(requires_beta(&body));
        }
    }

    #[test]
    fn block_binding_is_omitted_when_any_gate_fails() {
        let cases = [
            (ThinkingPrefixMismatchBehavior::Off, true, SONNET_5_5, adaptive_body()),
            (ThinkingPrefixMismatchBehavior::DropBlock, false, SONNET_5_5, adaptive_body()),
            (ThinkingPrefixMismatchBehavior::DropBlock, true, "claude-sonnet-4-6", adaptive_body()),
            (
                ThinkingPrefixMismatchBehavior::DropBlock,
                true,
                SONNET_5_5,
                json!({ "thinking": { "type": "between_tools" } }),
            ),
        ];
        for (behavior, first_party, model, mut body) in cases {
            let before = body.clone();
            apply_block_binding(&mut body, behavior, first_party, model, model);
            assert_eq!(body, before, "{behavior:?} first_party={first_party} model={model}");
            assert!(!requires_beta(&body));
        }
    }

    #[test]
    fn implicit_default_thinking_gets_binding_only_when_enabled() {
        let original = json!({ "model": SONNET_5_5 });
        for (behavior, first_party, expected, beta) in [
            (
                ThinkingPrefixMismatchBehavior::DropBlock,
                true,
                json!({ "model": SONNET_5_5, "thinking": {
                    "type": "adaptive", "block_binding": { "prefix_mismatch_behavior": "drop_block" }
                }}),
                true,
            ),
            (
                ThinkingPrefixMismatchBehavior::Error,
                true,
                json!({ "model": SONNET_5_5, "thinking": {
                    "type": "adaptive", "block_binding": { "prefix_mismatch_behavior": "error" }
                }}),
                true,
            ),
            (ThinkingPrefixMismatchBehavior::Off, true, original.clone(), false),
            (ThinkingPrefixMismatchBehavior::Error, false, original.clone(), false),
        ] {
            let mut body = original.clone();
            apply_block_binding(&mut body, behavior, first_party, SONNET_5_5, SONNET_5_5);
            assert_eq!(body, expected);
            assert_eq!(requires_beta(&body), beta);
        }
    }

    #[test]
    fn summary_separates_history_edits_from_model_switches() {
        assert_eq!(summarize(None), None);
        assert_eq!(summarize(Some(&json!([]))), None);
        assert_eq!(summarize(Some(&json!({ "unexpected": true }))), None);

        let transformations = json!([
            { "type": "thinking_dropped", "path": "messages.9.content.0", "reason": "model_binding_mismatch" },
            { "type": "thinking_dropped", "path": "messages.7.content.0", "reason": "prefix_binding_mismatch" },
            { "type": "thinking_mismatch_allowed", "path": "messages.3.content.0", "reason": "prefix_binding_mismatch" },
            { "type": "thinking_dropped", "path": "messages.11.content.0", "reason": "organization_binding_mismatch" },
            { "type": "future_entry" },
        ]);
        let summary = summarize(Some(&transformations)).expect("non-empty summary");
        assert_eq!(
            summary,
            TransformationSummary {
                entries: 5,
                unexpected_drops: 2,
                mismatch_allowed: 1,
                model_switch_drops: 1,
                first_unexpected_path: Some("messages.7.content.0"),
                first_unexpected_reason: Some("prefix_binding_mismatch"),
            }
        );
        assert!(summary.has_unexpected());

        let model_switch_only = json!([
            { "type": "thinking_dropped", "path": "messages.1.content.0", "reason": "model_binding_mismatch" },
        ]);
        let summary = summarize(Some(&model_switch_only)).expect("non-empty summary");
        assert_eq!(summary.model_switch_drops, 1);
        assert!(!summary.has_unexpected());
        assert_eq!(summary.first_unexpected_path, None);
    }

    #[test]
    fn the_same_history_edit_warns_once() {
        let edit = json!([
            { "type": "thinking_dropped", "path": "messages.7.content.0", "reason": "prefix_binding_mismatch" },
        ]);
        let later_edit = json!([
            { "type": "thinking_dropped", "path": "messages.12.content.0", "reason": "prefix_binding_mismatch" },
        ]);
        let signature = |value: &Value| summarize(Some(value)).expect("summary").edit_signature(SONNET_5_5);
        assert!(is_new_edit(signature(&edit)));
        assert!(!is_new_edit(signature(&edit)), "a repeat of the same drop must not warn again");
        assert!(is_new_edit(signature(&later_edit)));
        assert!(!is_new_edit(signature(&edit)), "alternating sessions must not re-warn a recent edit");
        for index in 0..WARNED_EDIT_CAPACITY {
            assert!(is_new_edit(format!("filler-{index}")));
        }
        assert!(is_new_edit(signature(&edit)), "an edit evicted from the bounded set warns again");
    }
}
