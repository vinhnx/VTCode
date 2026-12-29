//! Stages of `run_outcome_gate`, extracted from the outcome orchestrator.
//! The orchestrator in `outcome.rs` keeps the phase order; each stage
//! returns early-flow enums instead of returning from the gate directly.

use super::*;

use super::super::super::super::blocked_handoff::SessionCheckpointOutcome;
use super::super::goal_loop::{GoalBoundary, GoalReply, GoalTurn};

/// Products of outcome materialization.
pub(super) struct MaterializedOutcome<'a> {
    pub(super) working_history: &'a mut Vec<vtcode_core::llm::provider::Message>,
    pub(super) outcome: TurnLoopOutcome,
    pub(super) turn_refused: bool,
    pub(super) refused_turn_rolled_back: bool,
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins turn result, rollback, and transcript state"
)]
pub(super) fn materialize_outcome<'a>(
    runtime: &'a mut AgentRuntime,
    turn_result: Result<TurnLoopOutcome>,
    aborted_turn_diagnostics: Option<SnapshotTurnDiagnostics>,
    input_status_state: &mut InputStatusState,
    handle: &InlineHandle,
    renderer: &mut AnsiRenderer,
    refused_turn_rollback: &RefusedTurnRollback,
    config: &CoreAgentConfig,
    transient_system_notes: &[String],
) -> MaterializedOutcome<'a> {
    let working_history = Arc::make_mut(&mut runtime.state.messages);
    let outcome = match turn_result {
        Ok(outcome) => outcome,
        Err(err) => {
            crate::agent::runloop::unified::status_line::clear_input_status(handle, input_status_state);
            handle.set_activity_state(ActivityState::Idle);
            let _ = renderer.line_if_not_empty(MessageStyle::Output);
            handle.program_status(vtcode_commons::program_status::ProgramStatusUpdate::Outcome(
                vtcode_commons::program_status::ProgramState::Error,
            ));
            tracing::error!("Turn execution error: {}", err);
            let _ = renderer.line(MessageStyle::Error, &format!("Error: {err}"));
            TurnLoopOutcome {
                result: RunLoopTurnLoopResult::Aborted,
                turn_modified_files: BTreeSet::new(),
                turn_touched_files: BTreeSet::new(),
                turn_diagnostics: aborted_turn_diagnostics.unwrap_or_default(),
                pending_primary_agent: None,
                pending_plan_execution_target: None,
                plan_approved_execution_pending: false,
                final_response_was_fallback: false,
                final_model_response: None,
                capped_model_response: None,
                refused: false,
            }
        }
    };
    // A refused request must not stay in model-visible history:
    // the next request would replay it and be refused again. Roll
    // back before any post-turn history edits, checkpointing, or
    // persistence; the refusal notice already reached the
    // transcript and the harness event stream.
    let turn_refused = outcome.refused;
    let refused_turn_rolled_back = turn_refused && refused_turn_rollback.apply(working_history);
    if refused_turn_rolled_back {
        // The rollback removed the turn's tool calls, not their
        // effects on disk; name the files it changed so the next
        // turn does not reason from stale contents.
        if let Some(note) = build_withdrawn_turn_changes_note(config.workspace.as_path(), &outcome.turn_modified_files)
        {
            working_history.push(vtcode_core::llm::provider::Message::system(note));
        }
    } else {
        remove_transient_system_notes(working_history, transient_system_notes);
    }
    MaterializedOutcome {
        working_history,
        outcome,
        turn_refused,
        refused_turn_rolled_back,
    }
}

