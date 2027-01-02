use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hashbrown::HashMap;
use serde_json::Value;
use tokio::sync::{Notify, RwLock};
use vtcode_config::core::PromptCachingConfig;
use vtcode_core::acp::ToolPermissionCache;
use vtcode_core::config::types::{AgentConfig, ModelSelectionSource, ReasoningEffortLevel, UiSurfacePreference};
use vtcode_core::core::agent::runtime::AgentRuntime;
use vtcode_core::core::agent::session::AgentSessionState;
use vtcode_core::core::agent::steering::SteeringMessage;
use vtcode_core::core::trajectory::TrajectoryLogger;
use vtcode_core::llm::provider::{self as uni, ToolDefinition};
use vtcode_core::primary_agent::ActivePrimaryAgentState;
use vtcode_core::tools::circuit_breaker::CircuitBreaker;
use vtcode_core::tools::health::ToolHealthTracker;
use vtcode_core::tools::rate_limiter::RateLimiter;
use vtcode_core::tools::{ApprovalRecorder, ToolResultCache};
use vtcode_ui::tui::app::{InlineHandle, InlineSession};

use crate::agent::runloop::mcp_events::McpPanelState;
use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::run_loop_context::{
    CrossTurnTracker, HarnessTurnState, RecoveryMode, TurnId, TurnRunId,
};
use crate::agent::runloop::unified::session_settings::shared_settings_snapshot;
use crate::agent::runloop::unified::session_setup::ToolExecutionContext;
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::status_line::InputStatusState;
use crate::agent::runloop::unified::tool_catalog::ToolCatalogState;
use crate::agent::runloop::unified::tool_pipeline::validation::unpaced;
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::context::TurnContext;
use crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker;

#[derive(Clone)]
struct NoopProvider;

#[async_trait::async_trait]
impl uni::LLMProvider for NoopProvider {
    fn name(&self) -> &str {
        "openai"
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    async fn generate(&self, _request: uni::LLMRequest) -> Result<uni::LLMResponse, uni::LLMError> {
        Ok(uni::LLMResponse {
            content: Some(String::new()),
            model: "noop-model".to_string(),
            finish_reason: uni::FinishReason::Stop,
            ..Default::default()
        })
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["noop-model".to_string()]
    }

    // The stub masquerades as the OpenAI provider, whose routes accept the
    // standard effort levels; without this the mapper cannot pass a configured
    // effort through.
    fn supports_reasoning_effort(&self, _model: &str) -> bool {
        true
    }

    fn supported_reasoning_efforts(&self, _model: &str) -> &'static [&'static str] {
        &["low", "medium", "high", "xhigh", "max"]
    }

    fn validate_request(&self, _request: &uni::LLMRequest) -> Result<(), uni::LLMError> {
        Ok(())
    }
}

fn create_headless_session()
-> (InlineSession, tokio::sync::mpsc::UnboundedReceiver<vtcode_tui_runtime::ui::InlineCommand>) {
    let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel();
    let (_event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
    (
        InlineSession {
            handle: InlineHandle::new_for_tests(command_tx),
            events: event_rx,
            worker: None,
        },
        command_rx,
    )
}

/// Give a test session the outer state a real loop would own.
fn leak<T>(value: T) -> &'static mut T {
    Box::leak(Box::new(value))
}

