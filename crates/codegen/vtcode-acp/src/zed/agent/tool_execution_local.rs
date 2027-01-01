use super::ZedAgent;
use crate::acp;
use crate::reports::{
    TOOL_RESPONSE_KEY_CONTENT, TOOL_RESPONSE_KEY_PATH, TOOL_RESPONSE_KEY_STATUS, TOOL_RESPONSE_KEY_TOOL,
    TOOL_RESPONSE_KEY_TRUNCATED, TOOL_SUCCESS_LABEL, ToolExecutionReport, create_diff_content,
};
use crate::tooling::{
    TOOL_LIST_FILES_ITEMS_KEY, TOOL_LIST_FILES_MESSAGE_KEY, TOOL_LIST_FILES_PATH_ARG, TOOL_LIST_FILES_RESULT_KEY,
    TOOL_LIST_FILES_SUMMARY_MAX_ITEMS, TOOL_LIST_FILES_URI_ARG, TOOL_READ_FILE_LIMIT_ARG, TOOL_READ_FILE_LINE_ARG,
};
use crate::zed::connection::ConnectionHandle;
use crate::zed::types::SessionHandle;
use anyhow::Result;
use serde_json::{Value, json};
use std::path::PathBuf;
use tracing::warn;
use vtcode_core::config::constants::tools;
use vtcode_core::permissions::{ResolvedPermissionDecision, build_permission_request, evaluate_effective_permissions};
use vtcode_core::tools::registry::{ExecutionPolicySnapshot, ToolExecutionRequest, ToolPermissionDecision};
use vtcode_core::tools::traits::Tool;
use vtcode_core::utils::ansi_parser::strip_ansi;
use vtcode_core::utils::path::ensure_path_within_workspace;

const RESTRICTED_LOCAL_TOOLS: &[&str] = &["debug_agent", "analyze_agent", "execute_code"];

impl ZedAgent {
    /// Authoritative dispatch check for model-returned local calls.
    ///
    /// Tool-catalog advertisement already filters by the selected primary
    /// agent, but the model supplies names and arguments freely, so the
    /// agent's policy is re-evaluated here against the concrete call: the
    /// tool-name gate, then the effective global+agent permission decision
    /// on the actual arguments. Read-only selections (such as the plan
    /// agent) additionally require the call to satisfy the planning-workflow
    /// gate. `Ask` outcomes are left to the client permission round-trip,
    /// which runs before dispatch; only `Deny` fails here.
    fn admit_local_tool_call(&self, primary_agent: &str, tool_name: &str, args: &Value) -> Result<(), String> {
        if !self.primary_agents.allows_local_tool(primary_agent, tool_name) {
            return Err(format!("Tool '{tool_name}' is not allowed for primary agent '{primary_agent}'"));
        }
        let Some(agent_permissions) = self.primary_agents.permissions_for(primary_agent) else {
            return Err(format!("Unknown primary agent '{primary_agent}'"));
        };
        let workspace = &self.config.workspace;
        let request = build_permission_request(workspace, workspace, tool_name, Some(args));
        if evaluate_effective_permissions(&self.settings.permissions, agent_permissions, workspace, workspace, &request)
            == ResolvedPermissionDecision::Deny
        {
            return Err(format!("Tool '{tool_name}' is denied by primary agent '{primary_agent}' permissions"));
        }
        if self.primary_agents.is_read_only_agent(primary_agent)
            && !self.local_tool_registry.is_planning_active_allowed(tool_name, args)
        {
            return Err(format!("Tool '{tool_name}' is blocked while primary agent '{primary_agent}' is read-only"));
        }
        Ok(())
    }

