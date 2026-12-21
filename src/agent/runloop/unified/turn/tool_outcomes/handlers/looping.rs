use crate::agent::runloop::unified::tool_pipeline::is_command_launch_tool_name;
use std::borrow::Cow;
use std::time::Duration;

use serde_json::{Value, json};
use vtcode_core::config::constants::tools as tool_names;
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_core::tools::tool_intent;

pub(super) use crate::agent::runloop::unified::tool_reads::spool_chunk_read_path;
use crate::agent::runloop::unified::tool_reads::{is_read_file_style_call, read_file_path_arg};
// Read-offset / read-limit field aliases are the canonical vocabulary owned by
// `tool_outcomes::read_extent` — the single source of truth shared with the
// cross-turn dedup normalizer and the summarization gate. The family-cap slice
// suffix distinguishes `off=` from `lim=`, so it consumes the two lists
// separately. Previously each site kept its own drifting copy; delegating here
// guarantees they can never diverge (which used to falsely collapse paginated
// reads into one family key and deadlock the agent on large files).
use crate::agent::runloop::unified::turn::tool_outcomes::read_extent::{LIMIT_KEYS, OFFSET_KEYS};

fn compact_loop_key_part(value: &str, max_chars: usize) -> String {
    let value = value.trim();
    let mut chars = value.chars();
    let mut prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        // A readable prefix alone merges distinct commands, paths, and queries.
        // Keep the key bounded without discarding the full value's identity.
        prefix.push('#');
        prefix.push_str(&vtcode_commons::utils::calculate_sha256(value.as_bytes()));
    }
    prefix
}

fn compact_loop_text(value: &str, max_chars: usize) -> String {
    let collapsed = value.split_whitespace().fold(String::new(), |mut acc, s| {
        if !acc.is_empty() {
            acc.push(' ');
        }
        acc.push_str(s);
        acc
    });
    compact_loop_key_part(&collapsed, max_chars)
}

fn normalize_shell_command_text(value: &str, max_chars: usize) -> String {
    compact_loop_text(&value.chars().filter(|ch| !matches!(ch, '\'' | '"')).collect::<String>(), max_chars)
}

fn normalized_shell_command_arg(args: &Value, max_chars: usize) -> Option<String> {
    vtcode_core::tools::command_args::command_text(args)
        .ok()
        .flatten()
        .map(|command| normalize_shell_command_text(&command, max_chars))
        .filter(|command| !command.is_empty())
}

fn first_arg_value_by_keys<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| args.get(*key))
}

fn has_any_arg_by_keys(args: &Value, keys: &[&str]) -> bool {
    first_arg_value_by_keys(args, keys).is_some()
}

fn read_file_has_offset_arg(args: &Value) -> bool {
    has_any_arg_by_keys(args, OFFSET_KEYS)
}

fn read_file_offset_value(args: &Value) -> Option<usize> {
    first_arg_value_by_keys(args, OFFSET_KEYS).and_then(|value| {
        value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .or_else(|| value.as_str().and_then(|s| s.parse::<usize>().ok()))
    })
}

fn read_file_has_limit_arg(args: &Value) -> bool {
    has_any_arg_by_keys(args, LIMIT_KEYS)
}

fn read_file_limit_value(args: &Value) -> Option<usize> {
    first_arg_value_by_keys(args, LIMIT_KEYS).and_then(|value| {
        value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .or_else(|| value.as_str().and_then(|s| s.parse::<usize>().ok()))
    })
}

/// Read-only flag. `unified_file`/`read_file` honor `raw` (bypass LLM
/// summarization). Two reads of the same path + same slice but different `raw`
/// modes return *different* payloads, so they must not be treated as the same
/// family call. `true`/`false`/absent are all distinct suffixes.
fn read_file_raw_flag(args: &Value) -> Option<bool> {
    args.get("raw").and_then(Value::as_bool)
}

