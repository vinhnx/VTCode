//! Privacy-preserving summaries for JSONL agent traces.

use std::{
    fs::File,
    io::{BufRead, BufReader, Cursor},
    path::Path,
};

use anyhow::{Context, Result};
use serde_json::Value;

mod metrics;
mod model;
mod stream;

use metrics::{LatencyAccumulator, LifecycleTiming, UsageAccounting};
pub use model::{HarnessTraceSummary, LatencyStatistics, TokenUsage};

const GENERIC_ERROR_CATEGORY: &str = "error";
const MAX_DISTINCT_TOOL_LABELS: usize = 256;
const MAX_TRACE_LINE_BYTES: usize = 1_048_576;
/// Bound on invocation successes awaiting their paired output item for
/// possible retraction. Beyond the bound, successes are counted without
/// retraction tracking (documented residual for very large traces).
const MAX_PENDING_SUCCESSES: usize = 4096;
pub(crate) const OTHER_TOOL_LABEL: &str = "other_tool";

/// Analyze JSONL text while retaining only aggregate, non-sensitive facts.
pub fn analyze_jsonl(input: &str) -> Result<HarnessTraceSummary> {
    analyze_jsonl_reader(Cursor::new(input.as_bytes()))
}

/// Analyze a buffered JSONL source without loading the complete trace into memory.
pub fn analyze_jsonl_reader<R: BufRead>(reader: R) -> Result<HarnessTraceSummary> {
    stream::analyze_jsonl_reader(reader)
}

/// Analyze a JSONL trace file and add path context to filesystem errors.
pub fn analyze_jsonl_file(path: impl AsRef<Path>) -> Result<HarnessTraceSummary> {
    let path = path.as_ref();
    let file = File::open(path).with_context(|| format!("read trace file {}", path.display()))?;
    analyze_jsonl_reader(BufReader::new(file)).with_context(|| format!("analyze trace file {}", path.display()))
}

