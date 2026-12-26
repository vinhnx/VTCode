//! Agent runner for executing individual agent instances

use crate::config::VTCodeConfig;
use crate::config::constants::tools;
use crate::config::models::{ModelId, Provider};
use crate::config::types::{ReasoningEffortLevel, VerbosityLevel};
use crate::core::agent::events::EventSink;
use crate::core::agent::features::FeatureSet;
use crate::core::agent::session_config::ResolvedSessionConfig;
use crate::core::agent::steering::SteeringMessage;
use crate::core::threads::{ThreadBootstrap, ThreadRuntimeHandle, build_thread_archive_metadata};
use std::path::Path;

/// Settings for the agent runner
#[derive(Clone, Default)]
pub struct RunnerSettings {
    /// Reasoning effort level for the agent
    pub reasoning_effort: Option<ReasoningEffortLevel>,
    /// Verbosity level for output text
    pub verbosity: Option<VerbosityLevel>,
}

use crate::core::agent::types::AgentType;
use crate::core::loop_detector::LoopDetector;
use crate::exec::events::ThreadEvent;
use crate::llm::AnyClient;
use crate::llm::client::ProviderClientAdapter;
use crate::llm::factory::{ProviderConfig, create_provider_with_config, infer_provider_from_model};
use crate::llm::provider as uni_provider;
use crate::primary_agent::ActivePrimaryAgent;
use crate::prompts::PromptContext;
use crate::tools::ToolRegistry;

use anyhow::{Context, Result, anyhow};
use parking_lot::{Mutex, RwLock};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use tracing::{info, warn};

mod completion;
mod config_helpers;
mod constants;
mod continuation;
mod contract_render;
mod escalation;
mod evaluator_types;
mod execute;
mod execute_checks;
mod execute_helpers;
mod headless_planning;
mod helpers;
mod orchestration;
mod output;
mod planner_helpers;
mod planner_types;
pub mod prompt_alignment;
mod replan_helpers;
mod retry;
mod runtime_prompt;
mod summarize;
mod summary;
mod task_setup;
mod telemetry;
mod tool_access;
mod tool_args;
mod tool_dispatch_common;
mod tool_exec;
mod tool_execution_guard;
mod tool_rejection;
mod tool_types;
mod types;
mod validation;
mod verification;
mod workspace_detection;
mod workspace_overview;

/// Attach an eagerly initialized MCP client to the runner's tool registry.
///
/// Exec and other non-interactive runner sessions do not drive the async MCP
/// manager, so MCP tools would otherwise remain invisible for the whole run.
async fn attach_mcp_client(
    tool_registry: &ToolRegistry,
    session_config: &ResolvedSessionConfig,
    workspace: &Path,
) -> Result<()> {
    let config = session_config.effective();
    let sandbox_context = if config.sandbox.enabled
        && !matches!(config.sandbox.default_policy, vtcode_config::SandboxPolicy::DangerFullAccess)
    {
        let policy = crate::tools::registry::sandbox_policy_from_runtime_config(&config.sandbox, workspace)?;
        Some(crate::mcp::McpSandboxContext::new(policy, workspace))
    } else {
        None
    };

    let mut client = crate::mcp::McpClient::with_sandbox_context(config.mcp.clone(), sandbox_context);
    let startup_timeout = std::time::Duration::from_secs(config.mcp.startup_timeout_seconds.unwrap_or(30));
    let result = tokio::time::timeout(startup_timeout, client.initialize()).await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return Err(err).context("MCP client initialization failed"),
        Err(_) => anyhow::bail!("MCP client initialization timed out after {} seconds", startup_timeout.as_secs()),
    }

    let client = Arc::new(client);
    tool_registry.set_mcp_client(client).await;
    if let Err(err) = tool_registry.refresh_mcp_tools().await {
        warn!("Failed to refresh MCP tools after attach: {err:#}");
    }
    info!("MCP client attached to runner tool registry");
    Ok(())
}

#[cfg(test)]
mod tests;

type ToolArgTransform = Arc<dyn Fn(&str, serde_json::Value) -> serde_json::Value + Send + Sync>;