/// Products of the cross-turn seal and outcome snapshot stage.
pub(super) struct OutcomeSnapshot {
    pub(super) outcome_result: RunLoopTurnLoopResult,
    pub(super) execution_modified_files: BTreeSet<PathBuf>,
    pub(super) switch_primary_agent: Option<String>,
    pub(super) plan_execution_target: Option<crate::agent::runloop::unified::planning_workflow::PlanExecutionTarget>,
    pub(super) has_primary_agent_switch: bool,
    pub(super) plan_execution_context: crate::agent::runloop::unified::planning_workflow::PlanExecutionContext,
    pub(super) plan_skip_confirmations: bool,
    pub(super) plan_approved_execution_pending: bool,
    pub(super) final_response_was_fallback: bool,
    pub(super) goal_reply: GoalReply,
    pub(super) turn_elapsed: std::time::Duration,
    pub(super) turn_diagnostics: SnapshotTurnDiagnostics,
    pub(super) show_turn_timer: bool,
    pub(super) harness_session_id: String,
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins cross-turn tracker, outcome fields, and last-turn stores"
)]
pub(super) fn seal_cross_turn_and_snapshot(
    outcome: &mut TurnLoopOutcome,
    working_history: &mut Vec<vtcode_core::llm::provider::Message>,
    cross_turn_tracker: &mut CrossTurnTracker,
    cross_turn_read_sigs: &[String],
    cross_turn_written: &HashSet<String>,
    cross_turn_shell_cmd: &Option<String>,
    cross_turn_failed_shell_key: &Option<String>,
    cross_turn_out_of_band_progress: bool,
    planning_active: bool,
    refused_turn_rolled_back: bool,
    agent_touched_paths: &mut BTreeSet<PathBuf>,
    context_manager: &mut ContextManager,
    config: &CoreAgentConfig,
    last_turn_result: &mut Option<RunLoopTurnLoopResult>,
    last_turn_response_was_fallback: &mut bool,
    turn_started_at: &Instant,
    last_turn_diagnostics: &mut Option<SnapshotTurnDiagnostics>,
    vt_cfg: &Option<VTCodeConfig>,
    tool_registry: &mut ToolRegistry,
) -> OutcomeSnapshot {
    if let Some(cross_turn_warning) = cross_turn_tracker.seal_turn_with_progress(
        cross_turn_read_sigs,
        cross_turn_written,
        cross_turn_shell_cmd.as_deref(),
        cross_turn_failed_shell_key.as_deref(),
        cross_turn_out_of_band_progress,
        planning_active,
    ) && !refused_turn_rolled_back
    {
        tracing::warn!(warning = %cross_turn_warning, "Cross-turn loop detector triggered");
        working_history.push(vtcode_core::llm::provider::Message::system(cross_turn_warning));
    }

    agent_touched_paths.extend(
        outcome
            .turn_modified_files
            .iter()
            .map(|path| normalize_workspace_path(config.workspace.as_path(), path)),
    );
    agent_touched_paths.extend(context_manager.tracked_instruction_activity_paths());
    let outcome_result = outcome.result.clone();
    let execution_modified_files = outcome.turn_modified_files.clone();
    let switch_primary_agent = outcome.pending_primary_agent.clone();
    let plan_execution_target = outcome.pending_plan_execution_target.take();
    let has_primary_agent_switch = switch_primary_agent.is_some() || plan_execution_target.is_some();
    let plan_execution_context = plan_execution_target
        .map_or(crate::agent::runloop::unified::planning_workflow::PlanExecutionContext::Current, |target| {
            target.execution_context
        });
    let plan_skip_confirmations = plan_execution_target.is_some_and(|target| target.skip_confirmations);
    let plan_approved_execution_pending = outcome.plan_approved_execution_pending;
    let final_response_was_fallback = outcome.final_response_was_fallback;
    let goal_reply = GoalReply::new(
        outcome.final_model_response.take(),
        outcome.capped_model_response.take(),
        outcome.turn_diagnostics.requested_tool_calls > 0,
    );
    *last_turn_result = Some(outcome_result.clone());
    *last_turn_response_was_fallback = final_response_was_fallback;
    let turn_elapsed = turn_started_at.elapsed();
    let mut turn_diagnostics = outcome.turn_diagnostics.clone();
    turn_diagnostics.elapsed_ms = turn_elapsed.as_millis().min(u128::from(u64::MAX)) as u64;
    *last_turn_diagnostics = Some(turn_diagnostics.clone());
    let show_turn_timer = resolve_show_turn_timer(vt_cfg.as_ref());
    let harness_session_id = tool_registry.harness_context_snapshot().session_id;
    OutcomeSnapshot {
        outcome_result,
        execution_modified_files,
        switch_primary_agent,
        plan_execution_target,
        has_primary_agent_switch,
        plan_execution_context,
        plan_skip_confirmations,
        plan_approved_execution_pending,
        final_response_was_fallback,
        goal_reply,
        turn_elapsed,
        turn_diagnostics,
        show_turn_timer,
        harness_session_id,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins materialized outcome, runtime, and transcript state"
)]
pub(super) async fn apply_materialized_outcome(
    outcome: TurnLoopOutcome,
    runtime: &mut AgentRuntime,
    next_turn_input: &str,
    completed_turn_prompt_message_index: Option<usize>,
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    ctrl_c_state: &Arc<CtrlCState>,
    default_placeholder: &Option<String>,
    next_checkpoint_turn: &mut usize,
    session_end_reason: &mut SessionEndReason,
    turn_elapsed: std::time::Duration,
    show_turn_timer: bool,
    harness_session_id: &str,
    turn_id: &str,
    harness_emitter: &Option<HarnessEventEmitter>,
    executing_approved_plan: bool,
) {
    if let Err(err) = crate::agent::runloop::unified::turn::apply_turn_outcome(
        outcome,
        crate::agent::runloop::unified::turn::TurnOutcomeContext {
            conversation_history: Arc::make_mut(&mut runtime.state.messages),
            completed_turn_prompt: Some(next_turn_input),
            completed_turn_prompt_message_index,
            renderer,
            handle,
            ctrl_c_state,
            default_placeholder,
            checkpoint_manager: None,
            next_checkpoint_turn,
            session_end_reason,
            turn_elapsed,
            show_turn_timer,
            session_id: harness_session_id,
            runtime_turn_id: Some(turn_id),
            harness_emitter: harness_emitter.as_ref(),
        },
    )
    .await
    {
        tracing::error!("Failed to apply turn outcome: {}", err);
        renderer
            .line(MessageStyle::Error, &format!("Failed to finalize turn: {err}"))
            .ok();
    }
    if executing_approved_plan {
        handle.set_activity_state(ActivityState::Idle);
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins goal tracker, stats, and turn-end signals"
)]
pub(super) async fn settle_goal(
    ctrl_c_state: &Arc<CtrlCState>,
    outcome_result: &RunLoopTurnLoopResult,
    turn_refused: bool,
    tool_registry: &ToolRegistry,
    goal_reply: &GoalReply,
    goal_tracker: &crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
    session_stats: &mut SessionStats,
    renderer: &mut AnsiRenderer,
    harness_emitter: &Option<HarnessEventEmitter>,
    goal_turn: GoalTurn,
    vt_cfg: &Option<VTCodeConfig>,
) -> GoalBoundary {
    let stop_signalled = crate::agent::runloop::unified::stop_requests::stop_outcome(ctrl_c_state).is_some();
    // `Aborted` is an ordinary provider/request failure, not a user stop;
    // infra handling owns that path. Only cancellation and exit freeze the goal.
    let goal_interrupted =
        stop_signalled || matches!(outcome_result, RunLoopTurnLoopResult::Cancelled | RunLoopTurnLoopResult::Exit);
    let settled_reply = if matches!(outcome_result, RunLoopTurnLoopResult::Completed { .. })
        && !turn_refused
        && !tool_registry.is_planning_active()
        && !stop_signalled
    {
        Some(goal_reply)
    } else {
        None
    };
    super::super::goal_loop::settle_goal_turn(
        goal_tracker,
        session_stats,
        renderer,
        harness_emitter.as_ref(),
        super::super::goal_loop::GoalTurnEnd {
            retry_allowed: corrective::auto_continue_kill_switch(
                outcome_result,
                ctrl_c_state,
                vt_cfg.as_ref(),
                session_stats,
            ),
            ..super::super::goal_loop::GoalTurnEnd::new(goal_turn, settled_reply, goal_interrupted, vt_cfg.as_ref())
        },
    )
    .await
}