fn record_value(
    value: &Value,
    summary: &mut HarnessTraceSummary,
    latencies: &mut LatencyAccumulator,
    timing: &mut LifecycleTiming,
    usage: &mut UsageAccounting,
    pending_successes: &mut std::collections::BTreeMap<String, &'static str>,
) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let payload = object
        .get("data")
        .and_then(Value::as_object)
        .or_else(|| object.get("event").and_then(Value::as_object))
        .unwrap_or(object);
    let event_type =
        string_field(object, &["type", "event", "kind"]).or_else(|| string_field(payload, &["type", "event", "kind"]));
    let is_thread_event = event_type.is_some_and(is_known_event_type);

    let mut recognized = is_thread_event;
    let mut error_recorded = false;
    timing.record(event_type, object, payload, latencies);
    if matches!(event_type, Some("turn.started" | "turn/start")) {
        summary.turns = summary.turns.saturating_add(1);
    }
    if matches!(event_type, Some("thread.completed"))
        && let Some(num_turns) = number_field_from(object, payload, &["num_turns"])
    {
        summary.turns = summary.turns.max(num_turns);
    }
    if matches!(event_type, Some("error" | "turn.failed")) {
        add_error(summary, error_category(payload, object).unwrap_or(GENERIC_ERROR_CATEGORY));
        recognized = true;
        error_recorded = true;
    }

    if matches!(event_type, Some("tool/result")) {
        if let Some(bytes) = tool_result_output_bytes(payload) {
            summary.output_bytes = summary.output_bytes.saturating_add(bytes);
        }
        if let Some(category) = tool_result_error_category(payload) {
            let category = canonical_error_category(category);
            add_error(
                summary,
                if category == GENERIC_ERROR_CATEGORY {
                    "tool_error"
                } else {
                    category
                },
            );
            error_recorded = true;
        }
        recognized = true;
    }

    if let Some(item) = payload.get("item").and_then(Value::as_object) {
        if matches!(event_type, Some("item.completed")) {
            recognized |= record_item(item, summary, pending_successes);
            if let Some(bytes) = output_bytes(item) {
                summary.output_bytes = summary.output_bytes.saturating_add(bytes);
            }
        } else {
            recognized = true;
        }
    }

    let deepseek_tool = string_field_from(payload, object, &["tool", "tool_name", "name"])
        .or_else(|| {
            payload
                .get("function")
                .and_then(Value::as_object)
                .and_then(|f| string_field(f, &["name"]))
        })
        .or_else(|| {
            object
                .get("function")
                .and_then(Value::as_object)
                .and_then(|f| string_field(f, &["name"]))
        });
    let has_step = payload.contains_key("step")
        || payload.contains_key("step_id")
        || object.contains_key("step")
        || object.contains_key("step_id");
    let is_step_start = matches!(event_type, Some("step/start"));
    let is_synthetic_record = event_type.is_none();
    let is_tool_call = is_synthetic_record || matches!(event_type, Some("tool" | "tool_call" | "tool/call"));
    if is_step_start || (is_synthetic_record && (deepseek_tool.is_some() || has_step)) {
        recognized = true;
        if is_step_start || has_step {
            summary.steps = summary.steps.saturating_add(1);
        }
    }
    if is_tool_call && let Some(tool) = deepseek_tool {
        recognized = true;
        // Synthetic records may carry status/outcome or an error field;
        // either one reporting failure marks this invocation unsuccessful.
        let failed = error_category(payload, object).is_some_and(|category| !category.trim().is_empty())
            || ["status", "outcome"]
                .iter()
                .filter_map(|field| string_field_from(payload, object, &[field]))
                .any(|value| value != "completed" && value != "success");
        record_tool(summary, tool, !failed);
    }

    if let Some(latency) = number_field_from(object, payload, &["latency_ms", "duration_ms", "latency"]) {
        latencies.record(latency);
        recognized = true;
    }
    if is_tool_call && let Some(bytes) = output_bytes(payload).or_else(|| output_bytes(object)) {
        summary.output_bytes = summary.output_bytes.saturating_add(bytes);
        recognized = true;
    }
    if let Some(category) = error_category(payload, object) {
        if !error_recorded {
            add_error(summary, category);
        }
        recognized = true;
    }
    usage.record(event_type, payload);
    recognized || has_usage(payload)
}

fn record_item(
    item: &serde_json::Map<String, Value>,
    summary: &mut HarnessTraceSummary,
    pending_successes: &mut std::collections::BTreeMap<String, &'static str>,
) -> bool {
    let Some(details_type) = item.get("type").and_then(Value::as_str) else {
        return false;
    };
    match details_type {
        "tool_invocation" | "mcp_tool_call" => {
            summary.steps = summary.steps.saturating_add(1);
            // Either field can carry the failure (status:"completed" with
            // outcome:"error" still failed); check both independently.
            let failed = ["status", "outcome"]
                .iter()
                .filter_map(|field| string_field(item, &[field]))
                .any(|value| value != "completed" && value != "success");
            if let Some(tool) = string_field(item, &["tool_name", "name"]) {
                let bucket = record_tool(summary, tool, !failed);
                if !failed && pending_successes.len() < MAX_PENDING_SUCCESSES {
                    // Await the paired output item (call_id == this item's
                    // id, or same tool_call_id): a failed output retracts
                    // this success, so grading cannot credit failures the
                    // invocation record alone calls completed.
                    for key_field in ["id", "tool_call_id"] {
                        if let Some(key) = string_field(item, &[key_field]) {
                            pending_successes.insert(key.to_owned(), bucket);
                        }
                    }
                }
            }
            if failed {
                add_error(summary, string_field(item, &["outcome", "status"]).unwrap_or("tool_error"));
            }
            true
        }
        "command_execution" => {
            summary.steps = summary.steps.saturating_add(1);
            // Non-terminal statuses (in_progress, timeout, ...) and a
            // nonzero exit code are failures, not successes.
            let failed = item
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|status| status != "completed" && status != "success")
                || nonzero_exit_code(item);
            record_tool(summary, "command_execution", !failed);
            if failed {
                add_error(summary, "command_failed");
            }
            true
        }
        "tool_output" => {
            // Settle the paired invocation: drop its pending keys (under
            // either identifier), and retract the recorded success when
            // this output failed.
            let by_call_id = string_field(item, &["call_id"]).and_then(|key| pending_successes.remove(key));
            let by_tool_call_id = string_field(item, &["tool_call_id"]).and_then(|key| pending_successes.remove(key));
            if output_failed(item)
                && let Some(bucket) = by_call_id.or(by_tool_call_id)
            {
                retract_success(summary, bucket);
            }
            true
        }
        "harness" => {
            if let Some(event) = item.get("event").and_then(Value::as_str)
                && event.ends_with("failed")
            {
                add_error(summary, item.get("error_category").and_then(Value::as_str).unwrap_or(event));
            }
            true
        }
        "error" => {
            add_error(summary, "error");
            true
        }
        _ => false,
    }
}

