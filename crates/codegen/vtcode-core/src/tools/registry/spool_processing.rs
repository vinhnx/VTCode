use serde_json::Value;
use vtcode_commons::tokens::CHARS_PER_TOKEN;

/// Primary single-string output fields, in precedence order. `stderr`,
/// `content`, and `preview` participate only in preview capping, never in
/// PTY-response detection.
const TEXT_OUTPUT_FIELDS: [&str; 3] = ["raw_output", "output", "stdout"];

fn has_text_output_field(value: &Value) -> bool {
    TEXT_OUTPUT_FIELDS
        .into_iter()
        .any(|field| value.get(field).is_some_and(Value::is_string))
}

fn is_pty_output_response(tool_name: &str, value: &Value) -> bool {
    crate::tools::tool_intent::is_command_session_tool(tool_name) && has_text_output_field(value)
}

fn output_field_bytes(value: &Value) -> usize {
    TEXT_OUTPUT_FIELDS
        .into_iter()
        .filter_map(|field| value.get(field).and_then(Value::as_str))
        .map(str::len)
        .max()
        .unwrap_or(0)
}

fn output_budget_bytes(max_output_tokens: usize) -> usize {
    max_output_tokens.saturating_mul(CHARS_PER_TOKEN)
}

pub(super) fn preview_budget_bytes(max_output_tokens: usize) -> usize {
    output_budget_bytes(max_output_tokens).max(1)
}

/// Model-visible preview budget for one tool result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OutputBudget {
    /// Resolved (mode-clamped) token budget.
    pub(super) tokens: usize,
    /// Whether the model set `max_output_tokens` on the call. An explicit
    /// budget replaces the configured spool threshold; a mode default keeps it.
    pub(super) explicit: bool,
    /// Validated dotted paths from `output_fields`; empty means no
    /// projection. Applied to the preview after spooling, never to the
    /// spooled full result.
    pub(super) output_fields: Vec<String>,
}

impl OutputBudget {
    pub(super) fn mode_default(tokens: usize) -> Self {
        Self { tokens, explicit: false, output_fields: Vec::new() }
    }
}

/// Whether a command-session response carries its complete output and that
/// output fits the model's budget, so a handler-side spool marker need not
/// replace it with the condensed default preview.
pub(super) fn complete_output_fits_budget(value: &Value, max_output_tokens: usize) -> bool {
    let incomplete = crate::tools::result_facts::ToolResultFacts::from_value(value).content_truncated()
        || value.get("query_truncated").and_then(Value::as_bool).unwrap_or(false);
    if incomplete {
        return false;
    }
    value
        .get("output")
        .and_then(Value::as_str)
        .is_some_and(|output| !output.is_empty() && output.len() <= output_budget_bytes(max_output_tokens))
}

pub(super) fn should_force_spool(
    tool_name: &str,
    value: &Value,
    is_mcp: bool,
    spooling_enabled: bool,
    max_output_tokens: usize,
) -> bool {
    if !spooling_enabled {
        return false;
    }
    let is_pty_output = is_pty_output_response(tool_name, value);
    let no_spool = value.get("no_spool").and_then(Value::as_bool).unwrap_or(false);

    // PTY/session responses contain substantial session metadata. Decide
    // whether their output is capped from the output field itself rather than
    // forcing a spool because the surrounding JSON envelope exceeds a small
    // caller-selected token cap.
    if is_pty_output {
        if no_spool {
            return false;
        }
        if value.get("truncated").and_then(Value::as_bool).unwrap_or(false) {
            return true;
        }
        let output_bytes = output_field_bytes(value);
        return output_bytes > output_budget_bytes(max_output_tokens);
    }

    if value.to_string().len() > output_budget_bytes(max_output_tokens) {
        return true;
    }
    if no_spool {
        return false;
    }
    if is_mcp {
        return false;
    }
    false
}

pub(super) fn should_keep_inline_pty_output(tool_name: &str, value: &Value, max_output_tokens: usize) -> bool {
    is_pty_output_response(tool_name, value) && output_field_bytes(value) <= output_budget_bytes(max_output_tokens)
}