#[allow(clippy::too_many_arguments, reason = "stage mirrors the plan-handoff params struct")]
pub(super) async fn run_plan_handoff_stage<'a>(
    active_primary_agent: &mut ActivePrimaryAgentState,
    renderer: &mut AnsiRenderer,
    tool_registry: &mut ToolRegistry,
    lifecycle_hooks: &mut Option<LifecycleHookEngine>,
    mcp_catalog_initialized: &mut bool,
    pending_mcp_refresh: &mut bool,
    session_archive: &mut Option<SessionArchive>,
    runtime: &mut AgentRuntime,
    session_skip_confirmations: &mut bool,
    vt_cfg: &mut Option<VTCodeConfig>,
    config: &CoreAgentConfig,
    turn_run_id: &TurnRunId,
    tools: &Arc<RwLock<Vec<ToolDefinition>>>,
    tool_catalog: &Arc<ToolCatalogState>,
    async_mcp_manager: &Option<Arc<AsyncMcpManager>>,
    provider_client: &dyn LLMProvider,
    handle: &InlineHandle,
    session_stats: &mut SessionStats,
    loaded_skills: &Arc<RwLock<HashMap<String, Skill>>>,
    turn_diagnostics: &SnapshotTurnDiagnostics,
    harness_session_id: &str,
    harness_emitter: &Option<HarnessEventEmitter>,
    plan_execution_target: Option<crate::agent::runloop::unified::planning_workflow::PlanExecutionTarget>,
    switch_primary_agent: Option<String>,
    history_snapshot_bytes: usize,
    max_tool_wall_clock_secs: u64,
    turn_elapsed: std::time::Duration,
    next_checkpoint_turn: usize,
    plan_skip_confirmations: bool,
    agent_display: PrimaryAgentDisplay<'a>,
) -> Result<bool> {
    plan_handoff::run_plan_handoff(plan_handoff::PlanHandoff {
        active_primary_agent,
        renderer,
        tool_registry,
        lifecycle_hooks,
        mcp_catalog_initialized,
        pending_mcp_refresh,
        session_archive,
        runtime,
        session_skip_confirmations,
        vt_cfg,
        config,
        turn_run_id,
        tools,
        tool_catalog,
        async_mcp_manager,
        provider_client,
        handle,
        session_stats,
        loaded_skills,
        turn_diagnostics,
        harness_session_id,
        harness_emitter,
        plan_execution_target,
        switch_primary_agent,
        history_snapshot_bytes,
        max_tool_wall_clock_secs,
        turn_elapsed,
        next_checkpoint_turn,
        plan_skip_confirmations,
        agent_display,
    })
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins approved-plan execution state mutated in place"
)]
pub(super) async fn setup_approved_plan_execution(
    plan_approved_execution_pending: bool,
    has_primary_agent_switch: bool,
    plan_skip_confirmations: bool,
    session_skip_confirmations: &mut bool,
    handle: &InlineHandle,
    plan_execution_context: crate::agent::runloop::unified::planning_workflow::PlanExecutionContext,
    tool_registry: &mut ToolRegistry,
    harness_emitter: &Option<HarnessEventEmitter>,
    renderer: &mut AnsiRenderer,
    vt_cfg: &Option<VTCodeConfig>,
    provider_client: &dyn LLMProvider,
    config: &CoreAgentConfig,
    active_primary_agent: &ActivePrimaryAgentState,
    context_manager: &mut ContextManager,
    runtime: &mut AgentRuntime,
    session_stats: &mut SessionStats,
    safety_validator: &ToolCallSafetyValidator,
    turn_run_id: &TurnRunId,
    turn_id: &str,
    approved_plan_execution_turn: &mut bool,
    pending_approved_plan_execution_input: &mut bool,
    session_archive: &mut Option<SessionArchive>,
) -> Result<bool> {
    if plan_approved_execution_pending && !has_primary_agent_switch {
        *session_skip_confirmations = plan_skip_confirmations;
        handle.set_skip_confirmations(*session_skip_confirmations);
    }
    if plan_approved_execution_pending {
        let fresh_context = matches!(
            plan_execution_context,
            crate::agent::runloop::unified::planning_workflow::PlanExecutionContext::Fresh
        );
        if fresh_context {
            handle.set_activity_state(ActivityState::PreparingFreshExecutionThread);
        }
        let mut plan_seed = load_active_plan_seed(tool_registry).await;
        if fresh_context && plan_seed.is_none() {
            handle.set_activity_state(ActivityState::Idle);
            finalize_harness_on_err(
                harness_emitter.as_ref(),
                renderer.line(
                    MessageStyle::Error,
                    "Fresh execution could not start because the approved plan was not found. The plan was retained; please retry approval.",
                ),
            )
            .await?;
            return Ok(true);
        }
        if fresh_context {
            let current_context_budget = vtcode_core::compaction::effective_context_budget(
                vt_cfg.as_ref(),
                provider_client,
                &crate::agent::runloop::unified::turn::turn_processing::resolve_effective_request_model(
                    &config.model,
                    active_primary_agent.active(),
                ),
            );
            let previous_context_usage_percent = context_manager.context_usage_percent(current_context_budget);
            plan_seed = load_active_plan_seed(tool_registry).await.or(plan_seed.take());
            handle.set_activity_state(ActivityState::RestoringApprovedPlan);
            runtime.clear_pending_follow_up_inputs();
            runtime.state.clear_conversation_history();
            context_manager.reset_for_fresh_execution();
            session_stats.reset_for_fresh_execution();
            safety_validator.reset_for_fresh_execution();
            crate::agent::runloop::unified::planning_workflow::emit_context_reset(
                harness_emitter.as_ref(),
                turn_run_id.0.clone(),
                turn_id.to_owned(),
                previous_context_usage_percent,
            );
            handle.set_activity_state(ActivityState::StartingBuild);
        }
        *approved_plan_execution_turn = true;
        *pending_approved_plan_execution_input = true;
        let execution_directive = build_approved_plan_execution_prompt(plan_execution_context, plan_seed.as_deref());
        runtime
            .state
            .messages_mut()
            .push(vtcode_core::llm::provider::Message::system(execution_directive));
        handle.set_activity_state(ActivityState::Building);
        persist_primary_agent(session_archive, active_primary_agent);
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments, reason = "stage joins approved-plan summary inputs")]
pub(super) async fn summarize_approved_plan_execution(
    executing_approved_plan: bool,
    tool_registry: &ToolRegistry,
    outcome_result: &RunLoopTurnLoopResult,
    final_response_was_fallback: bool,
    execution_modified_files: &BTreeSet<PathBuf>,
    last_approved_plan_summary_status: &mut Option<ExecutionSummaryStatus>,
    config: &CoreAgentConfig,
    renderer: &mut AnsiRenderer,
) {
    if executing_approved_plan {
        let summary = approved_plan_execution_summary(
            tool_registry,
            outcome_result,
            final_response_was_fallback,
            !execution_modified_files.is_empty(),
        )
        .await;
        *last_approved_plan_summary_status = Some(summary.status);
        let changed_files = format_workspace_relative_paths(config.workspace.as_path(), execution_modified_files);
        let _ = renderer.line(
                MessageStyle::Info,
                &format!(
                    "Execution summary: {}; changed files: {changed_files}; verification: see the final response and task tracker; blockers: {}.",
                    summary.status.as_str(),
                    summary.blocker.as_deref().unwrap_or("none")
                ),
            );
    }
}