/// Individual agent runner for executing specialized agent tasks
pub struct AgentRunner {
    /// Agent type and configuration
    agent_type: AgentType,
    /// LLM client for this agent
    client: AnyClient,
    /// Unified provider client (OpenAI/Anthropic/Gemini) for tool-calling
    provider_client: Box<dyn uni_provider::LLMProvider>,
    /// Tool registry with restricted access
    tool_registry: ToolRegistry,
    /// System prompt content
    system_prompt: String,
    /// Token-budget report for `system_prompt`, computed at session
    /// construction time (or recomputed by `set_system_prompt`). Reused by
    /// `compose_task_system_prompt` for non-simple tasks so the budget
    /// warning and preflight check stay accurate without recomposing the
    /// prompt on every turn.
    system_prompt_report: crate::prompts::system::SystemPromptReport,
    /// Session information
    session_id: String,
    /// Trajectory logger for per-request token-budget records. The headless
    /// runner emits the same `token_budget_breakdown` rows as the
    /// interactive loop so exec runs stay measurable.
    traj: crate::core::trajectory::TrajectoryLogger,
    /// Initial archived history used to seed the first task on this runner.
    bootstrap_messages: Vec<crate::llm::provider::Message>,
    /// Workspace path
    _workspace: PathBuf,
    /// Frozen session-scoped configuration snapshot
    session_config: Arc<ResolvedSessionConfig>,
    /// Tool catalogue configuration used for this runner's model surface.
    session_tools_config: crate::tools::handlers::SessionToolsConfig,
    /// Model identifier
    model: String,
    /// API key (for provider client construction in future flows)
    _api_key: String,
    /// Reasoning effort level for models that support it
    reasoning_effort: Option<ReasoningEffortLevel>,
    /// Verbosity level for output text
    verbosity: Option<VerbosityLevel>,
    /// Suppress stdout output when emitting structured events
    quiet: bool,
    /// Optional sink for streaming structured events
    event_sink: Option<EventSink>,
    /// Shared thread runtime state for history/event ownership
    thread_handle: ThreadRuntimeHandle,
    /// Maximum number of autonomous turns before halting
    max_turns: usize,
    /// Loop detector to prevent infinite exploration
    loop_detector: Mutex<LoopDetector>,
    /// Cached shell policy patterns to avoid recompilation

    /// Receiver for steering messages (e.g., stop, pause)
    steering_receiver: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<SteeringMessage>>>,
    /// Follow-ups admitted during the last run that never reached history.
    undelivered_follow_ups: Mutex<Vec<String>>,
    /// Publish history at turn and tool-call boundaries, not only at the end
    /// of a run. Off by default: each publish copies the whole history, and
    /// only owners that read the thread mid-run (subagent checkpoints) need it.
    publish_live_history: std::sync::atomic::AtomicBool,
    /// Optional restricted tool definitions used instead of the default registry projection.
    tool_definitions_override: RwLock<Option<Vec<uni_provider::ToolDefinition>>>,
    /// Optional argument transformer applied before tool validation/execution.
    tool_arg_transform: Option<ToolArgTransform>,
    local_tools_only: bool,
    /// Active primary-agent policy to intersect with runner tools.
    active_primary_agent: Option<ActivePrimaryAgent>,
}

