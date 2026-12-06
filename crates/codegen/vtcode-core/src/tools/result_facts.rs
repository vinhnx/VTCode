//! Parse-once facts about a tool result.
//!
//! Tool results travel as untyped JSON, and producers disagree on spelling:
//! `read_file` reports `is_truncated`, command sessions report
//! `output_truncated`, previews report `truncated`. Readers that each checked
//! their own subset of those keys drifted apart, so a capped read could look
//! complete to one consumer and partial to another. [`ToolResultFacts`] reads
//! the shared facts once, with one rule per fact, and every consumer that needs
//! them asks this type instead of probing keys by hand.
//!
//! Keys with a narrower meaning stay with the readers that need them:
//! `query_truncated` (a match list was capped, not the content),
//! `preview_truncated` (a request-time projection), `result_ref_only` and
//! `spool_ref_only` (the model saw a reference instead of content).

use serde_json::Value;

use super::spool_reference::{SPOOL_PATH_KEY, result_has_spool_reference};

/// Content was cut short (previews, paged reads).
pub const TRUNCATED_KEY: &str = "truncated";
/// Command-session output was cut short.
pub const OUTPUT_TRUNCATED_KEY: &str = "output_truncated";
/// File-read content was capped (`read_file` metadata).
pub const IS_TRUNCATED_KEY: &str = "is_truncated";
/// Exit status of a finished command.
pub const EXIT_CODE_KEY: &str = "exit_code";
/// Identifier of a command that is still running.
pub const PROCESS_ID_KEY: &str = "process_id";
/// Kind of payload a command result carries, set by specialized executors.
pub const CONTENT_TYPE_KEY: &str = "content_type";
/// [`CONTENT_TYPE_KEY`] value of a `git diff` result rendered as a diff.
pub const GIT_DIFF_CONTENT_TYPE: &str = "git_diff";
/// [`CONTENT_TYPE_KEY`] value of a read-only inspection command result.
pub const EXEC_INSPECT_CONTENT_TYPE: &str = "exec_inspect";

/// Every key that means "the content shown is less than the content produced".
const CONTENT_TRUNCATION_KEYS: [&str; 3] = [TRUNCATED_KEY, OUTPUT_TRUNCATED_KEY, IS_TRUNCATED_KEY];

/// Facts shared by every consumer of a tool result, read once from its JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolResultFacts<'a> {
    exit_code: Option<i64>,
    process_running: bool,
    spool_path: Option<&'a str>,
    content_truncated: bool,
    content_type: Option<&'a str>,
}

impl<'a> ToolResultFacts<'a> {
    /// Read the facts from `result`. Non-object results carry none of them.
    #[must_use]
    pub fn from_value(result: &'a Value) -> Self {
        let exit_code = result.get(EXIT_CODE_KEY).and_then(parse_exit_code);
        let spool_path = if result_has_spool_reference(result) {
            result.get(SPOOL_PATH_KEY).and_then(Value::as_str)
        } else {
            None
        };
        Self {
            exit_code,
            process_running: exit_code.is_none() && result.get(PROCESS_ID_KEY).is_some_and(|id| !id.is_null()),
            spool_path,
            content_truncated: CONTENT_TRUNCATION_KEYS
                .iter()
                .any(|key| result.get(*key).and_then(Value::as_bool) == Some(true)),
            content_type: result.get(CONTENT_TYPE_KEY).and_then(Value::as_str),
        }
    }

    /// Exit status of a finished command. Values beyond `i64` (only possible
    /// from a `u64`) saturate to `i64::MAX` so they still read as failures.
    #[must_use]
    pub const fn exit_code(&self) -> Option<i64> {
        self.exit_code
    }

    /// Exit status narrowed for the `i32` event contract
    /// (`ToolOutputItem.exit_code`); `None` when it does not fit.
    #[must_use]
    pub fn exit_code_i32(&self) -> Option<i32> {
        self.exit_code.and_then(|code| i32::try_from(code).ok())
    }

    /// Whether the result describes a command that has not exited yet.
    #[must_use]
    pub const fn process_running(&self) -> bool {
        self.process_running
    }

    /// Whether the command (if any) did not fail. Results without an exit
    /// code (non-command tools, still-running commands) are not failures.
    #[must_use]
    pub const fn command_succeeded(&self) -> bool {
        match self.exit_code {
            Some(code) => code == 0,
            None => true,
        }
    }

    /// Usable spool path holding the full output. `None` for an absent, null,
    /// blank, or non-string path; use
    /// [`super::spool_reference::result_has_spool_reference`] when a malformed
    /// value must still count as spooled.
    #[must_use]
    pub const fn spool_path(&self) -> Option<&'a str> {
        self.spool_path
    }

    /// Whether the content shown was cut short under any producer's spelling.
    #[must_use]
    pub const fn content_truncated(&self) -> bool {
        self.content_truncated
    }

    /// Payload kind set by a specialized executor, such as
    /// [`GIT_DIFF_CONTENT_TYPE`] or [`EXEC_INSPECT_CONTENT_TYPE`].
    #[must_use]
    pub const fn content_type(&self) -> Option<&'a str> {
        self.content_type
    }

    /// Whether the result is a rendered `git diff`.
    #[must_use]
    pub fn is_git_diff(&self) -> bool {
        self.content_type == Some(GIT_DIFF_CONTENT_TYPE)
    }

    /// Whether the result is a read-only inspection command's output.
    #[must_use]
    pub fn is_exec_inspect(&self) -> bool {
        self.content_type == Some(EXEC_INSPECT_CONTENT_TYPE)
    }
}

