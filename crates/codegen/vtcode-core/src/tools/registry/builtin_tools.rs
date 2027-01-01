//! Every built-in tool, in the order models see it: edit, execute, discover, then the rest.

use super::registration::{ToolCatalogSource, ToolRegistration};
use super::{ToolInventory, ToolRegistry};
use crate::config::constants::tools;
use crate::config::types::CapabilityLevel;
use crate::tool_policy::ToolPolicy;
use crate::tools::handlers::task_tracker::{
    task_tracker_description_for_workflow, task_tracker_parameter_schema_for_workflow,
};
use crate::tools::handlers::{PlanningWorkflowState, StartPlanningTool, TaskTrackerTool};
use crate::tools::native_memory;
use crate::tools::request_user_input::RequestUserInputTool;
use crate::tools::tool_intent::builtin_tool_behavior;
use crate::tools::web_fetch::{WEB_FETCH_DESCRIPTION, WebFetchTool, web_fetch_parameter_schema};
use crate::tools::web_search::{WEB_SEARCH_DESCRIPTION, WebSearchTool, web_search_parameter_schema};
use vtcode_config::{WebFetchConfig, WebSearchConfig};
use vtcode_utility_tool_specs::{
    AGENT_DESCRIPTION, ANSWER_SESSION_DESCRIPTION, ASK_SESSION_DESCRIPTION, COMPUTER_USE_DESCRIPTION,
    EXEC_COMMAND_DESCRIPTION, LIST_SESSIONS_DESCRIPTION, MCP_DESCRIPTION, SEARCH_TOOLS_DESCRIPTION,
    WRITE_STDIN_DESCRIPTION, agent_parameters, answer_session_parameters, apply_patch_parameters,
    ask_session_parameters, code_search_parameters, computer_use_parameters, cron_parameters, exec_command_parameters,
    list_files_parameters, list_sessions_parameters, mcp_parameters, read_file_parameters, search_tools_parameters,
    write_stdin_parameters,
};

/// Snapshot of the user-configurable bits of `ToolsConfig` that built-in
/// tools care about. A subset is intentional: most tools don't need the
/// whole `ToolsConfig`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolConfigSnapshot {
    /// Settings for the `web_search` tool (provider, cooldown, cache, cap).
    pub web_search: WebSearchConfig,
    /// Fail closed for web tools when the workspace config cannot be loaded.
    pub web_config_load_failed: bool,
    /// Settings for the `web_fetch` tool (mode, allow/block lists, https).
    pub web_fetch: WebFetchConfig,
}

/// Keep config failure independent of approval so permissive sessions cannot
/// send requests using default network restrictions or a different credential mode.
#[derive(Clone)]
struct ConfiguredWebTool<T> {
    inner: T,
    config_load_failed: bool,
}

impl<T> ConfiguredWebTool<T> {
    fn new(inner: T, config: &ToolConfigSnapshot) -> Self {
        Self {
            inner,
            config_load_failed: config.web_config_load_failed,
        }
    }
}

#[async_trait::async_trait]
impl<T: crate::tools::traits::Tool> crate::tools::traits::Tool for ConfiguredWebTool<T> {
    async fn execute(&self, args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        if self.config_load_failed {
            return Err(super::ToolExecutionError::policy_violation(self.name(),
                format!(
                    "Web tools are disabled because workspace configuration could not be loaded. Fix vtcode.toml before retrying. Use [tools.web_search] provider = \"{}\".",
                    vtcode_config::WebSearchProvider::Auto.backend_id(),
                )
            ).into());
        }
        self.inner.execute(args).await
    }

    fn name(&self) -> &str {
        self.inner.name()
    }
    fn description(&self) -> &str {
        self.inner.description()
    }
}

/// Register every built-in tool. An invalid registration is logged and skipped so the others still load.
pub fn register_builtin_tools(
    inventory: &ToolInventory,
    plan_state: &PlanningWorkflowState,
    tool_config: &ToolConfigSnapshot,
) {
    for mut registration in builtin_tools(plan_state, tool_config) {
        let tool_name = registration.name().to_string();
        if let Some(behavior) = builtin_tool_behavior(&tool_name) {
            registration = registration.with_behavior(behavior);
        }
        if let Err(err) = inventory.register_tool(registration.with_catalog_source(ToolCatalogSource::Builtin)) {
            tracing::warn!(tool = %tool_name, %err, "Failed to register built-in tool");
        }
    }
}

