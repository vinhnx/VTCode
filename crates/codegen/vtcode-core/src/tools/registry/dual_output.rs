//! Dual-channel tool execution helpers.

use anyhow::Result;
use serde_json::Value;
use tracing::{debug, warn};
use vtcode_commons::serde_helpers::json_to_string_pretty;

use crate::config::constants::tools;
use crate::tools::summarizers::{
    Summarizer,
    execution::BashSummarizer,
    file_ops::{EditSummarizer, ReadSummarizer},
};
use crate::tools::tool_intent;

use super::{SplitToolResult, ToolRegistry};

impl ToolRegistry {
    /// Execute tool with dual-channel output (Phase 4: Split Tool Results).
    ///
    /// This method enables significant token savings by separating:
    /// - `llm_content`: Concise summary sent to LLM context (token-optimized)
    /// - `ui_content`: Rich output displayed to user (full details)
    ///
    /// For tools with registered summarizers, this can achieve 90-97% token reduction
    /// on tool outputs while preserving full details for the UI.
    ///
    /// # Example
    /// This snippet is illustrative; registry setup and argument construction are
    /// omitted because they depend on the caller's tool inventory.
    /// ```rust,ignore
    /// let result = registry.execute_tool_dual("grep_file", args).await?;
    /// // result.llm_content: "Found 127 matches in 15 files. Key: src/tools/grep.rs (3)"
    /// // result.ui_content: [Full formatted output with all 127 matches]
    /// // Savings: ~98% token reduction
    /// ```
    pub async fn execute_tool_dual(&self, name: &str, args: Value) -> Result<SplitToolResult> {
        // Execute the tool using existing infrastructure
        let result = self.execute_tool_ref(name, &args).await?;

        // Convert Value to string for UI content
        let ui_content = if result.is_string() {
            result.as_str().unwrap_or("").to_string()
        } else {
            json_to_string_pretty(&result)
        };

        // Get canonical tool name for summarizer lookup
        // Resolve alias through registration lookup first
        let tool_name = if let Some(registration) = self.inventory.registration_for(name) {
            registration.name().to_string()
        } else {
            name.to_string() // Fallback to original name if not found
        };

        Ok(match tool_name.as_str() {
            tools::CODE_SEARCH => SplitToolResult::simple(tool_name.as_str(), ui_content),
            tools::UNIFIED_FILE => dual_file_operation_result(tool_name.as_str(), &args, ui_content),
            tools::UNIFIED_EXEC | tools::EXEC_COMMAND => dual_exec_result(tool_name.as_str(), &args, ui_content),
            tools::READ_FILE => {
                // Apply read file summarization
                let metadata = args.as_object().map(|_| args.clone());
                summarize_dual_output(
                    &ReadSummarizer::default(),
                    tool_name.as_str(),
                    ui_content,
                    metadata.as_ref(),
                    tools::READ_FILE,
                    None,
                    "Applied read file summarization",
                    "Failed to summarize read output, using simple result",
                )
            }
            tools::RUN_PTY_CMD => {
                // Apply bash execution summarization
                let metadata = args.as_object().map(|_| args.clone());
                summarize_dual_output(
                    &BashSummarizer::default(),
                    tool_name.as_str(),
                    ui_content,
                    metadata.as_ref(),
                    tools::RUN_PTY_CMD,
                    None,
                    "Applied bash summarization",
                    "Failed to summarize bash output, using simple result",
                )
            }
            tools::WRITE_FILE | tools::EDIT_FILE | tools::APPLY_PATCH => {
                // Apply edit/write file summarization
                summarize_dual_output(
                    &EditSummarizer::default(),
                    tool_name.as_str(),
                    ui_content,
                    None,
                    tool_name.as_str(),
                    None,
                    "Applied edit summarization",
                    "Failed to summarize edit output, using simple result",
                )
            }
            _ => {
                // No summarizer registered, use same content for both channels
                SplitToolResult::simple(tool_name.as_str(), ui_content)
            }
        })
    }
}