/// How the checkpoint tail stage ends.
pub(super) enum CheckpointFlow {
    Proceed(SessionCheckpointOutcome),
    BreakLoop,
    ContinueLoop,
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins checkpoint inputs and stop handling"
)]
pub(super) async fn run_checkpoint_tail(
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    tool_result_cache: &Arc<RwLock<ToolResultCache>>,
    outcome_result: &RunLoopTurnLoopResult,
    session_archive: &mut Option<SessionArchive>,
    active_primary_agent: &ActivePrimaryAgentState,
    history_snapshot_bytes: usize,
    max_tool_wall_clock_secs: u64,
    turn_elapsed: std::time::Duration,
    turn_diagnostics: SnapshotTurnDiagnostics,
    runtime: &mut AgentRuntime,
    next_checkpoint_turn: &usize,
    session_stats: &mut SessionStats,
    loaded_skills: &Arc<RwLock<HashMap<String, Skill>>>,
    config: &CoreAgentConfig,
    harness_session_id: &str,
    vt_cfg: &Option<VTCodeConfig>,
    session_end_reason: &mut SessionEndReason,
    last_turn_result: &mut Option<RunLoopTurnLoopResult>,
    handle: &InlineHandle,
) -> Result<CheckpointFlow> {
    match crate::agent::runloop::unified::stop_requests::await_with_stop(ctrl_c_state, ctrl_c_notify, async {
        vtcode_core::tools::cache::FILE_CACHE.check_pressure_and_evict().await;
        tool_result_cache.write().await.check_pressure_and_evict();
        let blocked_turn = matches!(&outcome_result, RunLoopTurnLoopResult::Blocked { .. });
        persist_primary_agent(session_archive, active_primary_agent);
        complete_turn_persistence_tail(TurnPersistenceTail {
            outcome: match &outcome_result {
                RunLoopTurnLoopResult::Completed { .. } => "completed",
                RunLoopTurnLoopResult::Aborted => "aborted",
                RunLoopTurnLoopResult::Cancelled => "cancelled",
                RunLoopTurnLoopResult::Exit => "exit",
                RunLoopTurnLoopResult::Blocked { .. } => "blocked",
            },
            history_snapshot_bytes,
            timeout_secs: max_tool_wall_clock_secs,
            elapsed_ms: turn_elapsed.as_millis(),
            blocked_turn,
            attention: match &outcome_result {
                RunLoopTurnLoopResult::Blocked { .. } => Some(SessionAttention::Blocked),
                RunLoopTurnLoopResult::Aborted => Some(SessionAttention::Failed),
                RunLoopTurnLoopResult::Completed { .. }
                | RunLoopTurnLoopResult::Cancelled
                | RunLoopTurnLoopResult::Exit => None,
            },
            turn_diagnostics: Some(turn_diagnostics),
            runtime,
            session_archive,
            next_checkpoint_turn: *next_checkpoint_turn,
            session_stats,
            loaded_skills,
            workspace: config.workspace.as_path(),
            session_id: harness_session_id,
            vt_cfg: vt_cfg.as_ref(),
        })
        .await
    })
    .await
    {
        Some(checkpoint) => Ok(CheckpointFlow::Proceed(checkpoint)),
        None => {
            if ctrl_c_state.is_exit_requested() {
                *session_end_reason = SessionEndReason::Exit;
                return Ok(CheckpointFlow::BreakLoop);
            }
            ctrl_c_state.mark_cancel_handled();
            *session_end_reason = SessionEndReason::Cancelled;
            *last_turn_result = Some(RunLoopTurnLoopResult::Cancelled);
            handle.set_activity_state(ActivityState::Idle);
            Ok(CheckpointFlow::ContinueLoop)
        }
    }
}