/// Build a slice descriptor for a read-file call so the family-cap can
/// distinguish paginated reads of the same path.
///
/// The cap exists to stop true retry loops (same path + same slice, repeated
/// verbatim). When the model paginates — same path, different `offset`/`limit`
/// — or flips `raw` to bypass summarization, those are *different* logical
/// reads, not retries. Without this suffix, four reads of one large file with
/// four different `offset`/`limit` pairs all collapse into one family key and
/// trip the cap at 4, even though no slice was read twice. That forces a
/// tool-free recovery pass that produces a garbage final answer.
///
/// The suffix includes only fields that change *what* is read:
/// - `offset`/`offset_lines`/`offset_bytes` -> `off=<n>`
/// - `limit`/`page_size_lines`/`max_lines`/`chunk_lines` -> `lim=<n>`
/// - `raw` -> `raw=<bool>`
///
/// Fields that are absent contribute nothing, so a bare default read
/// (`{path}` with no offset/limit/raw) still produces the same key it did
/// before — only paginated/raw-flipped reads gain suffixes.
fn read_file_slice_suffix(args: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(offset) = read_file_offset_value(args) {
        parts.push(format!("off={offset}"));
    }
    if let Some(limit) = read_file_limit_value(args) {
        parts.push(format!("lim={limit}"));
    }
    if let Some(raw) = read_file_raw_flag(args) {
        parts.push(format!("raw={raw}"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("::{}", parts.join("::"))
    }
}

pub(crate) fn shell_run_signature(canonical_tool_name: &str, args: &Value) -> Option<String> {
    // The family-key prefix must stay stable across internal tool renames
    // (e.g. `command_session_internal` -> `command_session`) so loop detection
    // keeps working. Use the stable label.
    if !tool_intent::is_command_run_tool_call(canonical_tool_name, args) {
        return None;
    }

    let command = normalized_shell_command_arg(args, 200)?;
    Some(format!("command_session::{}", command))
}

/// First-line error signature for a failed shell execution, used to key
/// cross-turn identical-failure streaks. Only the first line is kept:
/// trailing lines are usually context, and absolute paths are stable within
/// a session so they do not need scrubbing. Returns `None` when there is no
/// failure-like status or no error text, so textless failures never
/// false-streak.
pub(crate) fn shell_failure_error_signature(
    status: &crate::agent::runloop::unified::tool_pipeline::ToolExecutionStatus,
) -> Option<String> {
    use crate::agent::runloop::unified::tool_pipeline::ToolExecutionStatus;
    let text = match status {
        ToolExecutionStatus::Success { output, command_success: false, .. } => {
            const ERROR_BODY_FIELDS: [&str; 5] = ["stderr", "output", "stdout", "preview", "content"];
            ERROR_BODY_FIELDS
                .iter()
                .filter_map(|field| output.get(*field).and_then(Value::as_str))
                .flat_map(str::lines)
                .map(str::trim)
                .find(|line| !line.is_empty())?
                .to_string()
        }
        ToolExecutionStatus::Failure { error } | ToolExecutionStatus::Timeout { error } => {
            error.message.lines().map(str::trim).find(|line| !line.is_empty())?.to_string()
        }
        _ => return None,
    };
    let signature = compact_loop_text(&text, 160);
    (!signature.is_empty()).then_some(signature)
}

pub(super) fn maybe_apply_spool_read_offset_hint(
    tool_registry: &mut ToolRegistry,
    canonical_tool_name: &str,
    args: &Value,
) -> Value {
    if !is_read_file_style_call(canonical_tool_name, args) {
        return args.clone();
    }

    let Some(path) = spool_chunk_read_path(canonical_tool_name, args) else {
        return args.clone();
    };

    let Some((next_offset, chunk_limit)) =
        tool_registry.find_recent_read_file_spool_progress(path, Duration::from_secs(180))
    else {
        return args.clone();
    };

    let requested_offset = read_file_offset_value(args);
    let should_advance_offset = match requested_offset {
        Some(existing) => existing < next_offset,
        None => true,
    };
    let should_fill_offset = !read_file_has_offset_arg(args);

    let mut adjusted = args.clone();
    let keep_existing_limit = read_file_has_limit_arg(&adjusted);
    if let Some(obj) = adjusted.as_object_mut() {
        if should_fill_offset || should_advance_offset {
            obj.insert("offset".to_string(), json!(next_offset));
        }
        if !keep_existing_limit {
            obj.insert("limit".to_string(), json!(chunk_limit));
        }
        if should_fill_offset || should_advance_offset || !keep_existing_limit {
            tracing::debug!(
                tool = canonical_tool_name,
                path = path,
                requested_offset = requested_offset.unwrap_or(0),
                next_offset,
                chunk_limit,
                "Applied spool read continuation hint to avoid repeated identical chunk reads"
            );
        }
    }
    adjusted
}

pub(super) fn task_tracker_create_signature(tool_name: &str, args: &Value) -> Option<String> {
    if tool_name != tool_names::TASK_TRACKER {
        return None;
    }

    let action = args.get("action").and_then(Value::as_str)?;
    if action != "create" {
        return None;
    }

    #[derive(serde::Serialize)]
    struct TaskTrackerCreateSignature<'a> {
        title: Option<&'a Value>,
        items: Option<&'a Value>,
        notes: Option<&'a Value>,
    }

    let payload = TaskTrackerCreateSignature {
        title: args.get("title"),
        items: args.get("items"),
        notes: args.get("notes"),
    };
    let payload_str = serde_json::to_string(&payload).ok()?;
    let mut signature = String::with_capacity("task_tracker::create::".len() + payload_str.len());
    signature.push_str("task_tracker::create::");
    signature.push_str(&payload_str);

    Some(signature)
}
/// Map an incoming tool name to the stable family-label prefix used by
/// loop/duplicate detection. Internal dispatcher names (e.g.
/// `command_session_internal`) are renamed to their stable public-facing
/// labels so the family contract survives internal renames. Legacy short
/// aliases (`file_operation`, `search_dispatch`, `command_session`) are also
/// accepted so callers/tests that predate the rename keep working.
fn stable_family_label(name: &str) -> Cow<'_, str> {
    match name {
        name if is_command_launch_tool_name(name) => Cow::Borrowed("unified_exec"),
        tool_names::UNIFIED_FILE | tool_names::LEGACY_FILE_OPERATION => Cow::Borrowed("unified_file"),
        tool_names::UNIFIED_SEARCH | tool_names::LEGACY_SEARCH_DISPATCH => Cow::Borrowed("search_dispatch"),
        _ => Cow::Borrowed(name),
    }
}

