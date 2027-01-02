//! The one owner of a running session's state.
//!
//! Setup builds a [`Session`], and every phase of the loop borrows it whole.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU64};
use std::time::Instant;

use anyhow::Result;
use hashbrown::HashMap;
use tokio::sync::{Notify, RwLock, broadcast, mpsc};
use tokio_util::sync::DropGuard;
use vtcode_commons::TaskGuard;
use vtcode_config::core::agent::AgentHarnessConfig;
use vtcode_config::loader::SimpleConfigWatcher;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::error_recovery::ErrorRecoveryState;
use vtcode_core::core::agent::runtime::AgentRuntime;
use vtcode_core::core::agent::snapshots::{SnapshotManager, SnapshotTurnDiagnostics};
use vtcode_core::core::interfaces::session::PlanningEntrySource;
use vtcode_core::core::threads::ThreadRuntimeHandle;
use vtcode_core::core::trajectory::TrajectoryLogger;
use vtcode_core::hooks::{LifecycleHookEngine, SessionEndReason, SessionStartTrigger};
use vtcode_core::llm::provider::{LLMProvider, ToolDefinition};
use vtcode_core::primary_agent::ActivePrimaryAgentState;
use vtcode_core::skills::types::Skill;
use vtcode_core::subagents::BackgroundCompletionEvent;
use vtcode_core::tools::exec_session::ExecSessionCompletionEvent;
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_core::utils::session_archive::SessionArchive;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineHandle, InlineHeaderContext, InlineSession};

use super::super::support::ExecutionSummaryStatus;
use crate::agent::runloop::ResumeSession;
use crate::agent::runloop::git::FileStat;
use crate::agent::runloop::mcp_events::McpPanelState;
use crate::agent::runloop::model_picker::ModelPickerState;
use crate::agent::runloop::unified::async_mcp_manager::AsyncMcpManager;
use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::InputQueue;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::palettes::ActivePalette;
use crate::agent::runloop::unified::planning_workflow_state::{
    PlanningWorkflowSessionState, transition_to_planning_workflow,
};
use crate::agent::runloop::unified::run_loop_context::{CrossTurnTracker, HarnessTurnState, TurnRunId};
use crate::agent::runloop::unified::session_settings::{SessionSettingsControl, SharedSettingsSnapshot};
use crate::agent::runloop::unified::session_setup::{EditorOpenDispatcher, ToolExecutionContext};
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::status_line::InputStatusState;
use crate::agent::runloop::unified::tool_catalog::ToolCatalogState;
use crate::agent::runloop::unified::turn::background_completion::PendingBackgroundCompletions;
use crate::agent::runloop::unified::turn::context::{TurnContext, TurnLoopResult};
use crate::agent::runloop::unified::turn::primary_agent_display::publish_primary_agent_header;
use crate::agent::runloop::unified::turn::primary_agent_runtime::{
    PrimaryAgentRuntimeSyncContext, apply_primary_agent_tool_policy_overrides, builtin_primary_agent_specs,
    load_primary_agent_specs, sync_primary_agent_permissions, sync_primary_agent_runtime,
};
use crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker;
use crate::agent::runloop::unified::turn::turn_loop::ActiveSettingsContext;
use crate::agent::runloop::unified::webmcp::ActiveWebmcpBridge;
use crate::agent::runloop::unified::workspace_links::LinkedDirectory;
use crate::agent::runloop::welcome::SessionBootstrap;
use crate::updater::StartupUpdateNotice;