fn is_known_event_type(event: &str) -> bool {
    event.starts_with("thread.")
        || event.starts_with("turn.")
        || event.starts_with("item.")
        || event.starts_with("turn/")
        || event.starts_with("step/")
        || event.starts_with("agent/")
        || event.starts_with("agent-preset/")
        || event.starts_with("approval/")
        || event.starts_with("assistant/")
        || event.starts_with("command/")
        || event.starts_with("goal/")
        || event.starts_with("permission/")
        || event.starts_with("request/")
        || event.starts_with("sandbox/")
        || event.starts_with("session/")
        || event.starts_with("todo/")
        || event.starts_with("user/")
        || event.starts_with("web/")
        || matches!(
            event,
            "error"
                | "context.reset"
                | "permission.requested"
                | "permission.resolved"
                | "tool/call"
                | "tool/result"
                | "assistant/message"
                | "reasoning-chunks"
                | "session"
                | "text-chunks"
                | "tool-call-chunks"
        )
}

fn string_field_from<'a>(
    primary: &'a serde_json::Map<String, Value>,
    fallback: &'a serde_json::Map<String, Value>,
    names: &[&str],
) -> Option<&'a str> {
    string_field(primary, names).or_else(|| string_field(fallback, names))
}

fn number_field_from(
    primary: &serde_json::Map<String, Value>,
    fallback: &serde_json::Map<String, Value>,
    names: &[&str],
) -> Option<u64> {
    number_field(primary, names).or_else(|| number_field(fallback, names))
}

fn tool_result_output_bytes(object: &serde_json::Map<String, Value>) -> Option<u64> {
    let content = object
        .get("message")
        .and_then(Value::as_object)
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)?;
    let mut total = 0_u64;
    let mut found = false;
    for block in content {
        let Some(block) = block.as_object() else {
            continue;
        };
        let Some(fragments) = block.get("content") else {
            continue;
        };
        match fragments {
            Value::String(text) => {
                total = total.saturating_add(text.len() as u64);
                found = true;
            }
            Value::Array(fragments) => {
                for fragment in fragments {
                    if let Some(text) = fragment.as_str().or_else(|| {
                        fragment
                            .as_object()
                            .and_then(|fragment| fragment.get("text"))
                            .and_then(Value::as_str)
                    }) {
                        total = total.saturating_add(text.len() as u64);
                        found = true;
                    }
                }
            }
            _ => {}
        }
    }
    found.then_some(total)
}

fn tool_result_error_category(object: &serde_json::Map<String, Value>) -> Option<&str> {
    let content = object
        .get("message")
        .and_then(Value::as_object)
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)?;
    for block in content {
        let Some(block) = block.as_object() else {
            continue;
        };
        if !block.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if let Some(category) = block.get("content").and_then(Value::as_array).and_then(|fragments| {
            fragments.iter().find_map(|fragment| {
                fragment
                    .as_object()
                    .and_then(|fragment| fragment.get("text"))
                    .and_then(Value::as_str)
                    .or_else(|| fragment.as_str())
            })
        }) {
            return Some(category);
        }
        return Some("tool_error");
    }
    None
}

