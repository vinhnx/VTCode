use super::*;
use crate::agent::runloop::unified::planning_workflow::PlanExecutionTarget;
use crate::agent::runloop::unified::run_loop_context::AutoPermissionRuntimeContext;
use crate::agent::runloop::unified::turn::turn_loop::ActiveSettingsContext;

/// Result of processing a single turn
pub(crate) enum TurnProcessingResult {
    /// Turn resulted in tool calls that need to be executed
    ToolCalls {
        tool_calls: Vec<PreparedAssistantToolCall>,
        assistant_text: String,
        reasoning: Vec<ReasoningSegment>,
        reasoning_details: Option<Vec<String>>,
    },
    /// Turn resulted in a text response
    TextResponse {
        text: String,
        reasoning: Vec<ReasoningSegment>,
        reasoning_details: Option<Vec<String>>,
        proposed_plan: Option<String>,
    },
    /// Turn resulted in no actionable output
    Empty {
        /// Captured provider facts that classify *why* the output was empty.
        /// Keeps empty-response handling honest: a true no-output response and
        /// a response whose tokens never surfaced as final content (dropped
        /// native tool calls, reasoning-only completions) must not both claim
        /// "the model returned an empty synthesis response".
        facts: NoOutputFacts,
    },
    /// The provider stopped the turn with a refusal (`FinishReason::Refusal`).
    /// Retrying the same prompt reproduces the refusal, so the turn ends with
    /// `reason` as the user-facing explanation instead of entering recovery.
    Refusal { reason: String },
}

/// Provider-side facts captured when a response produces no actionable
/// output. Built at classification time from data the response itself
/// carries, so later recovery steps can distinguish mechanisms instead of
/// asserting a single unverified cause.
#[derive(Debug, Default)]
pub(crate) struct NoOutputFacts {
    /// Completion tokens the provider reported for this response.
    pub(crate) completion_tokens: u32,
    /// Reasoning was present without public final content; its text is never salvaged.
    pub(crate) reasoning_only: bool,
    /// The response carried native tool calls that were dropped because the
    /// recovery pass forbids executing tools.
    pub(crate) dropped_tool_calls: bool,
    /// Prose the strict tool-free rule voided alongside dropped native tool
    /// calls: the extracted plan body when one was present, else surrounding
    /// prose. `None` unless planning voided non-empty text. Carried so the
    /// violation-repair path can salvage plan-like prose instead of parking
    /// in an immediate handoff; junk still falls through to the handoff.
    pub(crate) voided_text: Option<String>,
}

impl NoOutputFacts {
    /// True when the provider recorded completion tokens even though no
    /// final content could be extracted (tokens without surface content).
    pub(crate) fn has_completion_tokens(&self) -> bool {
        self.completion_tokens > 0
    }
}

pub(crate) enum TurnHandlerOutcome {
    Continue,
    Break(TurnLoopResult),
    /// Switch the active primary agent to the named agent and continue the
    /// session. Used by the plan-mode "switch to build/auto agent" gate.
    SwitchPrimaryAgent(String),
    /// Switch the active primary agent while preserving the plan approval's
    /// confirmation policy for the next execution turn.
    SwitchPrimaryAgentWithPolicy {
        target: PlanExecutionTarget,
    },
    /// Finish the turn while preserving the plan approval's confirmation
    /// policy when there is no primary-agent switch to apply.
    BreakWithPolicy {
        result: TurnLoopResult,
        target: PlanExecutionTarget,
    },
}

pub(crate) struct TurnOutcomeContext<'a> {
    pub conversation_history: &'a mut Vec<uni::Message>,
    pub renderer: &'a mut AnsiRenderer,
    pub handle: &'a InlineHandle,
    pub ctrl_c_state: &'a Arc<CtrlCState>,
    pub default_placeholder: &'a Option<String>,
    pub session_end_reason: &'a mut SessionEndReason,
    pub turn_elapsed: Duration,
    pub show_turn_timer: bool,
}