/// Everything a running session owns, plus the loop state it borrows.
///
/// Fields drop from top to bottom. Background tasks stop first and the
/// terminal (`session`, then `renderer`) goes last.
pub(crate) struct Session<'a> {
    pub _task_guards: Vec<TaskGuard>,
    pub _cancel_guard: DropGuard,

    // What the last turn left for the next one.
    pub turn_id: String,
    pub cross_turn_tracker: CrossTurnTracker,
    pub approved_plan_execution_turn: bool,
    pub pending_approved_plan_execution_input: bool,
    pub pending_goal_continuation: Option<uuid::Uuid>,
    pub last_approved_plan_summary_status: Option<ExecutionSummaryStatus>,
    pub last_turn_result: Option<TurnLoopResult>,
    pub last_turn_response_was_fallback: bool,
    pub last_turn_diagnostics: Option<SnapshotTurnDiagnostics>,
    pub resumed_config: Option<CoreAgentConfig>,
    pub next_checkpoint_turn: usize,
    pub session_end_reason: SessionEndReason,

    // Input surface.
    pub queue: InputQueue,
    pub input_status_state: InputStatusState,
    pub model_picker_state: Option<ModelPickerState>,
    pub palette_state: Option<ActivePalette>,
    pub dismissed_memory_cleanup_fingerprint: Option<(usize, usize)>,
    pub ctrl_c_notice_displayed: bool,
    pub inline_prompt_cost_notice_shown: bool,
    pub default_placeholder: Option<String>,
    pub follow_up_placeholder: Option<String>,

    // Background work.
    pub background_completion_receiver: Option<broadcast::Receiver<BackgroundCompletionEvent>>,
    pub exec_completion_receiver: Option<broadcast::Receiver<ExecSessionCompletionEvent>>,
    pub exec_completion_notify: Option<Arc<Notify>>,
    pub pending_background_completions: PendingBackgroundCompletions,
    pub pending_matrix_note: Option<String>,
    pub pending_monitor_note: Option<String>,
    pub displayed_matrix_revision: Option<(String, u64)>,
    pub webmcp_prompt_sender: mpsc::Sender<String>,
    pub webmcp_prompt_receiver: Option<mpsc::Receiver<String>>,
    pub webmcp_bridge: Option<ActiveWebmcpBridge>,
    pub startup_update_notice_rx: Option<mpsc::UnboundedReceiver<StartupUpdateNotice>>,
    pub startup_update_requested_restart: bool,
    pub editor_open_dispatcher: Arc<EditorOpenDispatcher>,
    pub settings_receiver: mpsc::UnboundedReceiver<SessionSettingsControl>,

    // What turns run on.
    pub plan_session: PlanningWorkflowSessionState,
    pub goal_tracker: SharedGoalTracker,
    pub linked_directories: Vec<LinkedDirectory>,
    pub agent_touched_paths: BTreeSet<PathBuf>,
    pub session_stats: SessionStats,
    pub execution: ToolExecutionContext,
    pub runtime: AgentRuntime,
    pub error_recovery: Arc<RwLock<ErrorRecoveryState>>,
    pub traj: TrajectoryLogger,
    pub active_primary_agent: ActivePrimaryAgentState,
    pub loaded_skills: Arc<RwLock<HashMap<String, Skill>>>,
    pub mcp_panel_state: McpPanelState,
    pub mcp_catalog_initialized: bool,
    pub last_known_mcp_tools: Vec<String>,
    pub pending_mcp_refresh: bool,
    pub last_mcp_refresh: Instant,
    pub async_mcp_manager: Option<Arc<AsyncMcpManager>>,
    pub tool_catalog: Arc<ToolCatalogState>,
    pub tools: Arc<RwLock<Vec<ToolDefinition>>>,
    pub tool_registry: ToolRegistry,
    pub provider_client: Box<dyn LLMProvider>,
    pub session_bootstrap: SessionBootstrap,
    pub context_manager: ContextManager,
    pub lifecycle_hooks: Option<LifecycleHookEngine>,
    pub session_archive: Option<SessionArchive>,
    pub checkpoint_manager: Option<SnapshotManager>,

    // Terminal and identity.
    pub input_activity_counter: Arc<AtomicU64>,
    pub settings_snapshot: SharedSettingsSnapshot,
    pub ctrl_c_notify: Arc<Notify>,
    pub ctrl_c_state: Arc<CtrlCState>,
    pub header_context: InlineHeaderContext,
    pub handle: InlineHandle,
    pub session: InlineSession,
    pub renderer: AnsiRenderer,
    pub harness_emitter: Option<HarnessEventEmitter>,
    pub turn_run_id: TurnRunId,
    pub harness_config: AgentHarnessConfig,
    pub thread_handle: ThreadRuntimeHandle,
    pub start_code_changes: Option<HashMap<PathBuf, FileStat>>,
    pub active_thread_label: String,
    pub session_started_at: Instant,
    pub full_auto: bool,
    pub terminal_enabled: bool,

    // State that outlives the session.
    pub next_session_primary_agent: &'a mut Option<String>,
    pub pending_session_start_trigger: &'a mut Option<SessionStartTrigger>,
    pub vt_cfg: &'a mut Option<VTCodeConfig>,
    pub config_watcher: &'a mut SimpleConfigWatcher,
    pub resume_state: &'a mut Option<ResumeSession>,
    pub session_skip_confirmations: &'a mut bool,
    pub config: &'a mut CoreAgentConfig,
}