    pub(super) async fn execute_local_tool(
        &self,
        tool_name: &str,
        args: &Value,
        call_id: &str,
        command_id: Option<String>,
        permission_granted: bool,
        primary_agent: &str,
    ) -> ToolExecutionReport {
        if RESTRICTED_LOCAL_TOOLS.contains(&tool_name) {
            warn!(tool = tool_name, "Attempted execution of restricted tool from external ACP client");
            return ToolExecutionReport::failure(
                tool_name,
                &format!("Tool '{tool_name}' is not available to external clients"),
            );
        }

        if let Err(reason) = self.admit_local_tool_call(primary_agent, tool_name, args) {
            return ToolExecutionReport::failure(tool_name, &reason);
        }

        if permission_granted {
            self.preapprove_granted_local_tool(tool_name).await;
        }

        let policy = ExecutionPolicySnapshot::default()
            .with_invocation_id(Some(call_id.to_string()))
            .with_command_session_id(command_id);
        let request = ToolExecutionRequest::new(tool_name, args.clone()).with_policy(policy);
        let outcome = self.local_tool_registry.execute_public_tool_request(request).await;
        match (outcome.output, outcome.error) {
            (Some(output), None) => {
                let content = self.render_local_tool_content(tool_name, &output);
                ToolExecutionReport::from_local_output(tool_name, output, content, Vec::new())
            }
            (_, Some(error)) => {
                let message = error.user_message();
                warn!(
                    error = %message,
                    tool = tool_name,
                    attempts = outcome.attempts,
                    "Failed to execute local tool"
                );
                ToolExecutionReport::failure(tool_name, &message)
            }
            (None, None) => ToolExecutionReport::failure(tool_name, "Tool execution finished without output or error"),
        }
    }