fn record_tool(summary: &mut HarnessTraceSummary, tool: &str, successful: bool) -> &'static str {
    let normalized_tool = safe_tool_name(tool);
    let tool = if summary.tool_counts.contains_key(normalized_tool)
        || summary.tool_counts.len() < MAX_DISTINCT_TOOL_LABELS.saturating_sub(1)
    {
        normalized_tool
    } else {
        OTHER_TOOL_LABEL
    };
    summary.tool_calls = summary.tool_calls.saturating_add(1);
    let count = summary.tool_counts.entry(tool.to_owned()).or_default();
    if *count > 0 {
        summary.repeated_calls = summary.repeated_calls.saturating_add(1);
        let repeated_count = summary.repeated_tool_counts.entry(tool.to_owned()).or_default();
        *repeated_count = repeated_count.saturating_add(1);
    }
    *count = count.saturating_add(1);
    if successful {
        let success_count = summary.successful_tool_counts.entry(tool.to_owned()).or_default();
        *success_count = success_count.saturating_add(1);
    }
    tool
}

/// Undo one recorded success for `bucket` (paired output reported failure).
/// Zero entries are removed so `contains_key`-style checks stay honest.
fn retract_success(summary: &mut HarnessTraceSummary, bucket: &'static str) {
    if let Some(count) = summary.successful_tool_counts.get_mut(bucket) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            summary.successful_tool_counts.remove(bucket);
        }
    }
}

/// Whether an item carries a nonzero `exit_code`, numeric (including
/// float-typed) or string-typed.
fn nonzero_exit_code(item: &serde_json::Map<String, Value>) -> bool {
    match item.get("exit_code") {
        Some(Value::Number(number)) => {
            number.as_i64().is_some_and(|code| code != 0) || number.as_f64().is_some_and(|code| code != 0.0)
        }
        Some(Value::String(text)) => {
            let text = text.trim();
            text.parse::<i64>().is_ok_and(|code| code != 0) || text.parse::<f64>().is_ok_and(|code| code != 0.0)
        }
        _ => false,
    }
}

/// Whether a completed tool-output item reports failure. Status and
/// outcome are checked independently; non-terminal chunk statuses
/// (in_progress/running) are not failures.
fn output_failed(item: &serde_json::Map<String, Value>) -> bool {
    nonzero_exit_code(item)
        || ["status", "outcome"]
            .iter()
            .filter_map(|field| string_field(item, &[field]))
            .any(|value| matches!(value, "failed" | "error" | "timeout"))
}

fn add_error(summary: &mut HarnessTraceSummary, category: &str) {
    let category = canonical_error_category(category);
    let count = summary.error_categories.entry(category.to_owned()).or_default();
    *count = count.saturating_add(1);
}

