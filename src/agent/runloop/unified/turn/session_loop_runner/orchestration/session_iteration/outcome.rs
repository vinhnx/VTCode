//! Turn-outcome gate for the session interaction loop.
//!
//! Applies the finished turn to history, checkpoints, and persistence; runs
//! the plan-handoff, approved-plan execution, verification-recovery, and
//! blocked-handoff routing; then reports whether the loop continues.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use hashbrown::{HashMap, HashSet};
use tokio::sync::{Notify, RwLock};
use vtcode_commons::ui_protocol::ActivityState;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::runtime::AgentRuntime;
use vtcode_core::core::agent::snapshots::SnapshotTurnDiagnostics;
use vtcode_core::hooks::{LifecycleHookEngine, SessionEndReason};
use vtcode_core::llm::provider::{LLMProvider, ToolDefinition};
use vtcode_core::primary_agent::ActivePrimaryAgentState;
use vtcode_core::skills::types::Skill;
use vtcode_core::tools::ToolRegistry;
use vtcode_core::tools::ToolResultCache;
use vtcode_core::utils::session_archive::{SessionArchive, SessionAttention};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use super::super::super::blocked_handoff::write_blocked_handoff_after_checkpoint;
use super::super::super::handoff::build_approved_plan_execution_prompt;
use super::super::super::plan_seed::load_active_plan_seed;
use super::super::super::support::{
    ExecutionSummaryStatus, RefusedTurnRollback, approved_plan_execution_summary, build_withdrawn_turn_changes_note,
    format_workspace_relative_paths, remove_transient_system_notes,
};
use super::super::super::turn_tail::{TurnPersistenceTail, complete_turn_persistence_tail};
use super::super::super::{blocked_handoff, verification_recovery};
use super::super::session_bootstrap::persist_primary_agent;
use super::finalize_harness_on_err;
mod stages;
mod tail;

use super::{corrective, plan_handoff};
use crate::agent::runloop::git::normalize_workspace_path;
use crate::agent::runloop::unified::async_mcp_manager::AsyncMcpManager;
use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::harness::{HarnessEventEmitter, harness_event};
use crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState;
use crate::agent::runloop::unified::run_loop_context::{CrossTurnTracker, TurnRunId};
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::status_line::InputStatusState;
use crate::agent::runloop::unified::tool_call_safety::ToolCallSafetyValidator;
use crate::agent::runloop::unified::tool_catalog::ToolCatalogState;
use crate::agent::runloop::unified::turn::context::TurnLoopResult as RunLoopTurnLoopResult;
use crate::agent::runloop::unified::turn::primary_agent_display::PrimaryAgentDisplay;
use crate::agent::runloop::unified::turn::turn_loop::TurnLoopOutcome;

/// Mutable outcome-gate state threaded through post-turn finalization.
pub(super) struct OutcomeGate<'a> {
    pub turn_result: Result<TurnLoopOutcome>,
    pub aborted_turn_diagnostics: Option<SnapshotTurnDiagnostics>,
    pub refused_turn_rollback: &'a RefusedTurnRollback,
    pub transient_system_notes: &'a [String],
    pub cross_turn_read_sigs: &'a Vec<String>,
    pub cross_turn_written: &'a HashSet<String>,
    pub cross_turn_shell_cmd: &'a Option<String>,
    pub cross_turn_failed_shell_key: &'a Option<String>,
    pub cross_turn_out_of_band_progress: bool,
    pub planning_active: bool,
    pub next_turn_input: &'a String,
    pub completed_turn_prompt_message_index: Option<usize>,
    pub turn_started_at: &'a Instant,
    pub turn_id: &'a str,
    pub turn_run_id: &'a TurnRunId,
    pub history_snapshot_bytes: usize,
    pub max_tool_wall_clock_secs: u64,
    pub executing_approved_plan: bool,
    pub config: &'a CoreAgentConfig,
    pub vt_cfg: &'a mut Option<VTCodeConfig>,
    pub handle: &'a InlineHandle,
    pub renderer: &'a mut AnsiRenderer,
    pub input_status_state: &'a mut InputStatusState,
    pub default_placeholder: &'a Option<String>,
    pub session_archive: &'a mut Option<SessionArchive>,
    pub session_stats: &'a mut SessionStats,
    pub runtime: &'a mut AgentRuntime,
    pub tool_registry: &'a mut ToolRegistry,
    pub context_manager: &'a mut ContextManager,
    pub agent_touched_paths: &'a mut BTreeSet<PathBuf>,
    pub ctrl_c_state: &'a Arc<CtrlCState>,
    pub ctrl_c_notify: &'a Arc<Notify>,
    pub harness_emitter: &'a Option<HarnessEventEmitter>,
    pub session_end_reason: &'a mut SessionEndReason,
    pub next_checkpoint_turn: &'a mut usize,
    pub last_turn_result: &'a mut Option<RunLoopTurnLoopResult>,
    pub last_turn_response_was_fallback: &'a mut bool,
    pub last_turn_diagnostics: &'a mut Option<SnapshotTurnDiagnostics>,
    pub last_approved_plan_summary_status: &'a mut Option<ExecutionSummaryStatus>,
    pub approved_plan_execution_turn: &'a mut bool,
    pub pending_approved_plan_execution_input: &'a mut bool,
    pub active_primary_agent: &'a mut ActivePrimaryAgentState,
    pub lifecycle_hooks: &'a mut Option<LifecycleHookEngine>,
    pub mcp_catalog_initialized: &'a mut bool,
    pub pending_mcp_refresh: &'a mut bool,
    pub session_skip_confirmations: &'a mut bool,
    pub tools: &'a Arc<RwLock<Vec<ToolDefinition>>>,
    pub tool_catalog: &'a Arc<ToolCatalogState>,
    pub async_mcp_manager: &'a Option<Arc<AsyncMcpManager>>,
    pub provider_client: &'a dyn LLMProvider,
    pub loaded_skills: &'a Arc<RwLock<HashMap<String, Skill>>>,
    pub plan_session: &'a PlanningWorkflowSessionState,
    pub goal_turn: super::goal_loop::GoalTurn,
    pub goal_tracker: &'a crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
    pub tool_result_cache: &'a Arc<RwLock<ToolResultCache>>,
    pub safety_validator: &'a Arc<ToolCallSafetyValidator>,
    pub cross_turn_tracker: &'a mut CrossTurnTracker,
    pub agent_display: PrimaryAgentDisplay<'a>,
}