    /// Stop the foreground commands of a cancelled prompt.
    ///
    /// Dropping a tool call only abandons the wait; the process belongs to the
    /// registry. Background commands are the user's and keep running.
    pub(super) async fn stop_prompt_commands(&self, session: &SessionHandle) {
        let ids = match session.commands.lock() {
            Ok(mut commands) => std::mem::take(&mut *commands),
            Err(_) => return,
        };
        if ids.is_empty() {
            return;
        }
        let running = self.local_tool_registry.in_progress_foreground_exec_sessions(usize::MAX).await;
        let stops = running
            .iter()
            .map(|command| command.id.as_str())
            .filter(|id| ids.contains(*id))
            .map(|id| async move {
                let manager = self.local_tool_registry.exec_session_manager();
                let stopped = match manager.force_terminate_session(id).await {
                    Ok(()) => self.local_tool_registry.close_harness_exec_session(id).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = stopped {
                    warn!(command_session = id, %error, "Failed to stop the command of a cancelled prompt");
                }
            });
        drop(futures::future::join_all(stops).await);
    }

    /// Reserve the registry's one-shot approval for a call the ACP client just granted.
    ///
    /// The ACP permission request runs before the local registry policy gate, so a
    /// `prompt`-policy tool (for example `apply_patch`) would otherwise be evaluated a
    /// second time with no permission handler available to answer it, and be denied.
    /// This mirrors the interactive CLI, which calls `mark_tool_preapproved` after the
    /// user approves. A configured `deny` policy stays authoritative: a client approval
    /// is not a policy override, so no reservation is made and the gate reports the
    /// denial unchanged.
    async fn preapprove_granted_local_tool(&self, tool_name: &str) {
        match self.local_tool_registry.evaluate_tool_policy(tool_name).await {
            Ok(ToolPermissionDecision::Deny) => {
                warn!(
                    tool = tool_name,
                    "ACP client granted permission but the workspace tool policy denies execution; not preapproving"
                );
            }
            Ok(_) => self.local_tool_registry.mark_tool_preapproved(tool_name).await,
            Err(error) => {
                warn!(
                    tool = tool_name,
                    %error,
                    "Failed to evaluate workspace tool policy before preapproval; leaving the policy gate in place"
                );
            }
        }
    }

    fn render_local_tool_content(&self, tool_name: &str, output: &Value) -> Vec<acp::ToolCallContent> {
        if tool_name == tools::EDIT_FILE || tool_name == tools::WRITE_FILE || tool_name == tools::CREATE_FILE {
            if let (Some(path), Some(old_text), Some(new_text)) = (
                output.get("path").and_then(Value::as_str),
                output.get("old_text").and_then(Value::as_str),
                output.get("new_text").and_then(Value::as_str),
            ) {
                return vec![create_diff_content(path, Some(old_text), new_text)];
            }
            if let (Some(path), Some(new_text)) =
                (output.get("path").and_then(Value::as_str), output.get("new_text").and_then(Value::as_str))
            {
                return vec![create_diff_content(path, None, new_text)];
            }
        }

        let mut sections = Vec::with_capacity(10);

        if let Some(stdout) = output.get("stdout").and_then(Value::as_str).filter(|value| !value.is_empty()) {
            let plain = strip_ansi(stdout);
            let (rendered, truncated) = self.truncate_text(&plain);
            sections.push(format!("stdout:\n{rendered}"));
            if truncated {
                sections.push("[stdout truncated]".to_string());
            }
        }

        if let Some(stderr) = output.get("stderr").and_then(Value::as_str).filter(|value| !value.is_empty()) {
            let plain = strip_ansi(stderr);
            let (rendered, truncated) = self.truncate_text(&plain);
            sections.push(format!("stderr:\n{rendered}"));
            if truncated {
                sections.push("[stderr truncated]".to_string());
            }
        }

        if sections.is_empty() {
            if let Some(message) = output.get("message").and_then(Value::as_str).filter(|value| !value.is_empty()) {
                let plain = strip_ansi(message);
                let (rendered, truncated) = self.truncate_text(&plain);
                sections.push(rendered);
                if truncated {
                    sections.push("[message truncated]".to_string());
                }
            } else {
                let summary = serde_json::to_string_pretty(output).unwrap_or_else(|_| output.to_string());
                let plain = strip_ansi(&summary);
                let (rendered, truncated) = self.truncate_text(&plain);
                sections.push(rendered);
                if truncated {
                    sections.push("[response truncated]".to_string());
                }
            }
        }

        if sections.is_empty() {
            sections.push(format!("{tool_name} completed without output"));
        }

        vec![acp::ToolCallContent::from(sections.join("\n"))]
    }

    pub(super) async fn run_read_file(
        &self,
        client: &ConnectionHandle,
        session_id: &acp::SessionId,
        args: &Value,
    ) -> Result<ToolExecutionReport, String> {
        let path = self.parse_tool_path(args)?;
        let line = Self::parse_positive_argument(args, TOOL_READ_FILE_LINE_ARG)?;
        let limit = Self::parse_positive_argument(args, TOOL_READ_FILE_LIMIT_ARG)?;

        let request = acp::ReadTextFileRequest::new(session_id.clone(), path.clone())
            .line(line)
            .limit(limit);

        let response = client.read_text_file(request).await.map_err(|error| {
            warn!(%error, path = ?path, "Failed to read file via ACP client");
            format!("Unable to read file: {error}")
        })?;

        let plain_response = strip_ansi(&response.content);
        let (truncated_content, truncated) = self.truncate_text(&plain_response);
        let mut tool_content = truncated_content.clone();
        if truncated {
            tool_content.push_str("\n\n[truncated]");
        }

        let payload = json!({
            TOOL_RESPONSE_KEY_STATUS: TOOL_SUCCESS_LABEL,
            TOOL_RESPONSE_KEY_TOOL: tools::READ_FILE,
            TOOL_RESPONSE_KEY_PATH: path.to_string_lossy(),
            TOOL_RESPONSE_KEY_CONTENT: truncated_content,
            TOOL_RESPONSE_KEY_TRUNCATED: truncated,
        });

        let locations = vec![acp::ToolCallLocation::new(path.clone()).line(line)];

        Ok(ToolExecutionReport::success(vec![acp::ToolCallContent::from(tool_content)], locations, payload))
    }

    pub(crate) async fn run_list_files(&self, args: &Value) -> Result<ToolExecutionReport, String> {
        let Some(tool) = &self.file_ops_tool else {
            return Err("List files tool is unavailable".to_string());
        };

        let resolved_path = self.resolve_list_files_path(args)?.unwrap_or_else(|| ".".into());

        let mut normalized_args = match args.clone() {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        drop(normalized_args.insert(TOOL_LIST_FILES_PATH_ARG.to_string(), Value::String(resolved_path)));
        let normalized_args = Value::Object(normalized_args);

        let listing = tool.execute(normalized_args).await.map_err(|error| {
            let detail = error.to_string();
            warn!(error = %detail, "Failed to execute list_files tool");
            format!("Unable to list files: {detail}")
        })?;

        let content = Self::list_files_content(&listing);
        let locations = Self::list_files_locations(&listing);
        let payload = json!({
            TOOL_RESPONSE_KEY_STATUS: TOOL_SUCCESS_LABEL,
            TOOL_RESPONSE_KEY_TOOL: tools::LIST_FILES,
            TOOL_LIST_FILES_RESULT_KEY: listing,
        });

        Ok(ToolExecutionReport::success(content, locations, payload))
    }

    fn resolve_list_files_path(&self, args: &Value) -> Result<Option<String>, String> {
        if let Some(path) = args
            .get(TOOL_LIST_FILES_PATH_ARG)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            return Ok(Some(path.to_string()));
        }

        if let Some(uri) = args
            .get(TOOL_LIST_FILES_URI_ARG)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            let resolved = self.parse_resource_path(uri)?;
            let workspace_root = self.workspace_root();
            let normalized = ensure_path_within_workspace(&resolved, workspace_root)
                .map_err(|_err| "list_files path must stay within the workspace".to_string())?;

            if normalized == workspace_root {
                return Ok(Some(".".into()));
            }

            if let Ok(relative) = normalized.strip_prefix(workspace_root) {
                if relative.as_os_str().is_empty() {
                    return Ok(Some(".".into()));
                }
                return Ok(Some(relative.to_string_lossy().into()));
            }

            return Ok(Some(normalized.to_string_lossy().into()));
        }

        Ok(None)
    }