/// How the corrective-gate stage ends.
pub(super) enum CorrectiveStageFlow {
    ContinueLoop,
    BreakLoop,
    GoalContinuation(uuid::Uuid),
    Proceed { tracker_auto_continue_exhausted: bool },
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage mirrors the corrective-gate params struct"
)]
pub(super) async fn run_corrective_gate_stage(
    session_stats: &mut SessionStats,
    runtime: &mut AgentRuntime,
    renderer: &mut AnsiRenderer,
    tool_registry: &mut ToolRegistry,
    plan_session: &PlanningWorkflowSessionState,
    goal_tracker: &crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
    goal_at_turn_end: GoalBoundary,
    goal_reply: &GoalReply,
    vt_cfg: &Option<VTCodeConfig>,
    outcome_result: &RunLoopTurnLoopResult,
    ctrl_c_state: &Arc<CtrlCState>,
    next_turn_input: &str,
    turn_refused: bool,
    refused_turn_rolled_back: bool,
    session_end_reason: SessionEndReason,
) -> Result<CorrectiveStageFlow> {
    match corrective::run_corrective_gate(corrective::CorrectiveGate {
        session_stats,
        runtime,
        renderer,
        tool_registry,
        plan_session,
        goal_tracker,
        goal_at_turn_end,
        goal_reply,
        vt_cfg,
        outcome_result,
        ctrl_c_state,
        next_turn_input,
        turn_refused,
        refused_turn_rolled_back,
        session_end_reason,
    })
    .await?
    {
        corrective::CorrectiveFlow::ContinueLoop => Ok(CorrectiveStageFlow::ContinueLoop),
        corrective::CorrectiveFlow::BreakLoop => Ok(CorrectiveStageFlow::BreakLoop),
        corrective::CorrectiveFlow::GoalContinuation(id) => Ok(CorrectiveStageFlow::GoalContinuation(id)),
        corrective::CorrectiveFlow::Proceed { tracker_auto_continue_exhausted } => {
            Ok(CorrectiveStageFlow::Proceed { tracker_auto_continue_exhausted })
        }
    }
}