/// Canonical trace vocabulary for tool names: exact allowlisted names keep
/// their spelling (after trimming); anything else collapses to
/// `other_tool`. Suite validation and grading share this mapping so a tool
/// name is compared in the same vocabulary the trace records. The allowlist
/// is finite, so the distinct-label cap in `record_tool` never binds.
pub(crate) fn safe_tool_name(tool: &str) -> &'static str {
    let tool = tool.trim();
    // Namespaced MCP tools (mcp::<provider>::<tool>, legacy
    // mcp__<p>__<t> / mcp_<p>_<t> spellings the runtime still dispatches)
    // share one bucket so forbidden/expected checks on mcp_tool_call are
    // expressible and recordable. No builtin tool starts with "mcp_".
    if tool.starts_with("mcp::") || tool.starts_with("mcp_") {
        return "mcp_tool_call";
    }
    match tool {
        "apply_patch" => "apply_patch",
        "bash" => "bash",
        "code_search" => "code_search",
        "command_execution" => "command_execution",
        "create_goal" => "create_goal",
        "edit_file" => "edit_file",
        "edit" => "edit",
        "exec" => "exec",
        "exec_command" => "exec_command",
        "exec_pty_cmd" => "exec_pty_cmd",
        "fetch" => "fetch",
        "fetch_url" => "fetch_url",
        "get_goal" => "get_goal",
        "grep" => "grep",
        "grep_file" => "grep_file",
        "job_output" => "job_output",
        "list" => "list",
        "list_agents" => "list_agents",
        "list_dir" => "list_dir",
        "list_files" => "list_files",
        "list_skills" => "list_skills",
        "load_skill" => "load_skill",
        "load_skill_resource" => "load_skill_resource",
        "mcp" => "mcp",
        "mcp_tool_call" => "mcp_tool_call",
        "read" => "read",
        "read_file" => "read_file",
        "search" => "search",
        "shell" => "shell",
        "skill" => "skill",
        "subagent" => "subagent",
        "task_tracker" => "task_tracker",
        "todo_write" => "todo_write",
        "update_goal" => "update_goal",
        "web_fetch" => "web_fetch",
        "web_search" => "web_search",
        "write" => "write",
        "write_file" => "write_file",
        "write_stdin" => "write_stdin",
        _ => OTHER_TOOL_LABEL,
    }
}

fn string_field<'a>(object: &'a serde_json::Map<String, Value>, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| object.get(*name).and_then(Value::as_str))
}

fn number_field(object: &serde_json::Map<String, Value>, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| object.get(*name).and_then(Value::as_u64))
}

fn nested_number_field(object: &serde_json::Map<String, Value>, containers: &[&str], names: &[&str]) -> Option<u64> {
    containers.iter().find_map(|container| {
        object
            .get(*container)
            .and_then(Value::as_object)
            .and_then(|details| number_field(details, names))
    })
}

fn output_bytes(object: &serde_json::Map<String, Value>) -> Option<u64> {
    ["output", "aggregated_output", "tool_output"]
        .iter()
        .find_map(|name| object.get(*name).and_then(Value::as_str).map(|output| output.len() as u64))
}

fn error_category<'a>(
    primary: &'a serde_json::Map<String, Value>,
    fallback: &'a serde_json::Map<String, Value>,
) -> Option<&'a str> {
    if let Some(category) = string_field_from(primary, fallback, &["error_category", "error_code"]) {
        return Some(category);
    }
    match primary.get("error").or_else(|| fallback.get("error")) {
        Some(Value::String(error)) => Some(error),
        Some(Value::Object(error)) => string_field(error, &["category", "code", "type"]),
        _ => None,
    }
}

fn canonical_error_category(error: &str) -> &'static str {
    let error = error.trim().to_ascii_lowercase();
    if error.contains("fs_not_observed") || error.contains("fs-not-observed") {
        "fs_not_observed"
    } else if error.contains("fs_stale_version") || error.contains("fs-stale-version") {
        "fs_stale_version"
    } else if error.contains("unknown_job") || error.contains("unknown-job") || error.contains("unknown job") {
        "unknown_job"
    } else if error.contains("invalid_goal") || error.contains("invalid-goal") || error.contains("invalid goal") {
        "invalid_goal_update"
    } else if error.contains("timeout") || error.contains("timed out") {
        "timeout"
    } else if error.contains("permission") || error.contains("denied") {
        "permission_denied"
    } else if error.contains("network") || error.contains("connection") {
        "network"
    } else if error.contains("parse") || error.contains("json") {
        "parse"
    } else if error.contains("rate_limit") || error.contains("rate-limit") || error.contains("ratelimit") {
        "rate_limit"
    } else if error.contains("command_failed") || error.contains("command-failed") {
        "command_failed"
    } else if error.contains("tool_error") || error.contains("tool-error") {
        "tool_error"
    } else {
        GENERIC_ERROR_CATEGORY
    }
}