    fn list_files_content(output: &Value) -> Vec<acp::ToolCallContent> {
        let mut lines = Vec::new();

        if let (Some(count), Some(total)) =
            (output.get("count").and_then(Value::as_u64), output.get("total").and_then(Value::as_u64))
        {
            lines.push(format!("Showing {count} of {total} items"));
        }

        if let Some(items) = output.get(TOOL_LIST_FILES_ITEMS_KEY).and_then(Value::as_array) {
            if items.is_empty() {
                lines.push("No items found.".to_string());
            } else {
                for item in items.iter().take(TOOL_LIST_FILES_SUMMARY_MAX_ITEMS) {
                    let path = item
                        .get("path")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("name").and_then(Value::as_str))
                        .unwrap_or("(unknown)");
                    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("file");
                    let prefix = match item_type {
                        "directory" => "[dir]",
                        "file" => "[file]",
                        other => other,
                    };
                    lines.push(format!("{prefix} {path}"));
                }

                if items.len() > TOOL_LIST_FILES_SUMMARY_MAX_ITEMS {
                    let remaining = items.len() - TOOL_LIST_FILES_SUMMARY_MAX_ITEMS;
                    lines.push(format!("… and {remaining} more"));
                }
            }
        } else {
            lines.push("No results returned.".to_string());
        }

        if let Some(has_more) = output.get("has_more").and_then(Value::as_bool)
            && has_more
        {
            lines.push("Additional results available (adjust page or per_page to view more).".to_string());
        }

        if let Some(message) = output
            .get(TOOL_LIST_FILES_MESSAGE_KEY)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            lines.push(message.to_string());
        }

        if lines.is_empty() {
            lines.push("No results.".to_string());
        }

        vec![acp::ToolCallContent::from(lines.join(" "))]
    }

    fn list_files_locations(output: &Value) -> Vec<acp::ToolCallLocation> {
        let Some(items) = output.get(TOOL_LIST_FILES_ITEMS_KEY).and_then(Value::as_array) else {
            return Vec::new();
        };

        items
            .iter()
            .filter_map(|item| {
                item.get("path")
                    .or_else(|| item.get("name"))
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
            })
            .take(TOOL_LIST_FILES_SUMMARY_MAX_ITEMS)
            .map(acp::ToolCallLocation::new)
            .collect()
    }
}

#[cfg(test)]
mod tests;
