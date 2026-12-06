//! Recovery guidance attached to failed tool results.
//!
//! Failure payloads tell the model what went wrong and what to do next through
//! a small set of keys (`failure_kind`, `next_action`, `fallback_tool`, ...).
//! Producers write them with the key constants below, and readers parse them
//! once through [`RecoveryGuidance`] so every consumer applies the same rules:
//! a missing, non-string, or blank value means "no guidance", and string values
//! are trimmed. Readers that probed keys by hand disagreed on those rules, so a
//! blank `next_action` became an empty recovery suggestion in one place and was
//! skipped in another.
//!
//! The `diagnosis` / `diagnostic` sub-objects reuse the name `next_action` in
//! their own schema; they are separate contracts and are not read here.

use serde_json::{Map, Value};

/// Machine-readable failure class, such as `policy` or `timeout`.
pub const FAILURE_KIND_KEY: &str = "failure_kind";
/// Plain-language instruction for the model's next step.
pub const NEXT_ACTION_KEY: &str = "next_action";
/// Tool the model should use instead of the failed one.
pub const FALLBACK_TOOL_KEY: &str = "fallback_tool";
/// Arguments for [`FALLBACK_TOOL_KEY`].
pub const FALLBACK_TOOL_ARGS_KEY: &str = "fallback_tool_args";
/// Whether repeating the same call can succeed.
pub const RETRYABLE_KEY: &str = "retryable";
/// Whether the turn can continue after this failure.
pub const IS_RECOVERABLE_KEY: &str = "is_recoverable";

/// Recovery guidance read once from a tool result object.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RecoveryGuidance<'a> {
    failure_kind: Option<&'a str>,
    next_action: Option<&'a str>,
    fallback_tool: Option<&'a str>,
    fallback_tool_args: Option<&'a Value>,
    retryable: Option<bool>,
    is_recoverable: Option<bool>,
}

impl<'a> RecoveryGuidance<'a> {
    /// Read guidance from `result`. Non-object results carry none.
    #[must_use]
    pub fn from_value(result: &'a Value) -> Self {
        result.as_object().map(Self::from_map).unwrap_or_default()
    }

    /// Read guidance from a result object.
    #[must_use]
    pub fn from_map(object: &'a Map<String, Value>) -> Self {
        Self {
            failure_kind: non_blank_str(object, FAILURE_KIND_KEY),
            next_action: non_blank_str(object, NEXT_ACTION_KEY),
            fallback_tool: non_blank_str(object, FALLBACK_TOOL_KEY),
            fallback_tool_args: object.get(FALLBACK_TOOL_ARGS_KEY).filter(|args| !args.is_null()),
            retryable: object.get(RETRYABLE_KEY).and_then(Value::as_bool),
            is_recoverable: object.get(IS_RECOVERABLE_KEY).and_then(Value::as_bool),
        }
    }

    /// Fill each field this guidance lacks from `fallback`, for payloads that
    /// carry guidance both at the top level and in a nested object.
    #[must_use]
    pub fn or(self, fallback: Self) -> Self {
        Self {
            failure_kind: self.failure_kind.or(fallback.failure_kind),
            next_action: self.next_action.or(fallback.next_action),
            fallback_tool: self.fallback_tool.or(fallback.fallback_tool),
            fallback_tool_args: self.fallback_tool_args.or(fallback.fallback_tool_args),
            retryable: self.retryable.or(fallback.retryable),
            is_recoverable: self.is_recoverable.or(fallback.is_recoverable),
        }
    }

    /// Failure class, trimmed; `None` when absent or blank.
    #[must_use]
    pub const fn failure_kind(&self) -> Option<&'a str> {
        self.failure_kind
    }

    /// Next-step instruction, trimmed; `None` when absent or blank.
    #[must_use]
    pub const fn next_action(&self) -> Option<&'a str> {
        self.next_action
    }

    /// Suggested replacement tool, trimmed; `None` when absent or blank.
    #[must_use]
    pub const fn fallback_tool(&self) -> Option<&'a str> {
        self.fallback_tool
    }

    /// Arguments for the fallback tool; `None` when absent or null.
    #[must_use]
    pub const fn fallback_tool_args(&self) -> Option<&'a Value> {
        self.fallback_tool_args
    }

    /// Whether repeating the call can succeed; `None` when unstated.
    #[must_use]
    pub const fn retryable(&self) -> Option<bool> {
        self.retryable
    }

    /// Whether the turn can continue; `None` when unstated.
    #[must_use]
    pub const fn is_recoverable(&self) -> Option<bool> {
        self.is_recoverable
    }
}

fn non_blank_str<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_trimmed_guidance() {
        let result = json!({
            "failure_kind": " policy ",
            "next_action": "  Ask the user.\n",
            "fallback_tool": "read_file",
            "fallback_tool_args": {"path": "a.rs"},
            "retryable": false,
            "is_recoverable": true,
        });
        let guidance = RecoveryGuidance::from_value(&result);
        assert_eq!(guidance.failure_kind(), Some("policy"));
        assert_eq!(guidance.next_action(), Some("Ask the user."));
        assert_eq!(guidance.fallback_tool(), Some("read_file"));
        assert_eq!(guidance.fallback_tool_args(), Some(&json!({"path": "a.rs"})));
        assert_eq!(guidance.retryable(), Some(false));
        assert_eq!(guidance.is_recoverable(), Some(true));
    }

    #[test]
    fn blank_null_and_mistyped_values_mean_no_guidance() {
        let result = json!({
            "failure_kind": "",
            "next_action": "   ",
            "fallback_tool": 7,
            "fallback_tool_args": null,
            "retryable": "false",
            "is_recoverable": null,
        });
        assert_eq!(RecoveryGuidance::from_value(&result), RecoveryGuidance::default());
        assert_eq!(RecoveryGuidance::from_value(&json!("text")), RecoveryGuidance::default());
    }

    #[test]
    fn or_fills_only_missing_fields() {
        let top = json!({"next_action": "top", "fallback_tool": " "});
        let nested = json!({"next_action": "nested", "fallback_tool": "grep", "retryable": true});
        let merged = RecoveryGuidance::from_value(&top).or(RecoveryGuidance::from_value(&nested));
        assert_eq!(merged.next_action(), Some("top"));
        assert_eq!(merged.fallback_tool(), Some("grep"));
        assert_eq!(merged.retryable(), Some(true));
    }
}