/// Summarize `ui_content` for the LLM channel, falling back to the simple
/// (unsummarized) result when the summarizer fails.
///
/// `log_tool` and `log_action` reproduce the per-surface structured log
/// fields exactly; surfaces without an action field pass `None`.
#[allow(
    clippy::too_many_arguments,
    reason = "mirrors the per-surface summarizer application shape across six call sites"
)]
fn summarize_dual_output<S: Summarizer>(
    summarizer: &S,
    tool_name: &str,
    ui_content: String,
    metadata: Option<&Value>,
    log_tool: &str,
    log_action: Option<&str>,
    success_message: &'static str,
    failure_message: &'static str,
) -> SplitToolResult {
    match summarizer.summarize(&ui_content, metadata) {
        Ok(llm_content) => {
            let savings = summarizer.estimate_savings(&ui_content, &llm_content);
            match log_action {
                Some(action) => {
                    debug!(
                        tool = log_tool,
                        action = action,
                        ui_tokens = %savings.ui_tokens,
                        llm_tokens = %savings.llm_tokens,
                        savings_pct = %savings.savings_percent,
                        "{success_message}"
                    );
                }
                None => {
                    debug!(
                        tool = log_tool,
                        ui_tokens = %savings.ui_tokens,
                        llm_tokens = %savings.llm_tokens,
                        savings_pct = %savings.savings_percent,
                        "{success_message}"
                    );
                }
            }
            SplitToolResult::new(tool_name, llm_content, ui_content)
        }
        Err(e) => {
            match log_action {
                Some(action) => {
                    warn!(
                        tool = log_tool,
                        action = action,
                        error = %e,
                        "{failure_message}"
                    );
                }
                None => {
                    warn!(
                        tool = log_tool,
                        error = %e,
                        "{failure_message}"
                    );
                }
            }
            SplitToolResult::simple(tool_name, ui_content)
        }
    }
}

/// Dual-output projection for the unified file-operation surface.
fn dual_file_operation_result(tool_name: &str, args: &Value, ui_content: String) -> SplitToolResult {
    match tool_intent::file_operation_action(args).unwrap_or("read") {
        "read" => {
            let mut metadata = args.clone();
            if let Value::Object(map) = &mut metadata
                && !map.contains_key("file_path")
            {
                let inferred_path = args
                    .get("path")
                    .or_else(|| args.get("file_path"))
                    .or_else(|| args.get("filepath"))
                    .or_else(|| args.get("target_path"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let Some(path) = inferred_path {
                    map.insert("file_path".to_string(), Value::String(path));
                }
            }

            summarize_dual_output(
                &ReadSummarizer::default(),
                tool_name,
                ui_content,
                Some(&metadata),
                tools::UNIFIED_FILE,
                Some("read"),
                "Applied file_operation read summarization",
                "Failed to summarize file_operation read output, using simple result",
            )
        }
        "write" | "edit" | "patch" | "move" | "copy" | "delete" => summarize_dual_output(
            &EditSummarizer::default(),
            tool_name,
            ui_content,
            None,
            tools::UNIFIED_FILE,
            Some("mutate"),
            "Applied file_operation mutation summarization",
            "Failed to summarize file_operation mutation output, using simple result",
        ),
        _ => SplitToolResult::simple(tool_name, ui_content),
    }
}

/// Dual-output projection for the unified exec surface.
fn dual_exec_result(tool_name: &str, args: &Value, ui_content: String) -> SplitToolResult {
    match tool_intent::command_session_action(args).unwrap_or("run") {
        "run" | "code" => {
            let metadata = args.as_object().map(|_| args.clone());
            summarize_dual_output(
                &BashSummarizer::default(),
                tool_name,
                ui_content,
                metadata.as_ref(),
                tools::UNIFIED_EXEC,
                Some("run"),
                "Applied command_session summarization",
                "Failed to summarize command_session output, using simple result",
            )
        }
        _ => SplitToolResult::simple(tool_name, ui_content),
    }
}
