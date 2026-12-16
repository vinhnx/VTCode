//! Builtin tool pack implementations.
//!
//! Each struct below implements [`ToolPack`] for a logical group of related
//! tools. The `register()` method batch-registers its tools into the inventory
//! in a single pass.
//!
//! The `linkme::distributed_slice` macro uses `link_section` internally,
//! which triggers the `unsafe_code` lint. This is inherent to the crate's
//! mechanism and cannot be avoided at the call site.
#![allow(
    unsafe_code,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]

use std::sync::Arc;

use linkme::distributed_slice;

use crate::config::constants::tools;
use crate::config::types::CapabilityLevel;
use crate::tool_policy::ToolPolicy;
use crate::tools::handlers::task_tracker::{
    task_tracker_description_for_workflow, task_tracker_parameter_schema_for_workflow,
};
use crate::tools::handlers::{PlanningWorkflowState, StartPlanningTool, TaskTrackerTool};
use crate::tools::native_memory;
use crate::tools::registry::distributed::ToolConfigSnapshot;
use crate::tools::registry::pack::BUILTIN_PACKS;
use crate::tools::registry::pack::{ToolPack, batch_register};
use crate::tools::registry::registration::ToolRegistration;
use crate::tools::registry::{ToolInventory, ToolRegistry, native_cgp_tool_factory};
use crate::tools::request_user_input::RequestUserInputTool;
use crate::tools::web_fetch::{WEB_FETCH_DESCRIPTION, WebFetchTool, web_fetch_parameter_schema};
use crate::tools::web_search::{WEB_SEARCH_DESCRIPTION, WebSearchTool, web_search_parameter_schema};
use vtcode_utility_tool_specs::{
    AGENT_DESCRIPTION, ANSWER_SESSION_DESCRIPTION, ASK_SESSION_DESCRIPTION, COMPUTER_USE_DESCRIPTION,
    EXEC_COMMAND_DESCRIPTION, LIST_SESSIONS_DESCRIPTION, MCP_DESCRIPTION, SEARCH_TOOLS_DESCRIPTION,
    WRITE_STDIN_DESCRIPTION, agent_parameters, answer_session_parameters, apply_patch_parameters,
    ask_session_parameters, code_search_parameters, computer_use_parameters, cron_parameters, exec_command_parameters,
    list_files_parameters, list_sessions_parameters, mcp_parameters, search_tools_parameters, write_stdin_parameters,
};

// ===========================================================================
// HITL Pack
// ===========================================================================

#[derive(Default)]
pub struct HitlPack;