fn builtin_tools(plan_state: &PlanningWorkflowState, tool_config: &ToolConfigSnapshot) -> Vec<ToolRegistration> {
    let planning_active = plan_state.is_active();
    let web_fetch = ConfiguredWebTool::new(WebFetchTool::from_config(&tool_config.web_fetch), tool_config);
    let web_search = ConfiguredWebTool::new(WebSearchTool::with_config(tool_config.web_search.clone()), tool_config);
    vec![
        // Editing.
            ToolRegistration::new(
                tools::APPLY_PATCH,
                CapabilityLevel::Editing,
                ToolRegistry::apply_patch_executor,
            )
            .with_description(crate::tools::apply_patch::with_semantic_anchor_guidance(
                crate::tools::apply_patch::APPLY_PATCH_TOOL_DESCRIPTION,
            ))
            .with_parameter_schema(apply_patch_parameters())
            .with_permission(ToolPolicy::Prompt),
        // Shell.
            ToolRegistration::new(
                tools::EXEC_COMMAND,
                CapabilityLevel::Bash,
                ToolRegistry::exec_command_executor,
            )
            .with_description(EXEC_COMMAND_DESCRIPTION)
            .with_parameter_schema(exec_command_parameters())
            .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(
                tools::EXEC_PTY_CMD,
                CapabilityLevel::Bash,
                ToolRegistry::run_pty_cmd_executor,
            )
            .with_description(
                "Execute a shell command attached to a PTY (pseudo-terminal) so interactive and TTY-aware programs behave as in a real terminal. Use this when the command needs a controlling terminal (e.g. pagers, prompts, curses UIs). Returns output, exit status, and a reusable session id when the command is still running.",
            )
            .with_parameter_schema(exec_command_parameters())
            .with_permission(ToolPolicy::Allow)
            .hidden_from_llm(),
            ToolRegistration::new(
                tools::WRITE_STDIN,
                CapabilityLevel::Bash,
                ToolRegistry::write_stdin_executor,
            )
            .with_description(WRITE_STDIN_DESCRIPTION)
            .with_parameter_schema(write_stdin_parameters())
            .with_permission(ToolPolicy::Allow),
        // Search.
            ToolRegistration::new(
                tools::CODE_SEARCH,
                CapabilityLevel::CodeSearch,
                ToolRegistry::code_search_executor,
            )
            .with_description(
                "Search workspace code with one literal query (or `|`-separated literal alternatives). Use optional path, file_types, result_types, and max_results filters to find definitions, syntactic usages, text matches, and matching paths.",
            )
            .with_parameter_schema(code_search_parameters())
            .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(
                tools::MCP,
                CapabilityLevel::CodeSearch,
                ToolRegistry::mcp_executor,
            )
            .with_description(MCP_DESCRIPTION)
            .with_parameter_schema(mcp_parameters())
            .with_permission(ToolPolicy::Allow)
            .with_aliases([
                tools::MCP_SEARCH_TOOLS,
                tools::MCP_GET_TOOL_DETAILS,
                tools::MCP_LIST_SERVERS,
                tools::MCP_CONNECT_SERVER,
                tools::MCP_DISCONNECT_SERVER,
                "mcp_tool_search",
                "mcp_tool_details",
            ]),
            ToolRegistration::new(
                tools::SEARCH_TOOLS,
                CapabilityLevel::Basic,
                ToolRegistry::search_tools_executor,
            )
            .with_description(SEARCH_TOOLS_DESCRIPTION)
            .with_parameter_schema(search_tools_parameters())
            .with_permission(ToolPolicy::Allow),
        // Computer use. Prompt is explicit: computer control must never silently become auto-approved. The turn loop
        // intercepts the call; this executor only fires if that interception is bypassed.
            ToolRegistration::new(
                tools::COMPUTER_USE,
                CapabilityLevel::CodeSearch,
                ToolRegistry::computer_use_executor,
            )
            .with_description(COMPUTER_USE_DESCRIPTION)
            .with_parameter_schema(computer_use_parameters())
            .with_permission(ToolPolicy::Prompt),
        // User interaction, memory, and schedules.
            ToolRegistration::new(
                tools::RECORD_DECISION,
                CapabilityLevel::Basic,
                ToolRegistry::record_decision_executor,
            )
            .with_description(
                "Use to record consequential choices, rejected approaches, or recovery changes with public rationale. \
                 Optional evidence IDs must belong to the current session task. Rationale is agent-reported; \
                 ordinary commands need no record.",
            )
            .with_parameter_schema(vtcode_utility_tool_specs::record_decision_parameters())
            .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(
                tools::MESSAGE_USER,
                CapabilityLevel::Basic,
                ToolRegistry::message_user_executor,
            )
            .with_description(
                "Post Markdown to the user's conversation (max 8000 chars) as an explicit post; final: true ends \
                 the turn with your answer. Routine progress belongs in plain text, not here.",
            )
            .with_parameter_schema(vtcode_utility_tool_specs::message_user_parameters())
            .with_permission(ToolPolicy::Allow),
            ToolRegistration::from_tool_instance(
                tools::REQUEST_USER_INPUT,
                CapabilityLevel::Basic,
                RequestUserInputTool,
            ),
            ToolRegistration::new(
                tools::MEMORY,
                CapabilityLevel::Basic,
                ToolRegistry::memory_executor,
            )
            .with_description(native_memory::MEMORY_TOOL_DESCRIPTION)
            .with_parameter_schema(native_memory::parameter_schema())
            .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(
                tools::CRON,
                CapabilityLevel::Basic,
                ToolRegistry::cron_executor,
            )
            .with_description(
                "Create, list, or delete session-scoped scheduled prompts. Use action=create to schedule a prompt, action=list to show scheduled prompts, or action=delete to remove one by id. Do not schedule per-minute jobs because they exhaust the per-turn tool wall-clock budget. Scheduled prompts end when the vtcode process exits.",
            )
            .with_parameter_schema(cron_parameters())
            .with_aliases([
                tools::CRON_CREATE,
                tools::CRON_LIST,
                tools::CRON_DELETE,
                "schedule_task",
                "loop_create",
                "scheduled_tasks",
                "cancel_scheduled_task",
            ]),
        // File reads and harness-internal helpers.
            ToolRegistration::new(tools::READ_FILE, CapabilityLevel::CodeSearch, ToolRegistry::read_file_executor)
                .with_description(
                    "Read one text file, or a line range of it with `offset` and `limit`. Prefer one wide read over many small ones.",
                )
                .with_parameter_schema(read_file_parameters())
                .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(tools::LIST_FILES, CapabilityLevel::CodeSearch, ToolRegistry::list_files_executor)
                .with_description(
                    "List files and directories to discover paths, with pagination through `page` and `per_page`.",
                )
                .with_parameter_schema(list_files_parameters())
                .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(tools::WRITE_FILE, CapabilityLevel::Editing, ToolRegistry::write_file_executor)
                .with_description("Write or overwrite a file with new content. Internal file helper.")
                .hidden_from_llm(),
            ToolRegistration::new(tools::EDIT_FILE, CapabilityLevel::Editing, ToolRegistry::edit_file_executor)
                .with_description("Apply a surgical text replacement in a file. Internal file helper.")
                .hidden_from_llm(),
            ToolRegistration::new(tools::RUN_PTY_CMD, CapabilityLevel::Bash, ToolRegistry::run_pty_cmd_executor)
                .with_description("Run a one-shot PTY command. Internal execution helper.")
                .hidden_from_llm(),
            ToolRegistration::new(tools::SEND_PTY_INPUT, CapabilityLevel::Bash, ToolRegistry::send_pty_input_executor)
                .with_description("Send stdin to an active PTY session. Internal execution helper.")
                .hidden_from_llm(),
            ToolRegistration::new(
                tools::READ_PTY_SESSION,
                CapabilityLevel::Bash,
                ToolRegistry::read_pty_session_executor,
            )
            .with_description("Read buffered output from a PTY session. Internal execution helper.")
            .hidden_from_llm(),
            ToolRegistration::new(
                tools::CREATE_PTY_SESSION,
                CapabilityLevel::Bash,
                ToolRegistry::create_pty_session_executor,
            )
            .with_description("Create an interactive PTY session. Internal execution helper.")
            .hidden_from_llm(),
            ToolRegistration::new(
                tools::LIST_PTY_SESSIONS,
                CapabilityLevel::Bash,
                ToolRegistry::list_pty_sessions_executor,
            )
            .with_description("List all active PTY sessions. Internal execution helper.")
            .hidden_from_llm(),
            ToolRegistration::new(
                tools::CLOSE_PTY_SESSION,
                CapabilityLevel::Bash,
                ToolRegistry::close_pty_session_executor,
            )
            .with_description("Close a PTY session by ID. Internal execution helper.")
            .hidden_from_llm(),
            ToolRegistration::new(tools::GET_ERRORS, CapabilityLevel::CodeSearch, ToolRegistry::get_errors_executor)
                .with_description(
                    "Retrieve compilation/lint errors from the most recent run. Internal — used by the harness surface.",
                )
                .hidden_from_llm(),
        // Agents and other sessions.
            ToolRegistration::new(tools::AGENT, CapabilityLevel::Basic, ToolRegistry::agent_executor)
                .with_description(AGENT_DESCRIPTION)
                .with_parameter_schema(agent_parameters())
                .with_aliases([
                    tools::SPAWN_AGENT,
                    tools::SPAWN_BACKGROUND_SUBPROCESS,
                    tools::SEND_INPUT,
                    tools::RESUME_AGENT,
                    tools::WAIT_AGENT,
                    tools::CLOSE_AGENT,
                    "delegate",
                    "subagent",
                    "background_subagent",
                    "launch_background_helper",
                    "message_agent",
                    "continue_agent",
                    "resume_subagent",
                    "wait_subagent",
                    "close_subagent",
                ]),
            ToolRegistration::new("matrix", CapabilityLevel::Basic, ToolRegistry::matrix_executor)
                .with_description(vtcode_utility_tool_specs::MATRIX_DESCRIPTION)
                .with_parameter_schema(vtcode_utility_tool_specs::matrix_parameters()),
            ToolRegistration::new(
                tools::ASK_SESSION,
                CapabilityLevel::Basic,
                ToolRegistry::ask_session_executor,
            )
            .with_description(ASK_SESSION_DESCRIPTION)
            .with_parameter_schema(ask_session_parameters()),
            ToolRegistration::new(
                tools::ANSWER_SESSION,
                CapabilityLevel::Basic,
                ToolRegistry::answer_session_executor,
            )
            .with_description(ANSWER_SESSION_DESCRIPTION)
            .with_parameter_schema(answer_session_parameters()),
            ToolRegistration::new(
                tools::LIST_SESSIONS,
                CapabilityLevel::Basic,
                ToolRegistry::list_sessions_executor,
            )
            .with_description(LIST_SESSIONS_DESCRIPTION)
            .with_parameter_schema(list_sessions_parameters()),
        // Planning.
            ToolRegistration::from_tool_instance(
                tools::START_PLANNING,
                CapabilityLevel::Basic,
                StartPlanningTool::new(plan_state.clone()),
            ),
            ToolRegistration::from_tool_instance(
                tools::TASK_TRACKER,
                CapabilityLevel::Basic,
                TaskTrackerTool::new(plan_state.workspace_root().unwrap_or_default(), plan_state.clone()),
            )
            .with_description(task_tracker_description_for_workflow(planning_active))
            .with_parameter_schema(task_tracker_parameter_schema_for_workflow(planning_active))
            .with_aliases(["plan_manager", "track_tasks", "checklist"]),
        // Web.
            ToolRegistration::from_tool_instance(tools::WEB_FETCH, CapabilityLevel::Basic, web_fetch)
                .with_description(WEB_FETCH_DESCRIPTION)
                .with_parameter_schema(web_fetch_parameter_schema())
                .with_permission(ToolPolicy::Prompt)
                .with_aliases(["fetch_url", "web"]),
            ToolRegistration::from_tool_instance(tools::WEB_SEARCH, CapabilityLevel::Basic, web_search)
                .with_description(WEB_SEARCH_DESCRIPTION)
                .with_parameter_schema(web_search_parameter_schema())
                .with_permission(ToolPolicy::Prompt)
                .with_aliases(["search_web", "websearch"]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::constants::tools;
    use std::sync::Arc;

    #[tokio::test]
    async fn builtin_tools_populate_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let inventory = ToolInventory::new(
            temp.path().to_path_buf(),
            Arc::new(crate::tools::edited_file_monitor::EditedFileMonitor::new()),
        );
        let plan_state = PlanningWorkflowState::new(temp.path().to_path_buf());

        register_builtin_tools(&inventory, &plan_state, &ToolConfigSnapshot::default());

        assert!(inventory.has_tool(tools::CODE_SEARCH), "CODE_SEARCH should be registered");
        assert!(inventory.has_tool(tools::EXEC_COMMAND), "EXEC_COMMAND should be registered");
        assert!(inventory.has_tool(tools::SEARCH_TOOLS), "SEARCH_TOOLS should be registered");
        assert!(inventory.has_tool(tools::RECORD_DECISION), "RECORD_DECISION should be registered");
    }

    /// A default Build session has no matrix access, so the runtime strips
    /// the `matrix` tool from every catalog projection
    /// (`catalog_facade::schema_entries`). The harness-tax envelope a model
    /// receives must therefore be measured through that gate: `matrix` alone
    /// costs ~911 schema tokens, which is most of the budget.
    #[tokio::test]
    async fn shipped_schema_envelope_excludes_tools_the_session_cannot_use() {
        use crate::config::ToolDocumentationMode;
        use crate::tools::handlers::{SessionSurface, SessionToolsConfig, ToolModelCapabilities};

        let temp = tempfile::tempdir().unwrap();
        let registry = ToolRegistry::new_for_schema(temp.path().to_path_buf()).await;
        let config = SessionToolsConfig::full_public(
            SessionSurface::Interactive,
            CapabilityLevel::CodeSearch,
            ToolDocumentationMode::Progressive,
            ToolModelCapabilities::default(),
        );

        let entries = registry.schema_entries(config).await;
        assert!(
            entries.iter().all(|entry| entry.name != "matrix"),
            "a session without matrix access must not receive the matrix schema"
        );

        let total_tokens: usize = entries
            .iter()
            .map(|entry| {
                let payload = serde_json::json!({
                    "name": entry.name,
                    "description": entry.description,
                    "parameters": entry.parameters,
                });
                payload.to_string().len() / 4
            })
            .sum();
        // Measured 2,541: two deliberate, needle-pinned exec_command
        // description additions (static-command/quoting rules and the
        // computer_use routing pointer) account for the +71 tokens since the
        // 2,500 ceiling. Same ~30-token headroom policy as the builtin
        // envelope test — see its comment for the arithmetic. Measured 2,671
        // after `message_user` joined the always-eager default surface; the
        // builtin envelope test documents the +130-token rationale and the
        // rejected +346-token `output_fields`-everywhere advertisement
        // (now MCP/dynamic schemas only). Later video-segment and
        // long-yield text pushed the measured envelope to 2,738;
        // trimmed parameter descriptions restored the budget.
        assert!(
            total_tokens <= 2_700,
            "the shipped Progressive schema envelope is {total_tokens} tokens; expected <= 2_700. \
             This is the harness-tax budget, measured through the runtime's access gate."
        );
    }

    #[tokio::test]
    async fn task_tracker_registration_matches_planning_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let inventory = ToolInventory::new(
            temp.path().to_path_buf(),
            Arc::new(crate::tools::edited_file_monitor::EditedFileMonitor::new()),
        );
        let plan_state = PlanningWorkflowState::new(temp.path().to_path_buf());
        plan_state.enable();

        register_builtin_tools(&inventory, &plan_state, &ToolConfigSnapshot::default());

        let registration = inventory
            .get_registration(tools::TASK_TRACKER)
            .expect("planning task_tracker registration should exist");
        assert_eq!(registration.description(), Some(task_tracker_description_for_workflow(true)));
        assert_eq!(registration.parameter_schema().expect("planning schema")["properties"]["index"]["minimum"], 1);
    }
}