pub(crate) fn low_signal_family_key(canonical_tool_name: &str, args: &Value) -> Option<String> {
    let label = stable_family_label(canonical_tool_name);
    match canonical_tool_name {
        // Paths are lexically normalized so spelling variants (`./x`,
        // `docs/../x`) share one loop family. Leading `..` is preserved
        // (fail-closed: never collides with in-workspace entries).
        tool_names::READ_FILE => read_file_path_arg(args).map(|path| {
            format!(
                "{label}::{}{}",
                compact_loop_key_part(&vtcode_core::tools::normalised_code_search_path(path), 120),
                read_file_slice_suffix(args),
            )
        }),
        tool_names::UNIFIED_FILE => {
            let action = tool_intent::file_operation_action(args).unwrap_or("read");
            if !action.eq_ignore_ascii_case("read") {
                return None;
            }
            read_file_path_arg(args).map(|path| {
                format!(
                    "{label}::read::{}{}",
                    compact_loop_key_part(&vtcode_core::tools::normalised_code_search_path(path), 120),
                    read_file_slice_suffix(args),
                )
            })
        }
        tool_names::UNIFIED_EXEC | tool_names::EXEC_COMMAND => {
            normalized_shell_command_arg(args, 160).map(|command| format!("{label}::run::{command}"))
        }
        tool_names::CODE_SEARCH => vtcode_core::tools::normalised_code_search_loop_identity(args)
            .map(|identity| format!("{canonical_tool_name}::{identity}")),
        tool_names::UNIFIED_SEARCH => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("grep");
            let mut key = format!("{label}::{action}");
            if matches!(action, "grep" | "structural") {
                if let Some(pattern) = args
                    .get("pattern")
                    .and_then(Value::as_str)
                    .map(|p| compact_loop_text(p, 80))
                    .filter(|p| !p.is_empty())
                {
                    key.push_str("::pat=");
                    key.push_str(&pattern);
                }
            }
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(|value| compact_loop_key_part(value, 120))
                .unwrap_or_else(|| ".".to_string());
            key.push_str("::");
            key.push_str(&path);
            Some(key)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vtcode_core::config::constants::tools as tool_names;

    use super::{
        compact_loop_key_part, read_file_has_limit_arg, read_file_has_offset_arg, read_file_limit_value,
        read_file_offset_value, read_file_raw_flag, read_file_slice_suffix, shell_failure_error_signature,
        shell_run_signature,
    };
    use crate::agent::runloop::unified::tool_pipeline::ToolExecutionStatus;
    use crate::agent::runloop::unified::turn::tool_outcomes::handlers::low_signal_family_key;

    #[test]
    fn compact_loop_keys_preserve_boundaries_and_unicode_suffix_identity() {
        assert_eq!(compact_loop_key_part("  界abc  ", 4), "界abc");
        let first = compact_loop_key_part("界abc左", 4);
        let second = compact_loop_key_part("界abc右", 4);
        assert_ne!(first, second);
        assert!(first.starts_with("界abc#"));
        assert_eq!(first.chars().count(), 4 + 1 + 64);
        assert_eq!(first, compact_loop_key_part("  界abc左  ", 4));
    }

    #[test]
    fn long_command_suffix_changes_reset_the_shell_streak() {
        use crate::agent::runloop::unified::run_loop_context::{HarnessTurnState, TurnId, TurnRunId};

        let prefix = format!("rg -n {}", "x".repeat(220));
        let first_args = json!({"cmd": format!("{prefix} first.rs")});
        let second_args = json!({"cmd": format!("{prefix} second.rs")});
        let first = shell_run_signature(tool_names::EXEC_COMMAND, &first_args).unwrap();
        let second = shell_run_signature(tool_names::EXEC_COMMAND, &second_args).unwrap();
        assert_ne!(first, second);
        assert_ne!(
            low_signal_family_key(tool_names::EXEC_COMMAND, &first_args),
            low_signal_family_key(tool_names::EXEC_COMMAND, &second_args)
        );
        let mut state = HarnessTurnState::new(TurnRunId("run-1".into()), TurnId("turn-1".into()), 10, 1);
        assert_eq!(state.record_shell_command_run(first.clone()), 1);
        assert_eq!(state.record_shell_command_run(first), 2);
        assert_eq!(state.record_shell_command_run(second.clone()), 1);
        assert_eq!(state.record_shell_command_run(second), 2);
    }

    #[test]
    fn long_path_and_search_pattern_suffixes_remain_distinct_loop_families() {
        let prefix = format!("src/{}/", "a".repeat(130));
        let first = json!({"path": format!("{prefix}first.rs")});
        let second = json!({"path": format!("{prefix}second.rs")});
        for tool in [tool_names::READ_FILE, tool_names::UNIFIED_FILE] {
            assert_ne!(low_signal_family_key(tool, &first), low_signal_family_key(tool, &second));
            let dotted = json!({"path": format!("./{prefix}first.rs")});
            assert_eq!(low_signal_family_key(tool, &first), low_signal_family_key(tool, &dotted));
        }
        let query_prefix = "q".repeat(90);
        let first_query = json!({"action":"grep", "pattern":format!("{query_prefix}left"), "path":"src"});
        let second_query = json!({"action":"grep", "pattern":format!("{query_prefix}right"), "path":"src"});
        assert_ne!(
            low_signal_family_key(tool_names::UNIFIED_SEARCH, &first_query),
            low_signal_family_key(tool_names::UNIFIED_SEARCH, &second_query)
        );
    }

    #[test]
    fn read_file_offset_value_accepts_alias_keys() {
        assert_eq!(read_file_offset_value(&json!({"offset": 7})), Some(7));
        assert_eq!(read_file_offset_value(&json!({"offset_lines": "8"})), Some(8));
        assert_eq!(read_file_offset_value(&json!({"offset_bytes": 9})), Some(9));
    }

    #[test]
    fn failed_patch_signatures_block_identical_retry_until_write() {
        use crate::agent::runloop::unified::run_loop_context::{HarnessTurnState, TurnId, TurnRunId};

        let mut state = HarnessTurnState::new(TurnRunId("run-1".into()), TurnId("turn-1".into()), 10, 1);
        let sig_a = "apply_patch::src/a.rs::abc".to_string();
        let sig_b = "apply_patch::src/b.rs::def".to_string();
        let sig_other_a = "apply_patch::other/a.rs::ghi".to_string();
        assert!(state.record_failed_patch_signature(sig_a.clone()));
        assert!(state.record_failed_patch_signature(sig_b.clone()));
        assert!(state.record_failed_patch_signature(sig_other_a.clone()));
        // Identical retry is rejected by the set insert.
        assert!(!state.record_failed_patch_signature(sig_a.clone()));
        // A successful write to src/a.rs forgets only that path's failures;
        // other/a.rs (same basename, different directory) stays recorded.
        state.forget_failed_patch_signatures_for_path("/workspace/src/a.rs");
        assert!(state.record_failed_patch_signature(sig_a));
        assert!(!state.record_failed_patch_signature(sig_b));
        assert!(!state.record_failed_patch_signature(sig_other_a));
    }

    #[test]
    fn read_file_has_offset_arg_accepts_alias_keys() {
        assert!(read_file_has_offset_arg(&json!({"offset_lines": 1})));
        assert!(read_file_has_offset_arg(&json!({"offset_bytes": 1})));
        assert!(!read_file_has_offset_arg(&json!({"path": "src/main.rs"})));
    }

    #[test]
    fn read_file_has_limit_arg_accepts_alias_keys() {
        assert!(read_file_has_limit_arg(&json!({"limit": 10})));
        assert!(read_file_has_limit_arg(&json!({"page_size_lines": 10})));
        assert!(read_file_has_limit_arg(&json!({"max_lines": 10})));
        assert!(read_file_has_limit_arg(&json!({"chunk_lines": 10})));
        assert!(!read_file_has_limit_arg(&json!({"path": "src/main.rs"})));
    }

    #[test]
    fn read_file_limit_value_accepts_alias_keys() {
        assert_eq!(read_file_limit_value(&json!({"limit": 10})), Some(10));
        assert_eq!(read_file_limit_value(&json!({"page_size_lines": "20"})), Some(20));
        assert_eq!(read_file_limit_value(&json!({"max_lines": 5})), Some(5));
        assert_eq!(read_file_limit_value(&json!({"chunk_lines": 3})), Some(3));
        assert_eq!(read_file_limit_value(&json!({"path": "src/main.rs"})), None);
    }

    #[test]
    fn read_file_raw_flag_reads_optional_bool() {
        assert_eq!(read_file_raw_flag(&json!({"raw": true})), Some(true));
        assert_eq!(read_file_raw_flag(&json!({"raw": false})), Some(false));
        assert_eq!(read_file_raw_flag(&json!({"path": "x"})), None);
    }

    #[test]
    fn read_file_slice_suffix_is_empty_when_unpaginated() {
        // A bare read with no offset/limit/raw must keep the legacy key
        // unchanged so true retry loops (same path, no slice) still collide.
        assert_eq!(read_file_slice_suffix(&json!({"path": "src/lib.rs"})), "");
    }

    #[test]
    fn read_file_slice_suffix_distinguishes_offsets() {
        let off0 = read_file_slice_suffix(&json!({"path": "x", "offset": 0}));
        let off80 = read_file_slice_suffix(&json!({"path": "x", "offset": 80}));
        assert_eq!(off0, "::off=0");
        assert_eq!(off80, "::off=80");
        assert_ne!(off0, off80);
    }

    #[test]
    fn read_file_slice_suffix_distinguishes_limits() {
        let lim100 = read_file_slice_suffix(&json!({"path": "x", "limit": 100}));
        let lim200 = read_file_slice_suffix(&json!({"path": "x", "limit": 200}));
        assert_eq!(lim100, "::lim=100");
        assert_eq!(lim200, "::lim=200");
        assert_ne!(lim100, lim200);
    }

    #[test]
    fn read_file_slice_suffix_distinguishes_raw_flag() {
        let no_raw = read_file_slice_suffix(&json!({"path": "x"}));
        let raw_true = read_file_slice_suffix(&json!({"path": "x", "raw": true}));
        let raw_false = read_file_slice_suffix(&json!({"path": "x", "raw": false}));
        assert_eq!(no_raw, "");
        assert_eq!(raw_true, "::raw=true");
        assert_eq!(raw_false, "::raw=false");
        assert_ne!(raw_true, raw_false);
        assert_ne!(raw_true, no_raw);
    }

    #[test]
    fn shell_failure_error_signature_uses_first_stderr_line() {
        let status = ToolExecutionStatus::Success {
            output: json!({
                "exit_code": 101,
                "stderr": "error: failed to load manifest for workspace member `/repo/crates/x`\nCaused by:\n  missing file",
                "stdout": "",
            }),
            stdout: None,
            modified_files: Vec::new(),
            command_success: false,
        };
        assert_eq!(
            shell_failure_error_signature(&status).as_deref(),
            Some("error: failed to load manifest for workspace member `/repo/crates/x`")
        );
    }

    #[test]
    fn shell_failure_error_signature_uses_error_message_for_failures() {
        let status = ToolExecutionStatus::Failure {
            error: vtcode_core::tools::registry::ToolExecutionError::new(
                "exec_command".to_string(),
                vtcode_core::tools::registry::ToolErrorType::ExecutionError,
                "spawn failed\nretry later".to_string(),
            ),
        };
        assert_eq!(shell_failure_error_signature(&status).as_deref(), Some("spawn failed"));
    }

    #[test]
    fn shell_failure_error_signature_ignores_success_and_empty_text() {
        let ok = ToolExecutionStatus::Success {
            output: json!({"exit_code": 0, "output": "done"}),
            stdout: None,
            modified_files: Vec::new(),
            command_success: true,
        };
        assert_eq!(shell_failure_error_signature(&ok), None);

        let blank = ToolExecutionStatus::Success {
            output: json!({"exit_code": 1, "stderr": "   \n  "}),
            stdout: None,
            modified_files: Vec::new(),
            command_success: false,
        };
        assert_eq!(shell_failure_error_signature(&blank), None);
    }

    #[test]
    fn read_file_slice_suffix_combines_all_present_fields() {
        let suffix = read_file_slice_suffix(&json!({
            "path": "x",
            "offset": 80,
            "limit": 200,
            "raw": true
        }));
        assert_eq!(suffix, "::off=80::lim=200::raw=true");
    }

    #[test]
    fn low_signal_family_key_distinguishes_paginated_reads_of_same_path() {
        // Reproduces turn_613: four reads of the same file with different
        // offset/limit/raw must produce four distinct family keys, so the
        // per-turn family cap does not trip on legitimate pagination.
        let base =
            low_signal_family_key(tool_names::UNIFIED_FILE, &json!({"action": "read", "path": "src/cli/update.rs"}));
        let off81 = low_signal_family_key(
            tool_names::UNIFIED_FILE,
            &json!({"action": "read", "path": "src/cli/update.rs", "offset": 81, "limit": 229}),
        );
        let off80 = low_signal_family_key(
            tool_names::UNIFIED_FILE,
            &json!({"action": "read", "path": "src/cli/update.rs", "offset": 80, "limit": 200}),
        );
        let raw = low_signal_family_key(
            tool_names::UNIFIED_FILE,
            &json!({
                "action": "read",
                "path": "src/cli/update.rs",
                "offset": 80,
                "limit": 200,
                "raw": true
            }),
        );

        let keys = [base.clone(), off81.clone(), off80.clone(), raw.clone()];
        let unique: std::collections::HashSet<_> = keys.iter().cloned().collect();
        assert_eq!(unique.len(), 4, "paginated reads must have distinct family keys, got: {keys:?}");

        // Sanity: the bare read keeps the legacy key (no slice suffix).
        assert_eq!(base.as_deref(), Some("unified_file::read::src/cli/update.rs"));
        assert!(off81.unwrap().ends_with("::off=81::lim=229"));
        assert!(off80.unwrap().ends_with("::off=80::lim=200"));
        assert!(raw.unwrap().ends_with("::off=80::lim=200::raw=true"));
    }

    #[test]
    fn low_signal_family_key_collides_for_identical_slice_retry() {
        // True retry loop: same path + same slice must still collide so the
        // cap can stop it. This is the guard's reason for existing.
        let first = low_signal_family_key(
            tool_names::UNIFIED_FILE,
            &json!({
                "action": "read",
                "path": "src/lib.rs",
                "offset": 0,
                "limit": 100
            }),
        );
        let second = low_signal_family_key(
            tool_names::UNIFIED_FILE,
            &json!({
                "action": "read",
                "path": "src/lib.rs",
                "offset": 0,
                "limit": 100
            }),
        );
        assert_eq!(first, second, "identical slice retries must share a family key");
    }

    #[test]
    fn low_signal_family_key_groups_path_spelling_variants() {
        // Asymmetric sides: `./x` and `docs/../x` are the same file and must
        // share a family, while a leading `../` escapes the workspace and
        // must stay distinct (fail-closed, never collides with local reads).
        let bare = low_signal_family_key(tool_names::READ_FILE, &json!({"path": "src/lib.rs"}));
        let dotted = low_signal_family_key(tool_names::READ_FILE, &json!({"path": "./src/lib.rs"}));
        let dotdot_inner = low_signal_family_key(tool_names::READ_FILE, &json!({"path": "src/docs/../lib.rs"}));
        let escaping = low_signal_family_key(tool_names::READ_FILE, &json!({"path": "../src/lib.rs"}));
        assert_eq!(bare.as_deref(), Some("read_file::src/lib.rs"));
        assert_eq!(dotted, bare);
        assert_eq!(dotdot_inner, bare);
        assert_ne!(escaping, bare);
    }

    #[test]
    fn low_signal_family_key_read_file_distinguishes_paginated_reads() {
        // read_file (not unified_file) must also be slice-aware.
        let off0 = low_signal_family_key(tool_names::READ_FILE, &json!({"path": "src/lib.rs", "offset": 0}));
        let off80 = low_signal_family_key(tool_names::READ_FILE, &json!({"path": "src/lib.rs", "offset": 80}));
        assert_ne!(off0, off80, "different offsets must produce different keys");
        assert!(off0.unwrap().ends_with("::off=0"));
        assert!(off80.unwrap().ends_with("::off=80"));
    }
}