/// How the interaction loop proceeds after the outcome gate.
pub(super) enum OutcomeFlow {
    ContinueLoop,
    BreakLoop,
    GoalContinuation(uuid::Uuid),
}

/// Apply the turn outcome and route the loop.
pub(super) async fn run_outcome_gate(gate: OutcomeGate<'_>) -> Result<OutcomeFlow> {
    let OutcomeGate {
        turn_result,
        aborted_turn_diagnostics,
        refused_turn_rollback,
        transient_system_notes,
        cross_turn_read_sigs,
        cross_turn_written,
        cross_turn_shell_cmd,
        cross_turn_failed_shell_key,
        cross_turn_out_of_band_progress,
        planning_active,
        next_turn_input,
        completed_turn_prompt_message_index,
        turn_started_at,
        turn_id,
        turn_run_id,
        history_snapshot_bytes,
        max_tool_wall_clock_secs,
        executing_approved_plan,
        config,
        vt_cfg,
        handle,
        renderer,
        input_status_state,
        default_placeholder,
        session_archive,
        session_stats,
        runtime,
        tool_registry,
        context_manager,
        agent_touched_paths,
        ctrl_c_state,
        ctrl_c_notify,
        harness_emitter,
        session_end_reason,
        next_checkpoint_turn,
        last_turn_result,
        last_turn_response_was_fallback,
        last_turn_diagnostics,
        last_approved_plan_summary_status,
        approved_plan_execution_turn,
        pending_approved_plan_execution_input,
        active_primary_agent,
        lifecycle_hooks,
        mcp_catalog_initialized,
        pending_mcp_refresh,
        session_skip_confirmations,
        tools,
        tool_catalog,
        async_mcp_manager,
        provider_client,
        loaded_skills,
        plan_session,
        goal_turn,
        goal_tracker,
        tool_result_cache,
        safety_validator,
        cross_turn_tracker,
        agent_display,
    } = gate;

    let stages::MaterializedOutcome {
        working_history,
        mut outcome,
        turn_refused,
        refused_turn_rolled_back,
    } = stages::materialize_outcome(
        runtime,
        turn_result,
        aborted_turn_diagnostics,
        input_status_state,
        handle,
        renderer,
        refused_turn_rollback,
        config,
        transient_system_notes,
    );
    let snapshot = stages::seal_cross_turn_and_snapshot(
        &mut outcome,
        working_history,
        cross_turn_tracker,
        cross_turn_read_sigs,
        cross_turn_written,
        cross_turn_shell_cmd,
        cross_turn_failed_shell_key,
        cross_turn_out_of_band_progress,
        planning_active,
        refused_turn_rolled_back,
        agent_touched_paths,
        context_manager,
        config,
        last_turn_result,
        last_turn_response_was_fallback,
        turn_started_at,
        last_turn_diagnostics,
        vt_cfg,
        tool_registry,
    );
    stages::apply_materialized_outcome(
        outcome,
        runtime,
        next_turn_input,
        completed_turn_prompt_message_index,
        renderer,
        handle,
        ctrl_c_state,
        default_placeholder,
        next_checkpoint_turn,
        session_end_reason,
        snapshot.turn_elapsed,
        snapshot.show_turn_timer,
        &snapshot.harness_session_id,
        turn_id,
        harness_emitter,
        executing_approved_plan,
    )
    .await;
    let goal_at_turn_end = stages::settle_goal(
        ctrl_c_state,
        &snapshot.outcome_result,
        turn_refused,
        tool_registry,
        &snapshot.goal_reply,
        goal_tracker,
        session_stats,
        renderer,
        harness_emitter,
        goal_turn,
        vt_cfg,
    )
    .await;
    if stages::run_plan_handoff_stage(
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
        &snapshot.turn_diagnostics,
        &snapshot.harness_session_id,
        harness_emitter,
        snapshot.plan_execution_target,
        snapshot.switch_primary_agent,
        history_snapshot_bytes,
        max_tool_wall_clock_secs,
        snapshot.turn_elapsed,
        *next_checkpoint_turn,
        snapshot.plan_skip_confirmations,
        agent_display,
    )
    .await?
    {
        return Ok(OutcomeFlow::ContinueLoop);
    }
    if stages::setup_approved_plan_execution(
        snapshot.plan_approved_execution_pending,
        snapshot.has_primary_agent_switch,
        snapshot.plan_skip_confirmations,
        session_skip_confirmations,
        handle,
        snapshot.plan_execution_context,
        tool_registry,
        harness_emitter,
        renderer,
        vt_cfg,
        provider_client,
        config,
        active_primary_agent,
        context_manager,
        runtime,
        session_stats,
        safety_validator,
        turn_run_id,
        turn_id,
        approved_plan_execution_turn,
        pending_approved_plan_execution_input,
        session_archive,
    )
    .await?
    {
        return Ok(OutcomeFlow::ContinueLoop);
    }
    stages::summarize_approved_plan_execution(
        executing_approved_plan,
        tool_registry,
        &snapshot.outcome_result,
        snapshot.final_response_was_fallback,
        &snapshot.execution_modified_files,
        last_approved_plan_summary_status,
        config,
        renderer,
    )
    .await;
    let checkpoint_outcome = match stages::run_checkpoint_tail(
        ctrl_c_state,
        ctrl_c_notify,
        tool_result_cache,
        &snapshot.outcome_result,
        session_archive,
        active_primary_agent,
        history_snapshot_bytes,
        max_tool_wall_clock_secs,
        snapshot.turn_elapsed,
        snapshot.turn_diagnostics,
        runtime,
        next_checkpoint_turn,
        session_stats,
        loaded_skills,
        config,
        &snapshot.harness_session_id,
        vt_cfg,
        session_end_reason,
        last_turn_result,
        handle,
    )
    .await?
    {
        stages::CheckpointFlow::Proceed(checkpoint) => checkpoint,
        stages::CheckpointFlow::BreakLoop => return Ok(OutcomeFlow::BreakLoop),
        stages::CheckpointFlow::ContinueLoop => return Ok(OutcomeFlow::ContinueLoop),
    };
    let tracker_auto_continue_exhausted = match stages::run_corrective_gate_stage(
        session_stats,
        runtime,
        renderer,
        tool_registry,
        plan_session,
        goal_tracker,
        goal_at_turn_end,
        &snapshot.goal_reply,
        vt_cfg,
        &snapshot.outcome_result,
        ctrl_c_state,
        next_turn_input,
        turn_refused,
        refused_turn_rolled_back,
        *session_end_reason,
    )
    .await?
    {
        stages::CorrectiveStageFlow::ContinueLoop => return Ok(OutcomeFlow::ContinueLoop),
        stages::CorrectiveStageFlow::BreakLoop => return Ok(OutcomeFlow::BreakLoop),
        stages::CorrectiveStageFlow::GoalContinuation(id) => return Ok(OutcomeFlow::GoalContinuation(id)),
        stages::CorrectiveStageFlow::Proceed { tracker_auto_continue_exhausted } => tracker_auto_continue_exhausted,
    };
    match tail::handle_blocked_handoff_stage(
        &snapshot.outcome_result,
        turn_refused,
        tracker_auto_continue_exhausted,
        goal_at_turn_end.stopped,
        vt_cfg,
        tool_registry,
        runtime,
        session_stats,
        renderer,
        session_end_reason,
        last_turn_diagnostics,
        config,
        &snapshot.harness_session_id,
        &checkpoint_outcome,
        harness_emitter,
        handle,
    ) {
        tail::BlockedFlow::Proceed => {}
        tail::BlockedFlow::BreakLoop => return Ok(OutcomeFlow::BreakLoop),
        tail::BlockedFlow::ContinueLoop => return Ok(OutcomeFlow::ContinueLoop),
    }
    let flow = tail::finalize_outcome_match(
        &snapshot.outcome_result,
        turn_refused,
        config,
        &snapshot.harness_session_id,
        harness_emitter,
        session_stats,
        handle,
        input_status_state,
        tool_registry,
        tracker_auto_continue_exhausted,
        renderer,
        session_end_reason,
    );
    Ok(flow)
}

fn resolve_show_turn_timer(vt_cfg: Option<&VTCodeConfig>) -> bool {
    vt_cfg.is_some_and(|cfg| cfg.ui.show_turn_timer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_config_disables_turn_timer() {
        assert!(!resolve_show_turn_timer(None));
    }

    #[test]
    fn default_config_disables_turn_timer() {
        assert!(!resolve_show_turn_timer(Some(&VTCodeConfig::default())));
    }

    #[test]
    fn explicit_config_opt_in_enables_turn_timer() {
        let mut cfg = VTCodeConfig::default();
        cfg.ui.show_turn_timer = true;
        assert!(resolve_show_turn_timer(Some(&cfg)));
    }
}