fn usage_value(object: &serde_json::Map<String, Value>) -> Option<&serde_json::Map<String, Value>> {
    ["usage", "tokens"]
        .iter()
        .find_map(|name| object.get(*name).and_then(Value::as_object))
}

fn has_usage(object: &serde_json::Map<String, Value>) -> bool {
    usage_value(object).is_some()
        || object.keys().any(|key| {
            key.ends_with("_tokens")
                || matches!(key.as_str(), "inputTokens" | "outputTokens" | "cacheReadTokens" | "reasoningTokens")
        })
}

fn usage_sample(object: &serde_json::Map<String, Value>) -> Option<TokenUsage> {
    if !has_usage(object) {
        return None;
    }

    let source = usage_value(object).unwrap_or(object);
    Some(TokenUsage {
        input_tokens: number_field(source, &["input", "input_tokens", "prompt_tokens", "inputTokens"]).unwrap_or(0),
        output_tokens: number_field(source, &["output", "output_tokens", "completion_tokens", "outputTokens"])
            .unwrap_or(0),
        cached_input_tokens: number_field(
            source,
            &[
                "cached",
                "cached_tokens",
                "cached_input_tokens",
                "cacheReadTokens",
                "cache_read_tokens",
                "prompt_cache_hit_tokens",
            ],
        )
        .or_else(|| {
            nested_number_field(
                source,
                &["input_tokens_details", "prompt_tokens_details"],
                &["cached_tokens", "cache_read_tokens", "cacheReadTokens"],
            )
        })
        .unwrap_or(0),
        cache_creation_tokens: number_field(
            source,
            &[
                "cache_creation",
                "cache_creation_tokens",
                "cacheCreationTokens",
                "prompt_cache_creation_tokens",
                "cache_write_tokens",
            ],
        )
        .or_else(|| {
            nested_number_field(
                source,
                &["input_tokens_details", "prompt_tokens_details"],
                &["cache_creation_tokens", "cache_write_tokens", "cacheWriteTokens"],
            )
        })
        .unwrap_or(0),
        reasoning_tokens: number_field(source, &["reasoning", "reasoning_tokens", "reasoningTokens"])
            .or_else(|| {
                nested_number_field(
                    source,
                    &["output_tokens_details", "completion_tokens_details"],
                    &["reasoning_tokens", "reasoningTokens"],
                )
            })
            .unwrap_or(0),
    })
}

fn add_usage(total: &mut TokenUsage, sample: &TokenUsage) {
    total.input_tokens = total.input_tokens.saturating_add(sample.input_tokens);
    total.output_tokens = total.output_tokens.saturating_add(sample.output_tokens);
    total.cached_input_tokens = total.cached_input_tokens.saturating_add(sample.cached_input_tokens);
    total.cache_creation_tokens = total.cache_creation_tokens.saturating_add(sample.cache_creation_tokens);
    total.reasoning_tokens = total.reasoning_tokens.saturating_add(sample.reasoning_tokens);
}

fn deterministic_reservoir_index(sample_number: u64) -> u64 {
    let mut mixed = sample_number;
    mixed ^= mixed >> 30;
    mixed = mixed.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed ^= mixed >> 27;
    mixed = mixed.wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^= mixed >> 31;
    mixed % sample_number.max(1)
}

#[cfg(test)]
mod latency_tests {
    use super::{analyze_jsonl, metrics::MAX_LATENCY_SAMPLES};

    #[test]
    fn bounds_latency_sample_storage_while_retaining_all_counts() {
        let input = (0..(MAX_LATENCY_SAMPLES * 2))
            .map(|latency| format!(r#"{{"latency_ms":{latency}}}"#))
            .collect::<Vec<_>>()
            .join("\n");

        let summary = analyze_jsonl(&input).expect("trace should parse");

        assert_eq!(summary.latency.count, (MAX_LATENCY_SAMPLES * 2) as u64);
        assert_eq!(summary.latency.max_ms, Some((MAX_LATENCY_SAMPLES * 2 - 1) as u64));
    }
}

#[cfg(test)]
mod tests;