pub(super) fn limit_output_preview(mut value: Value, max_output_tokens: usize) -> Value {
    let max_preview_bytes = preview_budget_bytes(max_output_tokens);
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    let mut preview_truncated = false;
    for field in TEXT_OUTPUT_FIELDS.into_iter().chain(["stderr", "content", "preview"]) {
        let Some(text) = object.get(field).and_then(Value::as_str) else {
            continue;
        };
        if text.len() > max_preview_bytes {
            object.insert(
                field.to_string(),
                Value::String(vtcode_commons::formatting::truncate_byte_budget(text, max_preview_bytes, "")),
            );
            preview_truncated = true;
        }
    }
    if preview_truncated {
        object.insert("truncated".to_string(), Value::Bool(true));
        object.insert("preview_truncated".to_string(), Value::Bool(true));
    }
    value
}

pub(super) fn limit_spooled_preview(value: Value, max_output_tokens: usize) -> Value {
    if value.get("spool_path").and_then(Value::as_str).is_none() {
        return value;
    }
    limit_output_preview(value, max_output_tokens)
}

#[cfg(test)]
mod tests {
    use super::super::ToolRegistry;
    use super::*;
    use crate::config::constants::tools;
    use serde_json::json;

    /// Session 20261127T032208Z: a 16 KB `exec_command` result requested with
    /// `max_output_tokens: 8000` was cut to a ~4 KB preview because the handler
    /// marked it spooled at the 8 KB default threshold.
    fn spooled_exec_response(output: &str) -> Value {
        json!({
            "output_spooled": true,
            "spool_path": ".vtcode/context/tool_outputs/exec_command_1.txt",
            "spool_complete": true,
            "total_output_bytes": output.len(),
            "output": output,
            "command": "sed -n '1,400p' src/lib.rs",
            "exit_code": 0
        })
    }

    #[tokio::test]
    async fn explicit_budget_keeps_complete_in_budget_command_output_inline() {
        let temp = tempfile::tempdir().unwrap();
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        let output = format!("HEAD\n{}\nTAIL", "x".repeat(16_000));
        let budget = OutputBudget {
            tokens: 6_000,
            explicit: true,
            output_fields: Vec::new(),
        };

        let result = registry
            .process_tool_output_with_budget(tools::EXEC_COMMAND, spooled_exec_response(&output), false, &budget)
            .await;

        assert_eq!(result["output"].as_str(), Some(output.as_str()));
        assert!(result.get("preview").is_none());
        assert!(result.get("output_spooled").is_none());
        assert_eq!(result["spool_path"], ".vtcode/context/tool_outputs/exec_command_1.txt");
    }

    #[tokio::test]
    async fn default_budget_still_condenses_handler_spooled_command_output() {
        let temp = tempfile::tempdir().unwrap();
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        let output = format!("HEAD\n{}\nTAIL", "x".repeat(16_000));

        let result = registry
            .process_tool_output_with_budget(
                tools::EXEC_COMMAND,
                spooled_exec_response(&output),
                false,
                &OutputBudget::mode_default(6_000),
            )
            .await;

        assert!(result.get("output").is_none());
        assert!(result["preview"].as_str().unwrap().len() <= 6 * 1024);
    }

    #[tokio::test]
    async fn explicit_budget_condenses_output_over_budget_or_truncated() {
        let temp = tempfile::tempdir().unwrap();
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        let explicit = OutputBudget {
            tokens: 2_000,
            explicit: true,
            output_fields: Vec::new(),
        };
        let over_budget = "y".repeat(2_000 * CHARS_PER_TOKEN + 1);
        let mut truncated = spooled_exec_response("short but truncated");
        truncated["truncated"] = json!(true);

        for value in [spooled_exec_response(&over_budget), truncated] {
            let result = registry
                .process_tool_output_with_budget(tools::EXEC_COMMAND, value, false, &explicit)
                .await;
            assert!(result.get("output").is_none(), "incomplete output must use the preview: {result}");
            assert!(result.get("preview").is_some());
        }
    }

