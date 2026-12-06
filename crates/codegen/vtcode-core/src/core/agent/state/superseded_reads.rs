//! Superseded file-read detection for request-only tool-result clearing.
//!
//! When a later read of the same file covers an earlier read, the earlier
//! result is redundant: clearing it loses no evidence, and keeping it spends
//! the recent-evidence budget on a duplicate. Session 20261125T050554Z read
//! `compose.rs` five times in one turn; the copies crowded distinct evidence
//! out of the retained window, so clearing removed files the model still
//! needed and it re-read them after every answer.

use hashbrown::{HashMap, HashSet};
use serde_json::Value;

use super::RequestHistoryAnalysis;
use crate::config::constants::tools;
use crate::llm::provider::Message;

/// Which part of a file one read result shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ReadExtent {
    /// The whole file.
    Full,
    /// Inclusive 1-based line range shown verbatim.
    Lines { start: usize, end: usize },
    /// A read whose extent cannot be compared; only an identical later call
    /// (same canonical arguments) supersedes it.
    Opaque(String),
}

impl ReadExtent {
    fn covers(&self, older: &ReadExtent) -> bool {
        match (self, older) {
            (ReadExtent::Full, _) => true,
            (ReadExtent::Lines { start, end }, ReadExtent::Lines { start: s, end: e }) => start <= s && e <= end,
            (ReadExtent::Opaque(newer), ReadExtent::Opaque(older)) => newer == older,
            _ => false,
        }
    }
}

#[derive(Debug)]
struct ReadIdentity {
    path: String,
    extent: ReadExtent,
}

/// Argument keys that leave a file-tool read showing the whole file.
const FULL_READ_KEYS: [&str; 3] = ["path", "action", "max_output_tokens"];