/// Register baseline skill tools on the bare runner path: embedders that
/// construct `AgentRunner` directly (eval, subagents) otherwise get the
/// skills catalog in the prompt but no `list_skills`/`load_skill` tools to
/// act on it. The unified interactive runloop builds its own registry and
/// hydration (richer runtime: catalog notifier over its tool catalog); this
/// baseline carries a real fork executor so `context: fork` skills keep
/// child isolation and tool restrictions here too. Exposure still goes
/// through profile/permission shaping.
#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
async fn register_baseline_skill_tools(
    tool_registry: &ToolRegistry,
    workspace: &Path,
    model: &ModelId,
    api_key: String,
    vt_cfg: Option<VTCodeConfig>,
    tool_documentation_mode: crate::config::ToolDocumentationMode,
    tool_profile: crate::config::ToolProfile,
    deferred_tool_policy: &crate::tools::handlers::DeferredToolPolicy,
    anthropic_native_memory_enabled: bool,
) -> Result<()> {
    let runtime = crate::tools::skills::SkillToolSessionRuntime::new(
        Arc::new(tool_registry.clone()),
        None,
        tool_documentation_mode,
        crate::tools::handlers::ToolModelCapabilities::for_model_name(&model.as_str()),
        None,
    )
    .with_fork_executor(Arc::new(crate::skills::executor::ChildAgentSkillExecutor::new(
        Arc::new(tool_registry.clone()),
        crate::skills::executor::ForkSkillRuntimeConfig {
            workspace: workspace.to_path_buf(),
            model: model.as_str().to_string(),
            api_key,
            vt_cfg,
        },
    )))
    .with_tool_profile(tool_profile)
    .with_deferred_tool_policy(deferred_tool_policy.clone())
    .with_anthropic_native_memory_enabled(anthropic_native_memory_enabled);
    crate::tools::skills::register_skill_tools_on_registry(tool_registry, workspace.to_path_buf(), None, runtime)
        .await
        .context("Failed to register baseline skill tools")
}

impl AgentRunner {
    /// Get the selected model for the current turn.
    fn get_selected_model(&self) -> String {
        self.model.clone()
    }

    fn runner_println(&self, args: std::fmt::Arguments) {
        if !self.quiet {
            println!("{}", vtcode_commons::sanitizer::redact_secrets(args.to_string()));
        }
    }

    /// Create a new agent runner.
    pub async fn new(
        agent_type: AgentType,
        model: ModelId,
        api_key: String,
        workspace: PathBuf,
        session_id: String,
        settings: RunnerSettings,
        steering_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<SteeringMessage>>,
    ) -> Result<Self> {
        Box::pin(Self::new_internal(
            agent_type,
            model,
            api_key,
            workspace,
            session_id,
            settings,
            steering_receiver,
            ThreadBootstrap::new(None),
            None,
        ))
        .await
    }