#[async_trait::async_trait]
impl ToolPack for HitlPack {
    fn pack_id(&self) -> &'static str {
        "hitl"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        let registrations = vec![
            ToolRegistration::new(
                tools::RECORD_DECISION,
                CapabilityLevel::Basic,
                false,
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
                false,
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
            )
            .with_native_cgp_factory(native_cgp_tool_factory(|| RequestUserInputTool)),
            ToolRegistration::new(
                tools::MEMORY,
                CapabilityLevel::Basic,
                false,
                ToolRegistry::memory_executor,
            )
            .with_description(native_memory::MEMORY_TOOL_DESCRIPTION)
            .with_parameter_schema(native_memory::parameter_schema())
            .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(
                tools::CRON,
                CapabilityLevel::Basic,
                false,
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
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Planning Pack
// ===========================================================================

#[derive(Default)]
pub struct PlanningPack;

#[async_trait::async_trait]
impl ToolPack for PlanningPack {
    fn pack_id(&self) -> &'static str {
        "planning"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        let planning_active = plan_state.is_active();
        let plan_state = Clone::clone(plan_state);
        let factory_state = Arc::new(plan_state.clone());
        let start_factory = Arc::clone(&factory_state);
        let tracker_factory = Arc::clone(&factory_state);
        let registrations = vec![
            ToolRegistration::from_tool_instance(
                tools::START_PLANNING,
                CapabilityLevel::Basic,
                StartPlanningTool::new(plan_state.clone()),
            )
            .with_native_cgp_factory(native_cgp_tool_factory(move || {
                let state = Arc::clone(&start_factory);
                StartPlanningTool::new(state.as_ref().clone())
            })),
            ToolRegistration::from_tool_instance(
                tools::TASK_TRACKER,
                CapabilityLevel::Basic,
                TaskTrackerTool::new(plan_state.workspace_root().unwrap_or_default(), plan_state.clone()),
            )
            .with_native_cgp_factory(native_cgp_tool_factory(move || {
                let state = Arc::clone(&tracker_factory);
                TaskTrackerTool::new(state.as_ref().workspace_root().unwrap_or_default(), state.as_ref().clone())
            }))
            .with_description(task_tracker_description_for_workflow(planning_active))
            .with_parameter_schema(task_tracker_parameter_schema_for_workflow(planning_active))
            .with_aliases(["plan_manager", "track_tasks", "checklist"]),
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Multi-Agent Pack
// ===========================================================================

#[derive(Default)]
pub struct MultiAgentPack;

#[async_trait::async_trait]
impl ToolPack for MultiAgentPack {
    fn pack_id(&self) -> &'static str {
        "multi_agent"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        let registrations = vec![
            ToolRegistration::new(tools::AGENT, CapabilityLevel::Basic, false, ToolRegistry::agent_executor)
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
            ToolRegistration::new("matrix", CapabilityLevel::Basic, false, ToolRegistry::matrix_executor)
                .with_description(vtcode_utility_tool_specs::MATRIX_DESCRIPTION)
                .with_parameter_schema(vtcode_utility_tool_specs::matrix_parameters()),
            ToolRegistration::new(
                tools::ASK_SESSION,
                CapabilityLevel::Basic,
                false,
                ToolRegistry::ask_session_executor,
            )
            .with_description(ASK_SESSION_DESCRIPTION)
            .with_parameter_schema(ask_session_parameters()),
            ToolRegistration::new(
                tools::ANSWER_SESSION,
                CapabilityLevel::Basic,
                false,
                ToolRegistry::answer_session_executor,
            )
            .with_description(ANSWER_SESSION_DESCRIPTION)
            .with_parameter_schema(answer_session_parameters()),
            ToolRegistration::new(
                tools::LIST_SESSIONS,
                CapabilityLevel::Basic,
                false,
                ToolRegistry::list_sessions_executor,
            )
            .with_description(LIST_SESSIONS_DESCRIPTION)
            .with_parameter_schema(list_sessions_parameters()),
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Search Pack
// ===========================================================================

#[derive(Default)]
pub struct SearchPack;

#[async_trait::async_trait]
impl ToolPack for SearchPack {
    fn pack_id(&self) -> &'static str {
        "search"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        let registrations = vec![
            ToolRegistration::new(
                tools::CODE_SEARCH,
                CapabilityLevel::CodeSearch,
                false,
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
                false,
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
                false,
                ToolRegistry::search_tools_executor,
            )
            .with_description(SEARCH_TOOLS_DESCRIPTION)
            .with_parameter_schema(search_tools_parameters())
            .with_permission(ToolPolicy::Allow),
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Web Pack
// ===========================================================================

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

#[derive(Default)]
pub struct WebPack;

#[async_trait::async_trait]
impl ToolPack for WebPack {
    fn pack_id(&self) -> &'static str {
        "web"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        tool_config: &ToolConfigSnapshot,
    ) {
        let web_fetch = ConfiguredWebTool::new(WebFetchTool::from_config(&tool_config.web_fetch), tool_config);
        let web_fetch_for_factory = web_fetch.clone();
        let web_fetch_factory = native_cgp_tool_factory(move || web_fetch_for_factory.clone());

        let web_search =
            ConfiguredWebTool::new(WebSearchTool::with_config(tool_config.web_search.clone()), tool_config);
        let web_search_for_factory = web_search.clone();
        let web_search_factory = native_cgp_tool_factory(move || web_search_for_factory.clone());

        let registrations = vec![
            ToolRegistration::from_tool_instance(tools::WEB_FETCH, CapabilityLevel::Basic, web_fetch)
                .with_native_cgp_factory(web_fetch_factory)
                .with_description(WEB_FETCH_DESCRIPTION)
                .with_parameter_schema(web_fetch_parameter_schema())
                .with_permission(ToolPolicy::Prompt)
                .with_aliases(["fetch_url", "web"]),
            ToolRegistration::from_tool_instance(tools::WEB_SEARCH, CapabilityLevel::Basic, web_search)
                .with_native_cgp_factory(web_search_factory)
                .with_description(WEB_SEARCH_DESCRIPTION)
                .with_parameter_schema(web_search_parameter_schema())
                .with_permission(ToolPolicy::Prompt)
                .with_aliases(["search_web", "websearch"]),
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Shell Pack
// ===========================================================================

#[derive(Default)]
pub struct ShellPack;

#[async_trait::async_trait]
impl ToolPack for ShellPack {
    fn pack_id(&self) -> &'static str {
        "shell"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        let registrations = vec![
            ToolRegistration::new(
                tools::EXEC_COMMAND,
                CapabilityLevel::Bash,
                false,
                ToolRegistry::exec_command_executor,
            )
            .with_description(EXEC_COMMAND_DESCRIPTION)
            .with_parameter_schema(exec_command_parameters())
            .with_permission(ToolPolicy::Allow),
            ToolRegistration::new(
                tools::EXEC_PTY_CMD,
                CapabilityLevel::Bash,
                false,
                ToolRegistry::run_pty_cmd_executor,
            )
            .with_description(
                "Execute a shell command attached to a PTY (pseudo-terminal) so interactive and TTY-aware programs behave as in a real terminal. Use this when the command needs a controlling terminal (e.g. pagers, prompts, curses UIs). Returns output, exit status, and a reusable session id when the command is still running.",
            )
            .with_parameter_schema(exec_command_parameters())
            .with_permission(ToolPolicy::Allow)
            .with_llm_visibility(false),
            ToolRegistration::new(
                tools::WRITE_STDIN,
                CapabilityLevel::Bash,
                false,
                ToolRegistry::write_stdin_executor,
            )
            .with_description(WRITE_STDIN_DESCRIPTION)
            .with_parameter_schema(write_stdin_parameters())
            .with_permission(ToolPolicy::Allow),
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Internal PTY Pack
// ===========================================================================

#[derive(Default)]
pub struct InternalPtyPack;

#[async_trait::async_trait]
impl ToolPack for InternalPtyPack {
    fn pack_id(&self) -> &'static str {
        "internal_pty"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        let registrations = vec![
            ToolRegistration::new(tools::READ_FILE, CapabilityLevel::CodeSearch, false, ToolRegistry::read_file_executor)
                .with_description(
                    "Read file contents with chunked ranges or indentation-aware block selection. Exposed as a first-class browse tool for the harness surface.",
                )
                .with_permission(ToolPolicy::Allow)
                .with_llm_visibility(false),
            ToolRegistration::new(tools::LIST_FILES, CapabilityLevel::CodeSearch, false, ToolRegistry::list_files_executor)
                .with_description(
                    "List files and directories with pagination. Exposed as a first-class browse tool for the harness surface.",
                )
                .with_parameter_schema(list_files_parameters())
                .with_permission(ToolPolicy::Allow)
                .with_llm_visibility(false),
            ToolRegistration::new(tools::WRITE_FILE, CapabilityLevel::Editing, false, ToolRegistry::write_file_executor)
                .with_description("Write or overwrite a file with new content. Internal file helper.")
                .with_llm_visibility(false),
            ToolRegistration::new(tools::EDIT_FILE, CapabilityLevel::Editing, false, ToolRegistry::edit_file_executor)
                .with_description("Apply a surgical text replacement in a file. Internal file helper.")
                .with_llm_visibility(false),
            ToolRegistration::new(tools::RUN_PTY_CMD, CapabilityLevel::Bash, false, ToolRegistry::run_pty_cmd_executor)
                .with_description("Run a one-shot PTY command. Internal execution helper.")
                .with_llm_visibility(false),
            ToolRegistration::new(tools::SEND_PTY_INPUT, CapabilityLevel::Bash, false, ToolRegistry::send_pty_input_executor)
                .with_description("Send stdin to an active PTY session. Internal execution helper.")
                .with_llm_visibility(false),
            ToolRegistration::new(
                tools::READ_PTY_SESSION,
                CapabilityLevel::Bash,
                false,
                ToolRegistry::read_pty_session_executor,
            )
            .with_description("Read buffered output from a PTY session. Internal execution helper.")
            .with_llm_visibility(false),
            ToolRegistration::new(
                tools::CREATE_PTY_SESSION,
                CapabilityLevel::Bash,
                false,
                ToolRegistry::create_pty_session_executor,
            )
            .with_description("Create an interactive PTY session. Internal execution helper.")
            .with_llm_visibility(false),
            ToolRegistration::new(
                tools::LIST_PTY_SESSIONS,
                CapabilityLevel::Bash,
                false,
                ToolRegistry::list_pty_sessions_executor,
            )
            .with_description("List all active PTY sessions. Internal execution helper.")
            .with_llm_visibility(false),
            ToolRegistration::new(
                tools::CLOSE_PTY_SESSION,
                CapabilityLevel::Bash,
                false,
                ToolRegistry::close_pty_session_executor,
            )
            .with_description("Close a PTY session by ID. Internal execution helper.")
            .with_llm_visibility(false),
            ToolRegistration::new(tools::GET_ERRORS, CapabilityLevel::CodeSearch, false, ToolRegistry::get_errors_executor)
                .with_description(
                    "Retrieve compilation/lint errors from the most recent run. Internal — used by the harness surface.",
                )
                .with_llm_visibility(false),
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Editing Pack
// ===========================================================================

#[derive(Default)]
pub struct EditingPack;

#[async_trait::async_trait]
impl ToolPack for EditingPack {
    fn pack_id(&self) -> &'static str {
        "editing"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        let registrations = vec![
            ToolRegistration::new(
                tools::APPLY_PATCH,
                CapabilityLevel::Editing,
                false,
                ToolRegistry::apply_patch_executor,
            )
            .with_description(crate::tools::apply_patch::with_semantic_anchor_guidance(
                crate::tools::apply_patch::APPLY_PATCH_TOOL_DESCRIPTION,
            ))
            .with_parameter_schema(apply_patch_parameters())
            .with_permission(ToolPolicy::Prompt),
        ];
        batch_register(inventory, registrations);
    }
}

// ===========================================================================
// Pack factory functions (collected via linkme)
// ===========================================================================

#[distributed_slice(BUILTIN_PACKS)]
fn hitl_pack() -> Box<dyn ToolPack> {
    Box::new(HitlPack)
}

#[distributed_slice(BUILTIN_PACKS)]
fn planning_pack() -> Box<dyn ToolPack> {
    Box::new(PlanningPack)
}

#[distributed_slice(BUILTIN_PACKS)]
fn multi_agent_pack() -> Box<dyn ToolPack> {
    Box::new(MultiAgentPack)
}

#[distributed_slice(BUILTIN_PACKS)]
fn search_pack() -> Box<dyn ToolPack> {
    Box::new(SearchPack)
}

#[distributed_slice(BUILTIN_PACKS)]
fn web_pack() -> Box<dyn ToolPack> {
    Box::new(WebPack)
}

#[distributed_slice(BUILTIN_PACKS)]
fn shell_pack() -> Box<dyn ToolPack> {
    Box::new(ShellPack)
}

#[distributed_slice(BUILTIN_PACKS)]
fn internal_pty_pack() -> Box<dyn ToolPack> {
    Box::new(InternalPtyPack)
}

#[distributed_slice(BUILTIN_PACKS)]
fn editing_pack() -> Box<dyn ToolPack> {
    Box::new(EditingPack)
}

// ===========================================================================
// Computer Use Pack
// ===========================================================================

#[derive(Default)]
pub struct ComputerUsePack;

#[async_trait::async_trait]
impl ToolPack for ComputerUsePack {
    fn pack_id(&self) -> &'static str {
        "computer_use"
    }

    async fn register(
        &self,
        inventory: &ToolInventory,
        _plan_state: &PlanningWorkflowState,
        _tool_config: &ToolConfigSnapshot,
    ) {
        // Prompt (the default) is set explicitly: computer control must
        // never silently become an auto-approved tool. The turn loop
        // intercepts the call and runs the dispatcher; the registered
        // executor below only fires if that interception is bypassed.
        let registrations = vec![
            ToolRegistration::new(
                tools::COMPUTER_USE,
                CapabilityLevel::CodeSearch,
                false,
                ToolRegistry::computer_use_executor,
            )
            .with_description(COMPUTER_USE_DESCRIPTION)
            .with_parameter_schema(computer_use_parameters())
            .with_permission(ToolPolicy::Prompt),
        ];
        batch_register(inventory, registrations);
    }
}

#[distributed_slice(BUILTIN_PACKS)]
fn computer_use_pack() -> Box<dyn ToolPack> {
    Box::new(ComputerUsePack)
}