fn read_identity(tool_name: &str, args: &Value) -> Option<ReadIdentity> {
    match tool_name {
        tools::READ_FILE | tools::UNIFIED_FILE => {
            let object = args.as_object()?;
            let action = object.get("action").and_then(Value::as_str).unwrap_or("read");
            if !action.eq_ignore_ascii_case("read") {
                return None;
            }
            let path = object.get("path").and_then(Value::as_str).filter(|path| !path.is_empty())?;
            let extent = if object.keys().all(|key| FULL_READ_KEYS.contains(&key.as_str())) {
                ReadExtent::Full
            } else {
                ReadExtent::Opaque(args.to_string())
            };
            Some(ReadIdentity {
                path: crate::tools::normalised_code_search_path(path),
                extent,
            })
        }
        tools::EXEC_COMMAND | tools::UNIFIED_EXEC | tools::LEGACY_COMMAND_SESSION => {
            if let Some(target) = crate::tools::parse_exec_read_target(args) {
                // Piped or awk output is transformed, never the file's own
                // lines, so it can neither supersede nor be superseded by a
                // positioned read.
                return target.verbatim.then_some(ReadIdentity {
                    path: target.path,
                    extent: ReadExtent::Lines { start: target.start_line, end: target.end_line },
                });
            }
            let words = crate::tools::command_args::command_words(args).ok()??;
            match words.as_slice() {
                [program, path] if program == "cat" && !path.starts_with('-') => Some(ReadIdentity {
                    path: crate::tools::normalised_code_search_path(path),
                    extent: ReadExtent::Full,
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether a result shows the file content its call asked for. Errors,
/// truncated previews, and spooled references show less than their extent,
/// so they never supersede an earlier complete read.
fn result_is_complete(message: &Message) -> bool {
    let text = message.content.as_text();
    let Ok(value @ Value::Object(_)) = serde_json::from_str::<Value>(&text) else {
        // Plain-text results carry no incompleteness markers.
        return true;
    };
    let flagged = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
    !(value.get("error").is_some()
        || crate::tools::spool_reference::result_has_spool_reference(&value)
        || crate::tools::result_facts::ToolResultFacts::from_value(&value).content_truncated()
        || flagged("preview_truncated")
        || value.get("success").and_then(Value::as_bool) == Some(false))
}

/// Message indices of tool results whose file content a later complete read
/// of the same file fully covers.
pub(super) fn superseded_read_results(messages: &[Message], analysis: &RequestHistoryAnalysis) -> HashSet<usize> {
    // (result message index, identity) in message order.
    let mut reads: Vec<(usize, ReadIdentity)> = Vec::new();
    for batch in &analysis.batches {
        let Some(calls) = messages[batch.assistant_index].tool_calls.as_ref() else {
            continue;
        };
        for result in &batch.results {
            let Some(function) = calls.get(result.call_index).and_then(|call| call.function.as_ref()) else {
                continue;
            };
            let Ok(args) = function.parsed_arguments() else {
                continue;
            };
            if let Some(identity) = read_identity(function.name.as_str(), &args) {
                reads.push((result.message_index, identity));
            }
        }
    }
    reads.sort_by_key(|(index, _)| *index);

    // Newest-first: keep the complete reads seen so far per path and mark an
    // older read superseded when one of them covers it.
    let mut later_complete: HashMap<&str, Vec<&ReadExtent>> = HashMap::new();
    let mut superseded = HashSet::new();
    for (index, identity) in reads.iter().rev() {
        let covered = later_complete
            .get(identity.path.as_str())
            .is_some_and(|extents| extents.iter().any(|extent| extent.covers(&identity.extent)));
        if covered {
            superseded.insert(*index);
        } else if result_is_complete(&messages[*index]) {
            later_complete.entry(identity.path.as_str()).or_default().push(&identity.extent);
        }
    }
    superseded
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn identity(tool: &str, args: Value) -> Option<ReadIdentity> {
        read_identity(tool, &args)
    }

    #[test]
    fn read_identities_cover_full_ranged_and_opaque_reads() {
        let full = identity(tools::EXEC_COMMAND, json!({"cmd": "cat ./src/lib.rs"})).unwrap();
        assert_eq!(full.path, "src/lib.rs");
        assert_eq!(full.extent, ReadExtent::Full);
        let ranged = identity(tools::EXEC_COMMAND, json!({"cmd": "sed -n '10,20p' src/lib.rs"})).unwrap();
        assert_eq!(ranged.extent, ReadExtent::Lines { start: 10, end: 20 });
        assert_eq!(
            identity(tools::READ_FILE, json!({"path": "src/lib.rs", "max_output_tokens": 9000}))
                .unwrap()
                .extent,
            ReadExtent::Full
        );
        assert!(matches!(
            identity(tools::READ_FILE, json!({"path": "src/lib.rs", "offset": 5}))
                .unwrap()
                .extent,
            ReadExtent::Opaque(_)
        ));
        // Transformed output and non-reads have no identity.
        assert!(identity(tools::EXEC_COMMAND, json!({"cmd": "sed -n '1,9p' a.rs | wc -l"})).is_none());
        assert!(identity(tools::EXEC_COMMAND, json!({"cmd": "cat a.rs b.rs"})).is_none());
        assert!(identity(tools::UNIFIED_FILE, json!({"action": "write", "path": "a.rs"})).is_none());
    }

    #[test]
    fn coverage_requires_a_wider_or_identical_later_extent() {
        let lines = |start, end| ReadExtent::Lines { start, end };
        assert!(ReadExtent::Full.covers(&lines(1, 9)));
        assert!(lines(1, 100).covers(&lines(10, 20)));
        assert!(!lines(10, 20).covers(&lines(1, 100)));
        assert!(!lines(10, 20).covers(&ReadExtent::Full));
        assert!(!lines(1, 100).covers(&ReadExtent::Opaque("{}".into())));
        assert!(ReadExtent::Opaque("a".into()).covers(&ReadExtent::Opaque("a".into())));
        assert!(!ReadExtent::Opaque("a".into()).covers(&ReadExtent::Opaque("b".into())));
    }

    #[test]
    fn incomplete_results_never_supersede() {
        for body in [
            r#"{"error":"not found"}"#,
            r#"{"output":"head","spool_path":".vtcode/context/tool_outputs/x.txt"}"#,
            r#"{"output":"head","truncated":true}"#,
            r#"{"success":false}"#,
        ] {
            assert!(!result_is_complete(&Message::tool_response("c".into(), body.into())), "{body}");
        }
        assert!(result_is_complete(&Message::tool_response("c".into(), "plain text".into())));
        assert!(result_is_complete(&Message::tool_response("c".into(), r#"{"output":"x","exit_code":0}"#.into())));
    }
}