impl Session<'_> {
    /// What a model turn borrows from this session.
    pub(crate) fn turn_context<'b>(
        &'b mut self,
        harness_state: &'b mut HarnessTurnState,
        auto_finish_planning_attempted: &'b mut bool,
        turn_metadata_cache: &'b mut Option<Option<serde_json::Value>>,
        skip_confirmations: bool,
    ) -> TurnContext<'b> {
        let (state, runtime_steering) = self.runtime.split_mut();
        TurnContext {
            renderer: &mut self.renderer,
            handle: &self.handle,
            session_stats: &mut self.session_stats,
            plan_session: &mut self.plan_session,
            auto_finish_planning_attempted,
            mcp_panel_state: &mut self.mcp_panel_state,
            tool_result_cache: &self.execution.tool_result_cache,
            approval_recorder: &self.execution.approval_recorder,
            working_history: state.messages_mut(),
            turn_metadata_cache,
            tool_registry: &mut self.tool_registry,
            tools: &self.tools,
            tool_catalog: &self.tool_catalog,
            ctrl_c_state: &self.ctrl_c_state,
            ctrl_c_notify: &self.ctrl_c_notify,
            active_thread_label: "main",
            vt_cfg: self.vt_cfg,
            settings: Some(ActiveSettingsContext {
                receiver: &mut self.settings_receiver,
                header_context: &mut self.header_context,
                session_bootstrap: &self.session_bootstrap,
                thread_handle: &self.thread_handle,
            }),
            context_manager: &mut self.context_manager,
            input_status_state: &mut self.input_status_state,
            session: &mut self.session,
            lifecycle_hooks: self.lifecycle_hooks.as_ref(),
            default_placeholder: &self.default_placeholder,
            tool_permission_cache: &self.execution.tool_permission_cache,
            permissions_state: &self.execution.permissions_state,
            safety_validator: &self.execution.safety_validator,
            provider_client: &mut self.provider_client,
            config: self.config,
            traj: &self.traj,
            active_primary_agent: &self.active_primary_agent,
            skip_confirmations,
            full_auto: self.full_auto,
            circuit_breaker: &self.execution.circuit_breaker,
            tool_health_tracker: &self.execution.tool_health_tracker,
            rate_limiter: &self.execution.rate_limiter,
            error_recovery: &self.error_recovery,
            harness_state,
            harness_emitter: self.harness_emitter.as_ref(),
            runtime_steering,
            goal_tracker: self.goal_tracker.clone(),
        }
    }

    pub(crate) fn harness_session_id(&self) -> String {
        self.tool_registry.harness_context_snapshot().session_id
    }

    /// Effective confirmation-skipping for this turn: the session flag, or Full
    /// access (which auto-approves promptable calls session-wide). Evaluated at
    /// each use site so plan-policy writes and Full-access toggles stay
    /// authoritative without save/restore bookkeeping.
    pub(crate) fn skips_confirmations(&self) -> bool {
        *self.session_skip_confirmations || self.tool_registry.sandbox_config().is_full_access()
    }

    pub(crate) fn set_skip_confirmations(&mut self, skip: bool) {
        *self.session_skip_confirmations = skip;
        self.handle.set_skip_confirmations(skip);
    }

    pub(crate) fn persist_primary_agent(&mut self) {
        super::persist_primary_agent(&mut self.session_archive, &self.active_primary_agent);
    }

    /// Whether the user sent something that has not run yet.
    pub(crate) fn has_user_input(&self) -> bool {
        !self.queue.is_empty() || !self.session.events.is_empty()
    }

    /// Show queue changes to the user.
    pub(crate) fn flush_queue(&mut self) {
        self.queue.flush(&self.handle, &self.ctrl_c_state);
    }

    /// Publish a harness-driven switch (plan approval, plan entry, approved
    /// plan boundary repair). It supersedes the agent captured on inputs queued
    /// before it, so those move to the new agent and cannot revert the switch.
    /// Inputs queued for another agent keep it. Queued tags are taken from the
    /// header copy, so that is read before it is overwritten.
    pub(crate) fn publish_harness_switch(&mut self) {
        let active = self.active_primary_agent.active();
        let previous = self.header_context.primary_agent.clone().unwrap_or_default();
        publish_primary_agent_header(&mut self.header_context, &self.handle, active);
        self.queue.retag(&previous, &active.display_name);
        self.flush_queue();
    }

    /// Put the active primary agent's permissions, tool policy, hooks and MCP
    /// servers into effect.
    pub(crate) async fn sync_primary_agent(&mut self) -> Result<()> {
        sync_primary_agent_permissions(self.vt_cfg, self.active_primary_agent.active());
        apply_primary_agent_tool_policy_overrides(&self.tool_registry, self.active_primary_agent.active()).await;
        sync_primary_agent_runtime(&mut PrimaryAgentRuntimeSyncContext {
            config: self.config,
            vt_cfg: self.vt_cfg.as_ref(),
            thread_id: &self.turn_run_id.0,
            active_primary_agent: self.active_primary_agent.active(),
            lifecycle_hooks: &mut self.lifecycle_hooks,
            async_mcp_manager: self.async_mcp_manager.as_ref(),
            tool_registry: &mut self.tool_registry,
            tools: &self.tools,
            tool_catalog: &self.tool_catalog,
            mcp_catalog_initialized: &mut self.mcp_catalog_initialized,
            pending_mcp_refresh: &mut self.pending_mcp_refresh,
            provider_client: self.provider_client.as_ref(),
        })
        .await
    }

    /// Make `name` the active primary agent. Planning goes on with the old
    /// agent if that fails, so a failure is only reported. Returns whether
    /// `name` is active now.
    pub(crate) async fn select_agent_or_warn(&mut self, name: &str) -> Result<bool> {
        if self.active_primary_agent.active().identity.name.eq_ignore_ascii_case(name) {
            return Ok(true);
        }
        let specs = match load_primary_agent_specs(&self.tool_registry, &self.config.workspace).await {
            Ok(specs) if !specs.is_empty() => specs,
            _ => builtin_primary_agent_specs(),
        };
        if let Err(error) = self.active_primary_agent.select_from_specs(&specs, name) {
            tracing::warn!(target: "vtcode.planning_workflow", agent = name, %error, "Could not select primary agent");
            let message = format!("Could not select primary agent '{name}': {error}");
            self.renderer.line(MessageStyle::Warning, &message)?;
            return Ok(false);
        }
        if let Err(error) = self.sync_primary_agent().await {
            tracing::error!(target: "vtcode.planning_workflow", agent = name, %error, "Agent runtime sync failed");
            let message = format!("Primary agent '{name}' is active, but runtime sync failed: {error}");
            self.renderer.line(MessageStyle::Warning, &message)?;
        }
        tracing::info!(target: "vtcode.planning_workflow", agent = name, "Selected primary agent");
        Ok(true)
    }

    /// Go back to planning on the active agent, keeping the plan.
    pub(crate) async fn reenter_planning(&mut self) {
        transition_to_planning_workflow(
            &self.tool_registry,
            &mut self.session_stats,
            &mut self.plan_session,
            &self.handle,
            PlanningEntrySource::AgentSelection,
            Some(self.active_primary_agent.active().name().to_string()),
            self.vt_cfg.as_ref().map(|cfg| cfg.default_primary_agent.clone()),
            false,
            false,
        )
        .await;
    }

    /// Start an approved plan without the conversation that produced it.
    pub(crate) fn reset_for_fresh_execution(&mut self) {
        let budget = vtcode_core::compaction::effective_context_budget(
            self.vt_cfg.as_ref(),
            self.provider_client.as_ref(),
            &crate::agent::runloop::unified::turn::turn_processing::resolve_effective_request_model(
                &self.config.model,
                self.active_primary_agent.active(),
            ),
        );
        let previous_usage_percent = self.context_manager.context_usage_percent(budget);
        self.runtime.clear_pending_follow_up_inputs();
        self.runtime.state.clear_conversation_history();
        self.context_manager.reset_for_fresh_execution();
        self.session_stats.reset_for_fresh_execution();
        self.execution.safety_validator.start_turn();
        crate::agent::runloop::unified::planning_workflow::emit_context_reset(
            self.harness_emitter.as_ref(),
            self.turn_run_id.0.clone(),
            self.turn_id.clone(),
            previous_usage_percent,
        );
    }
}