/// Everything one turn borrows from the session that runs it.
pub(crate) struct TurnContext<'a> {
    pub renderer: &'a mut AnsiRenderer,
    pub handle: &'a InlineHandle,
    pub session_stats: &'a mut SessionStats,
    pub plan_session: &'a mut crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState,
    pub auto_finish_planning_attempted: &'a mut bool,
    pub mcp_panel_state: &'a mut mcp_events::McpPanelState,
    pub tool_result_cache: &'a Arc<RwLock<vtcode_core::tools::ToolResultCache>>,
    pub approval_recorder: &'a Arc<vtcode_core::tools::ApprovalRecorder>,
    pub working_history: &'a mut Vec<uni::Message>,
    pub turn_metadata_cache: &'a mut Option<Option<serde_json::Value>>,
    pub tool_registry: &'a mut vtcode_core::tools::registry::ToolRegistry,
    pub tools: &'a Arc<RwLock<Vec<uni::ToolDefinition>>>,
    pub tool_catalog: &'a Arc<ToolCatalogState>,
    pub ctrl_c_state: &'a Arc<CtrlCState>,
    pub ctrl_c_notify: &'a Arc<Notify>,
    pub active_thread_label: &'a str,
    pub vt_cfg: &'a mut Option<VTCodeConfig>,
    /// Live settings channel, drained before each model request. Absent for
    /// turns that run a single tool directly.
    pub settings: Option<ActiveSettingsContext<'a>>,
    pub context_manager: &'a mut crate::agent::runloop::unified::context_manager::ContextManager,
    pub input_status_state: &'a mut crate::agent::runloop::unified::status_line::InputStatusState,
    pub session: &'a mut vtcode_ui::tui::app::InlineSession,
    pub lifecycle_hooks: Option<&'a LifecycleHookEngine>,
    pub default_placeholder: &'a Option<String>,
    pub tool_permission_cache: &'a Arc<RwLock<vtcode_core::acp::ToolPermissionCache>>,
    pub permissions_state: &'a Arc<RwLock<vtcode_core::config::PermissionsConfig>>,
    pub safety_validator: &'a Arc<vtcode_core::tools::SafetyGateway>,
    pub provider_client: &'a mut Box<dyn uni::LLMProvider>,
    pub config: &'a mut vtcode_core::config::types::AgentConfig,
    pub traj: &'a vtcode_core::core::trajectory::TrajectoryLogger,
    pub active_primary_agent: &'a vtcode_core::primary_agent::ActivePrimaryAgentState,
    pub skip_confirmations: bool,
    pub full_auto: bool,
    pub circuit_breaker: &'a Arc<vtcode_core::tools::circuit_breaker::CircuitBreaker>,
    pub tool_health_tracker: &'a Arc<vtcode_core::tools::health::ToolHealthTracker>,
    pub rate_limiter: &'a Arc<vtcode_core::tools::rate_limiter::RateLimiter>,
    pub error_recovery: &'a Arc<RwLock<vtcode_core::core::agent::error_recovery::ErrorRecoveryState>>,
    pub harness_state: &'a mut crate::agent::runloop::unified::run_loop_context::HarnessTurnState,
    pub harness_emitter: Option<&'a crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter>,
    pub runtime_steering: &'a mut RuntimeSteering,
    pub goal_tracker: crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
}

impl TurnContext<'_> {
    pub(crate) fn as_run_loop_context(&mut self) -> RunLoopContext<'_> {
        self.as_run_loop_context_with_steering().0
    }

    /// Create the tool runloop context while retaining a disjoint borrow of
    /// live steering. Blocking tool awaits use both so a steer receipt can be
    /// admitted without applying the follow-up to history mid-tool.
    pub(crate) fn as_run_loop_context_with_steering(&mut self) -> (RunLoopContext<'_>, &mut RuntimeSteering) {
        let vt_cfg = self.vt_cfg.as_ref();
        let agent = self.active_primary_agent.active();
        let ctx = RunLoopContext {
            renderer: self.renderer,
            handle: self.handle,
            tool_registry: self.tool_registry,
            tool_result_cache: self.tool_result_cache,
            tool_permission_cache: self.tool_permission_cache,
            permissions_state: self.permissions_state,
            session_stats: self.session_stats,
            plan_session: self.plan_session,
            mcp_panel_state: self.mcp_panel_state,
            approval_recorder: self.approval_recorder,
            session: self.session,
            safety_validator: Some(self.safety_validator),
            traj: self.traj,
            harness_state: self.harness_state,
            harness_emitter: self.harness_emitter,
            auto_permission: Some(AutoPermissionRuntimeContext {
                config: self.config,
                vt_cfg,
                provider_client: self.provider_client.as_mut(),
                working_history: self.working_history,
            }),
            skip_confirmations: self.skip_confirmations,
            full_auto: self.full_auto,
            active_agent_permissions: vt_cfg
                .and_then(|cfg| cfg.runtime_agent_permissions.as_ref())
                .or(Some(&agent.permissions)),
            agent_name: Some(agent.identity.name.clone()),
            default_primary_agent: vt_cfg.map(|cfg| cfg.default_primary_agent.clone()),
            // This loop always drives the primary agent, never a subagent.
            is_subagent: false,
        };
        (ctx, self.runtime_steering)
    }
}