fn parse_exit_code(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().map(|code| i64::try_from(code).unwrap_or(i64::MAX)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_content_truncation_spelling_counts_and_false_does_not() {
        for key in CONTENT_TRUNCATION_KEYS {
            let truncated = json!({ key: true });
            assert!(ToolResultFacts::from_value(&truncated).content_truncated(), "{key}");
            let complete = json!({ key: false });
            assert!(!ToolResultFacts::from_value(&complete).content_truncated(), "{key}");
        }
    }

    #[test]
    fn content_type_predicates_match_only_their_own_kind() {
        let diff = json!({ CONTENT_TYPE_KEY: GIT_DIFF_CONTENT_TYPE });
        let inspect = json!({ CONTENT_TYPE_KEY: EXEC_INSPECT_CONTENT_TYPE });
        let other = json!({ CONTENT_TYPE_KEY: "web_page" });
        assert!(ToolResultFacts::from_value(&diff).is_git_diff());
        assert!(!ToolResultFacts::from_value(&diff).is_exec_inspect());
        assert!(ToolResultFacts::from_value(&inspect).is_exec_inspect());
        assert!(!ToolResultFacts::from_value(&inspect).is_git_diff());
        assert_eq!(ToolResultFacts::from_value(&other).content_type(), Some("web_page"));
        assert!(!ToolResultFacts::from_value(&other).is_git_diff());
        assert_eq!(ToolResultFacts::from_value(&json!({})).content_type(), None);
    }

    #[test]
    fn narrower_truncation_keys_are_not_content_truncation() {
        for key in [
            "query_truncated",
            "preview_truncated",
            "result_ref_only",
            "spool_ref_only",
        ] {
            let value = json!({ key: true });
            assert!(!ToolResultFacts::from_value(&value).content_truncated(), "{key}");
        }
    }

    #[test]
    fn spool_path_follows_the_spool_reference_rules() {
        let spooled = json!({"spool_path": ".vtcode/context/tool_outputs/a.txt"});
        assert_eq!(ToolResultFacts::from_value(&spooled).spool_path(), Some(".vtcode/context/tool_outputs/a.txt"));
        for value in [
            json!({"spool_path": null}),
            json!({"spool_path": "  "}),
            json!({"output": "x"}),
        ] {
            assert_eq!(ToolResultFacts::from_value(&value).spool_path(), None, "{value}");
        }
    }

    #[test]
    fn exit_codes_decide_command_success() {
        let failed = json!({"exit_code": 2});
        let facts = ToolResultFacts::from_value(&failed);
        assert_eq!(facts.exit_code(), Some(2));
        assert!(!facts.command_succeeded());
        assert!(!facts.process_running());

        let ok = json!({"exit_code": 0u64});
        assert_eq!(ToolResultFacts::from_value(&ok).exit_code(), Some(0));
        assert!(ToolResultFacts::from_value(&ok).command_succeeded());

        let negative = json!({"exit_code": -1});
        assert_eq!(ToolResultFacts::from_value(&negative).exit_code(), Some(-1));

        // Windows crash statuses are u32 values beyond i32 (0xC0000005); they
        // must stay failures even though the i32 event field cannot hold them.
        let access_violation = json!({"exit_code": 3_221_225_477u64});
        let facts = ToolResultFacts::from_value(&access_violation);
        assert_eq!(facts.exit_code(), Some(3_221_225_477));
        assert_eq!(facts.exit_code_i32(), None);
        assert!(!facts.command_succeeded());

        let beyond_i64 = json!({"exit_code": u64::MAX});
        assert_eq!(ToolResultFacts::from_value(&beyond_i64).exit_code(), Some(i64::MAX));
        assert!(!ToolResultFacts::from_value(&beyond_i64).command_succeeded());
        assert_eq!(ToolResultFacts::from_value(&json!({"exit_code": -1})).exit_code_i32(), Some(-1));
    }

    #[test]
    fn running_process_and_non_command_results_are_not_failures() {
        let running = json!({"process_id": "run-1", "output": "partial"});
        let facts = ToolResultFacts::from_value(&running);
        assert!(facts.process_running());
        assert!(facts.command_succeeded());
        assert_eq!(facts.exit_code(), None);

        let exited = json!({"process_id": "run-1", "exit_code": 1});
        assert!(!ToolResultFacts::from_value(&exited).process_running());

        let read = json!({"content": "fn main() {}"});
        let facts = ToolResultFacts::from_value(&read);
        assert!(facts.command_succeeded());
        assert!(!facts.process_running());
    }
}