/// A whole session in a temporary workspace, without a terminal.
async fn test_session(
    workspace: std::path::PathBuf,
) -> (Box<Session<'static>>, tokio::sync::mpsc::UnboundedReceiver<vtcode_tui_runtime::ui::InlineCommand>) {
    let tool_registry = vtcode_core::tools::ToolRegistry::new(workspace.clone()).await;
    let loaded_skills = Arc::new(RwLock::new(HashMap::new()));
    let (mut session, command_receiver) = create_headless_session();
    session.set_skip_confirmations(true);
    let handle = session.clone_inline_handle();
    let safety_validator = unpaced(Arc::default());
    safety_validator.start_turn();
    let config = AgentConfig {
        model: "noop-model".to_string(),
        api_key: "test-key".to_string(),
        provider: "openai".to_string(),
        api_key_env: "OPENAI_API_KEY".to_string(),
        workspace: workspace.clone(),
        verbose: false,
        quiet: false,
        theme: "default".to_string(),
        reasoning_effort: ReasoningEffortLevel::Medium,
        ui_surface: UiSurfacePreference::Inline,
        prompt_cache: PromptCachingConfig::default(),
        model_source: ModelSelectionSource::WorkspaceConfig,
        custom_api_keys: BTreeMap::new(),
        checkpointing_enabled: false,
        checkpointing_storage_dir: None,
        checkpointing_max_snapshots: 10,
        checkpointing_max_age_days: None,
        max_conversation_turns: 16,
        model_behavior: None,
    };
    let (webmcp_prompt_sender, webmcp_prompt_receiver) = crate::agent::runloop::unified::webmcp::prompt_channel();
    let session = Box::new(Session {
        _task_guards: Vec::new(),
        _cancel_guard: tokio_util::sync::CancellationToken::new().drop_guard(),
        turn_id: "turn-test".to_string(),
        cross_turn_tracker: CrossTurnTracker::new(),
        approved_plan_execution_turn: false,
        pending_approved_plan_execution_input: false,
        pending_goal_continuation: None,
        last_approved_plan_summary_status: None,
        last_turn_result: None,
        last_turn_response_was_fallback: false,
        last_turn_diagnostics: None,
        resumed_config: None,
        next_checkpoint_turn: 1,
        session_end_reason: vtcode_core::hooks::SessionEndReason::Completed,
        queue: Default::default(),
        input_status_state: InputStatusState::default(),
        model_picker_state: None,
        palette_state: None,
        dismissed_memory_cleanup_fingerprint: None,
        ctrl_c_notice_displayed: false,
        inline_prompt_cost_notice_shown: false,
        default_placeholder: None,
        follow_up_placeholder: None,
        background_completion_receiver: None,
        exec_completion_receiver: None,
        exec_completion_notify: None,
        pending_background_completions: Default::default(),
        pending_matrix_note: None,
        pending_monitor_note: None,
        displayed_matrix_revision: None,
        webmcp_prompt_sender,
        webmcp_prompt_receiver: Some(webmcp_prompt_receiver),
        webmcp_bridge: None,
        startup_update_notice_rx: None,
        startup_update_requested_restart: false,
        editor_open_dispatcher: Default::default(),
        settings_receiver: tokio::sync::mpsc::unbounded_channel().1,
        plan_session: Default::default(),
        goal_tracker: Arc::new(tokio::sync::Mutex::new(vtcode_memory::GoalTracker::new(workspace.join("session-1")))),
        linked_directories: Vec::new(),
        agent_touched_paths: Default::default(),
        session_stats: SessionStats::default(),
        execution: ToolExecutionContext {
            tool_result_cache: Arc::new(RwLock::new(ToolResultCache::new(8))),
            tool_permission_cache: Arc::new(RwLock::new(ToolPermissionCache::new())),
            permissions_state: Arc::new(RwLock::new(vtcode_core::config::PermissionsConfig::default())),
            approval_recorder: Arc::new(ApprovalRecorder::new(workspace.clone())),
            safety_validator,
            circuit_breaker: Arc::new(CircuitBreaker::default()),
            tool_health_tracker: Arc::new(ToolHealthTracker::new(3)),
            rate_limiter: Arc::new(RateLimiter::default()),
        },
        runtime: AgentRuntime::new(AgentSessionState::new(16, 0), None, None),
        error_recovery: Arc::new(RwLock::new(Default::default())),
        traj: TrajectoryLogger::disabled(),
        active_primary_agent: ActivePrimaryAgentState::default(),
        loaded_skills: loaded_skills.clone(),
        mcp_panel_state: McpPanelState::default(),
        mcp_catalog_initialized: false,
        last_known_mcp_tools: Vec::new(),
        pending_mcp_refresh: false,
        last_mcp_refresh: std::time::Instant::now(),
        async_mcp_manager: None,
        tool_catalog: Arc::new(ToolCatalogState::new()),
        tools: Arc::new(RwLock::new(Vec::new())),
        tool_registry,
        provider_client: Box::new(NoopProvider),
        session_bootstrap: Default::default(),
        context_manager: ContextManager::new("You are VT Code.".to_string(), (), loaded_skills, None),
        lifecycle_hooks: None,
        session_archive: None,
        checkpoint_manager: None,
        input_activity_counter: Default::default(),
        settings_snapshot: shared_settings_snapshot("openai", "noop-model", ReasoningEffortLevel::Medium, None),
        ctrl_c_notify: Arc::new(Notify::new()),
        ctrl_c_state: Arc::new(CtrlCState::new()),
        header_context: Default::default(),
        renderer: vtcode_tui_runtime::utils::ansi::AnsiRenderer::with_inline_ui(handle.clone(), Default::default()),
        handle,
        session,
        harness_emitter: None,
        turn_run_id: TurnRunId("run-test".to_string()),
        harness_config: Default::default(),
        thread_handle: vtcode_core::core::threads::ThreadManager::new()
            .start_thread_with_identifier("test-thread", vtcode_core::core::threads::ThreadBootstrap::new(None)),
        start_code_changes: None,
        active_thread_label: "main".to_string(),
        session_started_at: std::time::Instant::now(),
        full_auto: false,
        terminal_enabled: false,
        next_session_primary_agent: leak(None),
        pending_session_start_trigger: leak(None),
        vt_cfg: leak(None),
        config_watcher: leak(vtcode_config::loader::SimpleConfigWatcher::new(workspace)),
        resume_state: leak(None),
        session_skip_confirmations: leak(false),
        config: leak(config),
    });
    (session, command_receiver)
}

