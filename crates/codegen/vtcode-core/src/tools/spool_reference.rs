//! The one definition of "this tool result points at a spool file".
//!
//! Output processing can keep a complete command result inline while still
//! attaching `spool_path` (an explicit `max_output_tokens` budget that fits the
//! output), and it can replace oversized output with a preview plus the same
//! key. Consumers that must not treat a partial view as complete content (read
//! supersession, source-inspection credit, navigation evidence) all key off
//! this marker, so the spelling lives here once instead of three diverging
//! copies.
//!
//! The predicate is deliberately conservative: a result that carries a usable
//! spool reference is treated as possibly partial even when its inline text is
//! complete. Relaxing that (crediting complete inline output) is a behavior
//! change that needs an audit of every producer of `spool_path`, so it must be
//! made here, for every consumer at once.

use serde_json::Value;

/// Key naming the spool file that holds a result's full output.
pub(crate) const SPOOL_PATH_KEY: &str = "spool_path";

/// Whether `result` carries a usable spool reference. An explicit `null` or a
/// blank string means "not spooled" and does not count.
#[must_use]
pub fn result_has_spool_reference(result: &Value) -> bool {
    match result.get(SPOOL_PATH_KEY) {
        None | Some(Value::Null) => false,
        Some(Value::String(path)) => !path.trim().is_empty(),
        Some(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_usable_spool_path_counts_as_a_reference() {
        assert!(result_has_spool_reference(&json!({"spool_path": ".vtcode/context/tool_outputs/x.txt"})));
        // Non-string values are malformed but still signal a spool: stay conservative.
        assert!(result_has_spool_reference(&json!({"spool_path": 7})));
        assert!(result_has_spool_reference(&json!({"spool_path": ["a"]})));
    }

    #[test]
    fn absent_null_and_blank_paths_mean_not_spooled() {
        assert!(!result_has_spool_reference(&json!({"output": "x"})));
        assert!(!result_has_spool_reference(&json!({"spool_path": null})));
        assert!(!result_has_spool_reference(&json!({"spool_path": ""})));
        assert!(!result_has_spool_reference(&json!({"spool_path": "  \t"})));
        assert!(!result_has_spool_reference(&json!("spool_path")), "non-object results never carry one");
        assert!(!result_has_spool_reference(&Value::Null));
    }

    #[test]
    fn complete_inline_output_with_a_spool_path_still_counts() {
        // Pins the conservative contract documented above: output processing keeps
        // `output` inline and retains `spool_path` when the budget fits, and this
        // predicate does not try to tell that apart from a preview.
        assert!(result_has_spool_reference(&json!({
            "output": "complete",
            "spool_path": ".vtcode/context/tool_outputs/exec_command_1.txt",
            "spool_complete": true,
            "exit_code": 0,
        })));
    }
}