    #[tokio::test]
    async fn explicit_budget_replaces_configured_spool_threshold() {
        let temp = tempfile::tempdir().unwrap();
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        // Above the 8 KB configured threshold, below the 6_000-token budget.
        let content = "z".repeat(12_000);
        let value = json!({"content": content});

        let explicit = registry
            .process_tool_output_with_budget(
                tools::UNIFIED_FILE,
                value.clone(),
                false,
                &OutputBudget {
                    tokens: 6_000,
                    explicit: true,
                    output_fields: Vec::new(),
                },
            )
            .await;
        assert!(explicit.get("spool_path").is_none());
        assert_eq!(explicit["content"].as_str().map(str::len), Some(12_000));

        let default = registry
            .process_tool_output_with_budget(tools::UNIFIED_FILE, value, false, &OutputBudget::mode_default(6_000))
            .await;
        assert!(default.get("spool_path").is_some());
    }

    #[tokio::test]
    async fn output_fields_project_the_preview_and_preserve_spool_provenance() {
        let temp = tempfile::tempdir().unwrap();
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        let budget = OutputBudget {
            tokens: 6_000,
            explicit: false,
            output_fields: vec!["items.id".to_string()],
        };
        let value = json!({
            "items": [{"id": 7, "body": "drop"}],
            "noise": "drop-me",
            "spool_path": ".vtcode/context/tool_outputs/items.txt",
        });
        let result = registry
            .process_tool_output_with_budget("mcp::workspace::list_items", value, true, &budget)
            .await;
        assert_eq!(result["items"], json!([{"id": 7}]));
        assert!(result.get("noise").is_none(), "{result}");
        assert_eq!(result["spool_path"], ".vtcode/context/tool_outputs/items.txt");
        assert_eq!(result["output_fields_applied"], json!(["items.id"]));

        // Split processing: the canonical preview stays unprojected for
        // history storage, so replay can re-project per caller instead of
        // replaying this call's trim as the full result.
        let split_value = json!({
            "items": [{"id": 7, "body": "canonical-keeps-me"}],
            "noise": "canonical-keeps-me-too",
        });
        let (projected, canonical) = registry
            .process_tool_output_split("mcp::workspace::list_items", split_value, true, &budget)
            .await;
        assert_eq!(projected["items"], json!([{"id": 7}]));
        assert_eq!(canonical["items"][0]["body"], "canonical-keeps-me");
        assert_eq!(canonical["noise"], "canonical-keeps-me-too");
        assert!(canonical.get("output_fields_applied").is_none(), "{canonical}");

        // No fields in the budget: pass-through in normalized shape (no
        // marker; normalization stamps `success` as it always has).
        let plain_budget = OutputBudget::mode_default(6_000);
        let plain_value = json!({"items": [{"id": 7, "body": "keep"}], "noise": "keep"});
        let plain = registry
            .process_tool_output_with_budget("mcp::workspace::list_items", plain_value.clone(), true, &plain_budget)
            .await;
        assert_eq!(plain, json!({"items": [{"id": 7, "body": "keep"}], "noise": "keep", "success": true}));

        // Array roots normalize to a `{success, result}` wrapper before
        // projection, so the live projection and a replay projection of
        // the canonical wrapper agree field-for-field.
        let array_value = json!([{"id": 1, "title": "x", "body": "drop"}]);
        let array_budget = OutputBudget {
            tokens: 6_000,
            explicit: false,
            output_fields: vec!["result.id".to_string()],
        };
        let (array_projected, array_canonical) = registry
            .process_tool_output_split("mcp::workspace::list_items", array_value, true, &array_budget)
            .await;
        assert_eq!(
            array_projected,
            json!({"success": true, "result": [{"id": 1}], "output_fields_applied": ["result.id"]})
        );
        assert_eq!(array_canonical["result"][0]["body"], "drop");
        let replayed =
            crate::tools::output_limits::project_output_fields(array_canonical.clone(), &array_budget.output_fields);
        assert_eq!(replayed, array_projected);
    }

    #[test]
    fn explicit_budget_detection_ignores_missing_and_null() {
        use crate::tools::output_limits::has_explicit_max_output_tokens;
        assert!(has_explicit_max_output_tokens(&json!({"max_output_tokens": 8000})));
        assert!(!has_explicit_max_output_tokens(&json!({})));
        assert!(!has_explicit_max_output_tokens(&json!({"max_output_tokens": null})));
    }
}