/// A [`Session`] plus what one turn adds to it.
pub(crate) struct TestTurnProcessingBacking {
    _temp: tempfile::TempDir,
    pub(crate) command_receiver: tokio::sync::mpsc::UnboundedReceiver<vtcode_tui_runtime::ui::InlineCommand>,
    pub(crate) session: Box<Session<'static>>,
    harness_state: HarnessTurnState,
    auto_finish_planning_attempted: bool,
    skip_confirmations_for_test: bool,
    turn_metadata_cache: Option<Option<Value>>,
}

impl TestTurnProcessingBacking {
    pub(crate) async fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("temp workspace");
        let (session, command_receiver) = test_session(temp.path().to_path_buf()).await;
        Self {
            _temp: temp,
            command_receiver,
            session,
            harness_state: HarnessTurnState::new(
                TurnRunId("run-test".to_string()),
                TurnId("turn-test".to_string()),
                60,
                0,
            ),
            auto_finish_planning_attempted: false,
            skip_confirmations_for_test: true,
            turn_metadata_cache: None,
        }
    }

    pub(crate) async fn add_tool_definition(&self, tool: ToolDefinition) {
        self.session.tools.write().await.push(tool);
    }

    pub(crate) fn workspace_path(&self) -> &Path {
        self._temp.path()
    }

    pub(crate) fn enable_planning(&self) {
        self.session.tool_registry.enable_planning();
    }

    pub(crate) async fn persist_plan_for_test(&self, plan_text: &str) {
        crate::agent::runloop::unified::planning_workflow::persist_plan_draft(
            &self.session.tool_registry.planning_workflow_state(),
            plan_text,
        )
        .await
        .expect("test plan should persist");
    }

    /// Persist a plan and then return the registry to the post-approval state
    /// (planning finished, plan file retained) — mirrors what
    /// `complete_approved_plan_handoff` leaves behind for execution turns.
    pub(crate) async fn persist_approved_plan_for_test(&self, plan_text: &str) {
        self.enable_planning();
        self.persist_plan_for_test(plan_text).await;
        self.session.tool_registry.disable_planning();
        self.session.tool_registry.planning_workflow_state().disable();
    }

    pub(crate) fn select_primary_agent_from_specs(&mut self, specs: &[vtcode_config::SubagentSpec], requested: &str) {
        self.session
            .active_primary_agent
            .select_from_specs(specs, requested)
            .expect("test primary agent should resolve");
    }

    pub(crate) fn set_steering_receiver(&mut self, receiver: tokio::sync::mpsc::UnboundedReceiver<SteeringMessage>) {
        self.session.runtime.split_mut().1.set_receiver(Some(receiver));
    }

    pub(crate) fn deferred_follow_up_inputs(&mut self) -> Vec<String> {
        let mut inputs = Vec::new();
        let steering = self.session.runtime.split_mut().1;
        while let Some(input) = steering.pop_follow_up_input() {
            inputs.push(input);
        }
        inputs
    }

    /// Queue a follow-up intent directly, bypassing the steering channel
    /// (simulates an intent left over from a previous turn drain).
    pub(crate) fn queue_follow_up_input_for_test(&mut self, input: &str) {
        self.session.runtime.split_mut().1.queue_follow_up_input(input.to_string());
    }

    pub(crate) fn queue_synthetic_follow_up_input_for_test(&mut self, input: &str) {
        self.session
            .runtime
            .split_mut()
            .1
            .try_queue_synthetic_follow_up_input(input.to_string())
            .expect("test synthetic follow-up should fit");
    }

    /// Snapshot of intents accepted but not yet durably checkpointed
    /// (queued + in-flight).
    pub(crate) fn pending_follow_up_intents_snapshot(
        &mut self,
    ) -> Vec<vtcode_core::core::agent::steering::QueuedFollowUpIntent> {
        self.session.runtime.split_mut().1.pending_follow_up_intents_snapshot()
    }

    pub(crate) fn goal_tracker(&self) -> &SharedGoalTracker {
        &self.session.goal_tracker
    }

    pub(crate) fn turn_refused(&self) -> bool {
        self.harness_state.turn_refused()
    }

    pub(crate) fn recovery_is_tool_free(&self) -> bool {
        self.harness_state.recovery_is_tool_free()
    }

    /// Replace the backing's LLM provider (used by `run_turn_loop` integration tests).
    pub(crate) fn set_provider(&mut self, provider: Box<dyn uni::LLMProvider>) {
        self.session.provider_client = provider;
    }

    /// Install a workspace config for the turn contexts (e.g. a verification
    /// override for hermetic auto-verification tests). Defaults to `None`,
    /// which resolves every recovery knob to its compiled default.
    pub(crate) fn set_vt_cfg_for_test(&mut self, vt_cfg: vtcode_core::config::loader::VTCodeConfig) {
        *self.session.vt_cfg = Some(vt_cfg);
    }

    /// Install a verification-command override for hermetic auto-verification
    /// tests (e.g. `"rustc --version"`, which exits 0 without workspace
    /// files, or `"rustc --invalid-flag-xyz"` for the failure path).
    pub(crate) fn set_verification_override_for_test(&mut self, command: &str) {
        let mut vt_cfg = vtcode_core::config::loader::VTCodeConfig::default();
        vt_cfg.agent.harness.verification.default_verifier_override = Some(command.to_string());
        *self.session.vt_cfg = Some(vt_cfg);
    }

    pub(crate) fn enable_harness_emitter(&mut self) -> std::path::PathBuf {
        let path = self._temp.path().join("harness-events.jsonl");
        self.session.harness_emitter = Some(HarnessEventEmitter::new(path.clone()).expect("test harness emitter"));
        path
    }

    pub(crate) fn emit_harness_assistant_message_for_test(&self, text: &str) {
        self.session
            .harness_emitter
            .as_ref()
            .expect("test harness emitter must be enabled")
            .emit_assistant_message("turn-test", text)
            .expect("test harness assistant message");
    }

    pub(crate) fn rendered_inline_output(&mut self) -> String {
        crate::agent::runloop::tool_output::collect_inline_output(&mut self.command_receiver)
    }

    /// Force the turn into a tool-free recovery pass before `run_turn_loop`
    /// starts, so the first request is already a recovery synthesis pass.
    pub(crate) fn activate_tool_free_recovery_for_test(&mut self, reason: &str) {
        self.harness_state
            .activate_recovery_with_mode(reason.to_string(), RecoveryMode::ToolFreeSynthesis);
    }

    /// Activate planning workflow for an integration test (mirrors what the
    /// `start_planning` tool does): enable planning on the registry and enter
    /// the planning session so `is_planning_active()` returns true.
    pub(crate) fn activate_planning_for_test(&mut self) {
        self.session.tool_registry.enable_planning();
        self.session
            .plan_session
            .enter(vtcode_core::core::interfaces::session::PlanningEntrySource::AgentSuggestion);
    }

    pub(crate) fn mark_interview_denied_for_test(&mut self) {
        self.session.plan_session.mark_interview_denied();
    }

    /// Control the confirmation policy surfaced through `turn_processing_context`.
    /// Defaults to `true`; revision-routing tests set `false` to exercise the
    /// interactive confirmation-policy path without an overlay.
    pub(crate) fn set_skip_confirmations_for_test(&mut self, skip: bool) {
        self.skip_confirmations_for_test = skip;
    }

    /// Mark the turn as an approved-plan execution turn, mirroring what the
    /// session loop does for the scheduled implementation turn.
    pub(crate) fn set_approved_plan_execution_for_test(&mut self, active: bool) {
        self.harness_state.set_approved_plan_execution(active);
    }

    /// Take prose recorded via `record_recovery_rejected_synthesis`, so tests
    /// can assert what a violation path preserved for the labeled fallback.
    pub(crate) fn take_recovery_rejected_synthesis_for_test(&mut self) -> Option<String> {
        self.harness_state.take_recovery_rejected_synthesis()
    }

    pub(crate) fn last_history_message_contains(&self, needle: &str) -> bool {
        self.session
            .runtime
            .state
            .messages
            .last()
            .is_some_and(|message| message.content.as_text().contains(needle))
    }

    pub(crate) fn history_contains(&self, needle: &str) -> bool {
        self.session
            .runtime
            .state
            .messages
            .iter()
            .any(|message| message.content.as_text().contains(needle))
    }

    /// A turn over the session's own history.
    pub(crate) fn turn_context(&mut self) -> TurnContext<'_> {
        TurnContext {
            settings: None,
            ..self.session.turn_context(
                &mut self.harness_state,
                &mut self.auto_finish_planning_attempted,
                &mut self.turn_metadata_cache,
                self.skip_confirmations_for_test,
            )
        }
    }

    /// A turn over a history the test keeps.
    pub(crate) fn turn_context_with<'a>(&'a mut self, history: &'a mut Vec<uni::Message>) -> TurnContext<'a> {
        TurnContext { working_history: history, ..self.turn_context() }
    }
}