    /// Create an agent runner with prebuilt thread bootstrap and config.
    #[allow(
        clippy::too_many_arguments,
        reason = "Intentional compatibility, platform, or test-only suppression."
    )]
    pub async fn new_with_bootstrap(
        agent_type: AgentType,
        model: ModelId,
        api_key: String,
        workspace: PathBuf,
        session_id: String,
        settings: RunnerSettings,
        steering_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<SteeringMessage>>,
        bootstrap: ThreadBootstrap,
        vt_cfg: Option<VTCodeConfig>,
    ) -> Result<Self> {
        Box::pin(Self::new_internal(
            agent_type,
            model,
            api_key,
            workspace,
            session_id,
            settings,
            steering_receiver,
            bootstrap,
            vt_cfg,
        ))
        .await
    }

    async fn new_internal(
        agent_type: AgentType,
        model: ModelId,
        api_key: String,
        workspace: PathBuf,
        session_id: String,
        settings: RunnerSettings,
        steering_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<SteeringMessage>>,
        bootstrap: ThreadBootstrap,
        vt_cfg: Option<VTCodeConfig>,
    ) -> Result<Self> {
        // Load configuration once to seed system prompt and runtime policies
        let session_config = if let Some(vt_cfg) = vt_cfg {
            ResolvedSessionConfig::from_config(vt_cfg)
        } else {
            match ResolvedSessionConfig::load_from_workspace(&workspace) {
                Ok(session_config) => session_config,
                Err(err) => {
                    warn!("Failed to load vtcode configuration for system prompt composition: {err:#}");
                    ResolvedSessionConfig::from_config(VTCodeConfig::default())
                }
            }
        };
        let session_config = Arc::new(session_config);
        let provider_name = {
            let configured = session_config.effective().agent.provider.trim();
            if configured.is_empty() {
                infer_provider_from_model(&model.as_str())
                    .map(|provider| provider.to_string())
                    .ok_or_else(|| anyhow!("Failed to determine provider for model {model}"))?
            } else {
                configured.to_lowercase()
            }
        };
        let provider_config = ProviderConfig {
            api_key: Some(api_key.clone()),
            copilot_auth: Some(session_config.effective().auth.copilot.clone()),
            base_url: None,
            model: Some(model.to_string()),
            prompt_cache: Some(session_config.effective().prompt_cache.clone()),
            timeouts: None,
            openai: Some(session_config.effective().provider.openai.clone()),
            anthropic: Some(session_config.effective().provider.anthropic.clone()),
            openrouter: Some(session_config.effective().provider.openrouter.clone()),
            model_behavior: Some(session_config.effective().model.clone()),
            workspace_root: Some(workspace.clone()),
        };

        let client: AnyClient = Box::new(ProviderClientAdapter::new(
            create_provider_with_config(&provider_name, provider_config.clone())
                .with_context(|| "Failed to create client provider")?,
            model.to_string(),
        ));
        let provider_client = create_provider_with_config(&provider_name, provider_config)
            .with_context(|| "Failed to create provider client")?;
        if std::env::var_os("VTCODE_DEBUG_PROVIDER").is_some() {
            eprintln!(
                "vtcode-debug: runner provider={} client_provider={} model={}",
                provider_name,
                provider_client.name(),
                model
            );
        }
        let max_repeated_tool_calls = session_config.effective().tools.max_repeated_tool_calls.max(1);
        let deferred_tool_policy = crate::tools::handlers::deferred_tool_policy_for_runtime(
            crate::llm::factory::infer_provider(Some(&session_config.effective().agent.provider), &model.as_str()),
            provider_client.supports_responses_compaction(&model.as_str()),
            Some(session_config.effective()),
        );
        let anthropic_native_memory_enabled = crate::tools::handlers::anthropic_native_memory_enabled_for_runtime(
            Provider::from_str(provider_client.name()).ok(),
            &model.as_str(),
            Some(session_config.effective()),
        );
        let tool_registry = ToolRegistry::new(workspace.clone()).await;
        // `max_parallel_tool_calls` already bounds local reads, so the default
        // burst limit only delays them. A limit the operator set covers them too.
        tool_registry
            .safety_gateway()
            .set_local_read_pacing(crate::tools::rate_limit_config::tool_calls_per_second_from_env().is_some());
        tool_registry.set_inspection_mode(session_config.effective().agent.harness.inspection.mode);
        tool_registry.set_harness_session(session_id.clone());
        tool_registry.set_matrix_coordinator(
            session_config.effective().default_primary_agent
                == crate::constants::defaults::COORDINATOR_PRIMARY_AGENT_NAME,
        );
        tool_registry.set_agent_type(agent_type.to_string());
        tool_registry.initialize_async().await?;
        if let Err(err) = tool_registry
            .apply_session_runtime_config(
                &session_config.effective().commands,
                &session_config.effective().permissions,
                &session_config.effective().sandbox,
                &session_config.effective().timeouts,
                &session_config.effective().tools,
            )
            .await
        {
            warn!("Failed to apply tool policies from config: {}", err);
        }
        if session_config.effective().mcp.enabled {
            if let Err(err) = crate::mcp::validate_mcp_config(&session_config.effective().mcp) {
                warn!("MCP configuration validation error: {err}");
            }
            if let Err(err) = attach_mcp_client(&tool_registry, &session_config, &workspace).await {
                warn!("Failed to attach MCP client: {err:#}");
            }
        }
        if session_config.effective().context.dynamic.enabled
            && let Err(err) =
                crate::context::initialize_dynamic_context(&workspace, &session_config.effective().context.dynamic)
                    .await
        {
            warn!("Failed to initialize dynamic context directories: {}", err);
        }
        register_baseline_skill_tools(
            &tool_registry,
            &workspace,
            &model,
            api_key.clone(),
            Some(session_config.effective().clone()),
            session_config.effective().agent.tool_documentation_mode,
            session_config.effective().tools.profile,
            &deferred_tool_policy,
            anthropic_native_memory_enabled,
        )
        .await?;
        let session_tools_config = crate::tools::handlers::SessionToolsConfig {
            surface: crate::tools::handlers::SessionSurface::AgentRunner,
            capability_level: crate::config::types::CapabilityLevel::CodeSearch,
            documentation_mode: session_config.effective().agent.tool_documentation_mode,
            planning_active: tool_registry.is_planning_active(),
            request_user_input_enabled: false,
            model_capabilities: crate::tools::handlers::ToolModelCapabilities::for_model_name(&model.as_str()),
            deferred_tool_policy,
            anthropic_native_memory_enabled,
            tool_profile: session_config.effective().tools.profile,
            computer_use_enabled: false,
        };
        let available_tools = tool_registry
            .model_tools(session_tools_config.clone())
            .await
            .into_iter()
            .map(|tool| tool.function_name().to_string())
            .collect::<Vec<_>>();
        let mut prompt_context = PromptContext::from_workspace_tools(&workspace, available_tools);
        prompt_context.set_current_directory(workspace.clone());
        prompt_context.load_available_skills_async().await;
        let (system_prompt, system_prompt_report) = helpers::compose_system_prompt_with_appendix(
            workspace.as_path(),
            session_config.effective(),
            &prompt_context,
        )
        .await?;
        let mut loop_detector = LoopDetector::with_max_repeated_calls(max_repeated_tool_calls);
        loop_detector.enable_read_pause();
        let bootstrap_messages = bootstrap.messages.clone();
        let mut bootstrap = bootstrap;
        if bootstrap.metadata.is_none() {
            bootstrap.metadata = Some(build_thread_archive_metadata(
                workspace.as_path(),
                &model.as_str(),
                &session_config.effective().agent.provider,
                &session_config.effective().agent.theme,
                settings
                    .reasoning_effort
                    .unwrap_or(session_config.effective().agent.reasoning_effort)
                    .as_str(),
            ));
        }
        let thread_handle =
            crate::core::threads::ThreadManager::new().start_thread_with_identifier(session_id.clone(), bootstrap);
        let max_turns = session_config.effective().automation.full_auto.max_turns.max(1);
        // Root runners attach a subagent controller whenever subagents are
        // enabled, mirroring TUI session hydration's root-thread rule, so
        // headless runs can delegate like interactive ones. A coordinator
        // default needs the controller for `matrix` even with subagents
        // disabled, as it always has. Child runners
        // (subagent/matrix-worker/skill-fork agent types) skip this: the
        // child loop attaches its own depth-scoped controller instead.
        // Like hydration, a controller failure (e.g. a malformed custom
        // agent file) disables delegation only; it must not abort the run.
        let effective_cfg = session_config.effective();
        if (effective_cfg.subagents.enabled
            || effective_cfg.default_primary_agent == crate::constants::defaults::COORDINATOR_PRIMARY_AGENT_NAME)
            && matches!(agent_type, AgentType::Single | AgentType::Orchestrator)
        {
            let controller_result =
                Box::pin(crate::subagents::SubagentController::new(crate::subagents::SubagentControllerConfig {
                    workspace_root: workspace.clone(),
                    parent_session_id: session_id.clone(),
                    parent_model: model.to_string(),
                    parent_provider: provider_name,
                    parent_reasoning_effort: settings
                        .reasoning_effort
                        .unwrap_or(session_config.effective().agent.reasoning_effort),
                    api_key: api_key.clone(),
                    vt_cfg: session_config.effective().clone(),
                    depth: 0,
                    workspace_gated: session_config
                        .effective()
                        .workspace_lifecycle_hooks
                        .as_ref()
                        .is_some_and(|hooks| !hooks.is_empty()),
                    exec_sessions: tool_registry.exec_session_manager(),
                    pty_manager: tool_registry.pty_manager().clone(),
                    managed_background_runtime: false,
                }))
                .await;
            match controller_result {
                Ok(controller) => tool_registry.set_subagent_controller(Arc::new(controller)),
                Err(err) => tracing::warn!(
                    error = %err,
                    "Failed to initialize subagent controller; delegation disabled for this run"
                ),
            }
        }

        let traj = {
            let cfg = session_config.effective();
            if cfg.telemetry.trajectory_enabled && cfg.history.persistence == crate::config::HistoryPersistence::File {
                crate::core::trajectory::TrajectoryLogger::with_retention_async(
                    &workspace,
                    crate::core::trajectory::TrajectoryRetention {
                        max_files: cfg.telemetry.trajectory_max_files,
                        max_age_days: cfg.telemetry.trajectory_max_age_days,
                        max_total_size_bytes: cfg.telemetry.trajectory_max_size_mb.saturating_mul(1024 * 1024),
                    },
                )
                .await
            } else {
                crate::core::trajectory::TrajectoryLogger::disabled()
            }
        };

        Ok(Self {
            agent_type,
            client,
            provider_client,
            tool_registry,
            system_prompt,
            system_prompt_report,
            session_id,
            traj,
            bootstrap_messages,
            _workspace: workspace,
            session_config,
            session_tools_config,
            model: model.to_string(),
            _api_key: api_key,
            reasoning_effort: settings.reasoning_effort,
            verbosity: settings.verbosity,
            quiet: false,
            event_sink: None,
            thread_handle,
            max_turns,
            loop_detector: Mutex::new(loop_detector),
            steering_receiver: Mutex::new(steering_receiver),
            undelivered_follow_ups: Mutex::new(Vec::new()),
            publish_live_history: std::sync::atomic::AtomicBool::new(false),
            tool_definitions_override: RwLock::new(None),
            tool_arg_transform: None,
            local_tools_only: false,
            active_primary_agent: None,
        })
    }

    /// Enable or disable console output for this runner.
    pub fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
    }

    /// Configure the loop detector for subagent mode with tighter read-only
    /// budgets and earlier navigation streak intervention.
    pub fn set_subagent_mode(&self, is_subagent: bool) {
        self.loop_detector.lock().set_subagent_mode(is_subagent);
    }

    /// Offer the read-only child toolset. Such a child has no `exec_command`,
    /// so it needs the dedicated file-read tools, and its loop detector must
    /// not expect an edit or command between reads. Call this before building
    /// the child's tool definitions.
    pub fn set_read_only_child(&mut self) {
        self.session_tools_config.surface = crate::tools::handlers::SessionSurface::ReadOnlyChild;
        self.loop_detector.lock().set_read_only_agent();
    }

    /// Attach a subagent controller to this runner's tool registry so the
    /// subagent-lifecycle tools (`agent` and its aliases) become available to
    /// the model. Used to enable nested delegation: the attached controller
    /// carries the child-scoped depth so the depth check in `spawn_with_spec`
    /// still governs grandchild spawns.
    pub fn set_subagent_controller(&self, controller: Arc<crate::subagents::SubagentController>) {
        self.tool_registry.set_subagent_controller(controller);
    }

    /// Snapshot the runner-owned conversation messages for archive persistence.
    pub fn session_messages(&self) -> Vec<crate::llm::provider::Message> {
        self.thread_handle.messages()
    }

    /// Opt in to publishing history at turn and tool-call boundaries, for an
    /// owner that reads [`Self::thread_handle`] while the run is in progress.
    pub fn set_publish_live_history(&self, enabled: bool) {
        self.publish_live_history.store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    /// Publish in-run history to the thread handle when an owner opted in.
    /// Called at turn and tool-call boundaries; finalize always publishes
    /// the end of the run.
    pub(crate) fn publish_history(&self, messages: &[crate::llm::provider::Message]) {
        if self.publish_live_history.load(std::sync::atomic::Ordering::Relaxed) {
            self.thread_handle.replace_messages(messages.to_vec());
        }
    }

    /// Take back the steering receiver after a run so an embedding owner can
    /// drain steers that arrived after the final poll.
    pub fn take_steering_receiver(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<SteeringMessage>> {
        self.steering_receiver.lock().take()
    }

    /// Take follow-ups the last run admitted but never applied to history,
    /// oldest first, so the owner can redeliver them exactly once.
    pub fn take_undelivered_follow_ups(&self) -> Vec<String> {
        std::mem::take(&mut *self.undelivered_follow_ups.lock())
    }

    /// Clone the underlying thread handle so callers can capture snapshots.
    pub fn thread_handle(&self) -> ThreadRuntimeHandle {
        self.thread_handle.clone()
    }

    /// Workspace root this runner operates within.
    pub fn workspace(&self) -> &Path {
        &self._workspace
    }

    /// Enable read-only planning workflow for the underlying tool registry.
    pub fn enable_planning(&self) {
        self.tool_registry.enable_planning();
    }

    /// Waive completion-verification pending state for embedder runs that
    /// grade outcomes externally (see
    /// `ToolRegistry::waive_completion_verification`).
    pub fn disable_completion_verification(&self) {
        self.tool_registry.waive_completion_verification();
    }

    /// Attach a callback that will be invoked for each structured event as it is recorded.
    pub fn set_event_handler<F>(&mut self, handler: F)
    where
        F: FnMut(&ThreadEvent) + Send + 'static,
    {
        self.event_sink = Some(Arc::new(Mutex::new(Box::new(handler))));
    }

    /// Clone the underlying tool registry so embedders can register custom tools.
    pub fn tool_registry(&self) -> ToolRegistry {
        self.tool_registry.clone()
    }

    /// Override the tool definitions used for LLM requests instead of the default registry projection.
    pub fn set_tool_definitions_override(&mut self, definitions: Vec<uni_provider::ToolDefinition>) {
        *self.tool_definitions_override.write() = Some(definitions);
    }

    /// Set an argument transformer applied to tool calls before validation and execution.
    pub fn set_tool_arg_transform(&mut self, transform: ToolArgTransform) {
        self.tool_arg_transform = Some(transform);
    }

    /// Restrict skill child execution using live trusted registration metadata.
    pub fn restrict_to_local_tools(&mut self) {
        self.local_tools_only = true;
    }

    /// Apply active primary-agent tool and permission policy to this runner.
    pub fn set_active_primary_agent(&mut self, active_primary_agent: ActivePrimaryAgent) {
        self.tool_registry.set_matrix_coordinator(
            active_primary_agent.identity.name == crate::constants::defaults::COORDINATOR_PRIMARY_AGENT_NAME,
        );
        self.active_primary_agent = Some(active_primary_agent);
    }

    /// Enable full-auto execution with the provided allow-list.
    pub async fn enable_full_auto(&mut self, allowed_tools: &[String]) {
        let mut permission_catalog_config = self.session_tools_config.clone();
        permission_catalog_config.planning_active =
            allowed_tools.iter().any(|tool_name| tool_name == tools::CODE_SEARCH);
        self.tool_registry
            .enable_full_auto_permission_for_session(allowed_tools, permission_catalog_config)
            .await;
    }

    /// Set up a strict review-only run bounded by the configured allow-list.
    ///
    /// Review needs `exec_command` to read a diff, so the tool is offered and
    /// every call is limited to inspection. The two belong together: nothing
    /// else may admit `exec_command` to a review.
    pub async fn enable_review(&mut self, allowed_tools: &[String]) {
        self.tool_registry.restrict_commands_to_inspection();
        let allowed_tools = self.review_tool_allowlist(allowed_tools).await;
        self.enable_full_auto(&allowed_tools).await;
    }

    /// Restrict an allow-list to tools suitable for strict review-only runs.
    async fn review_tool_allowlist(&self, allowed_tools: &[String]) -> Vec<String> {
        let review_candidates = if allowed_tools.iter().any(|tool| tool.trim() == tools::WILDCARD_ALL) {
            let mut candidates = self.tool_registry.available_tools().await;
            if !candidates.iter().any(|tool| tool == tools::CODE_SEARCH) {
                candidates.push(tools::CODE_SEARCH.to_string());
            }
            candidates
        } else {
            allowed_tools.to_vec()
        };

        review_candidates
            .iter()
            .filter(|tool_name| {
                !matches!(tool_name.as_str(), tools::REQUEST_USER_INPUT | tools::TASK_TRACKER | tools::START_PLANNING)
                    && (tool_name.as_str() == tools::EXEC_COMMAND || !self.tool_registry.is_mutating_tool(tool_name))
            })
            .cloned()
            .collect()
    }

    fn features(&self) -> FeatureSet {
        self.session_config.features().clone()
    }
}
