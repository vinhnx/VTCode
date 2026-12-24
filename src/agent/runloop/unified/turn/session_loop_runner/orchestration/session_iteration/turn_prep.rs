//! Turn preparation gate for the session interaction loop.
//!
//! Validates the next turn input, splits runtime borrows, captures the
//! refused-turn rollback, prepares the prompt checkpoint lease, and injects
//! transient system notes before request execution.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use vtcode_commons::ui_protocol::ActivityState;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::runtime::{AgentRuntime, RuntimeSteering};
use vtcode_core::core::agent::snapshots::{
    PromptCheckpointLease, checkpoint_failure_is_recoverable, classify_begin_prompt_error,
};
use vtcode_core::hooks::SessionEndReason;
use vtcode_core::llm::provider::Message;
use vtcode_core::tools::ToolRegistry;
use vtcode_core::utils::session_archive::SessionMessage;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineHandle, ProgressGuard};

mod stages;

use super::super::super::support::{
    RefusedTurnRollback, ack_peer_messages, build_unrelated_dirty_worktree_note, checkpoint_unavailable_notice,
    degraded_checkpoint_warning, prepare_transient_turn_notes, restore_kept_prompt, skipped_paths_turn_warning,
};
use crate::agent::runloop::unified::inline_events::harness::{
    HarnessEventEmitter, harness_event, harness_session_message_event,
};
use crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState;
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::turn::background_completion::PendingBackgroundCompletions;
use crate::agent::runloop::unified::turn::context::TurnLoopResult as RunLoopTurnLoopResult;

/// No turn runs from here until the next one opens the steering window, so
/// answer late steers now: rejection sends them to the queue.
pub(super) fn end_steering(ctrl_c_state: &CtrlCState, runtime: &mut AgentRuntime, handle: &InlineHandle) {
    ctrl_c_state.close_steering_window();
    runtime.drain_rejected_steers();
    handle.set_turn_active(false);
}

/// Mutable turn-preparation state threaded through the prep gate.
pub(super) struct TurnPrep<'a> {
    pub plan_session: &'a mut PlanningWorkflowSessionState,
    pub renderer: &'a mut AnsiRenderer,
    pub last_turn_result: &'a mut Option<RunLoopTurnLoopResult>,
    pub session_end_reason: &'a mut SessionEndReason,
    pub next_checkpoint_turn: &'a mut usize,
    pub pending_background_completions: &'a mut PendingBackgroundCompletions,
    pub pending_matrix_note: &'a mut Option<String>,
    pub pending_monitor_note: &'a mut Option<String>,
    pub tool_registry: &'a ToolRegistry,
    pub goal_tracker: &'a crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
    pub required_goal_activation: Option<uuid::Uuid>,
    pub automatic_goal_limit: Option<u8>,
    pub config: &'a CoreAgentConfig,
    pub handle: &'a InlineHandle,
    pub ctrl_c_state: &'a Arc<CtrlCState>,
    pub ctrl_c_notify: &'a Arc<Notify>,
    pub harness_emitter: &'a Option<HarnessEventEmitter>,
    pub checkpoint_manager: &'a Option<vtcode_core::core::agent::snapshots::SnapshotManager>,
    pub agent_touched_paths: &'a BTreeSet<PathBuf>,
    pub turn_progress: &'a ProgressGuard,
    pub next_turn_input: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub executing_approved_plan: bool,
    pub active_task_follow_up: bool,
    pub completed_turn_prompt_message_index: Option<usize>,
    pub preparation_started_at: Instant,
}

/// How the interaction loop proceeds after turn preparation.
#[allow(
    clippy::large_enum_variant,
    reason = "Matched immediately at the call site; never stored."
)]
pub(super) enum TurnPrepFlow<'a> {
    ContinueLoop,
    BreakLoop,
    Proceed {
        working_history: &'a mut Vec<Message>,
        runtime_steering: &'a mut RuntimeSteering,
        refused_turn_rollback: RefusedTurnRollback,
        transient_system_notes: Vec<String>,
        prompt_checkpoint_lease: Option<PromptCheckpointLease>,
    },
}

/// Preparation runs before the turn loop emits `turn.started`, so a reported
/// prep failure opens the turn itself: every `turn.failed` has a start.
fn emit_prep_failure(emitter: Option<&HarnessEventEmitter>, reports_terminal: bool, reason: &str) -> Result<()> {
    use crate::agent::runloop::unified::inline_events::harness::{turn_failed_event, turn_started_event};
    if reports_terminal && let Some(emitter) = emitter {
        emitter.emit(turn_started_event())?;
        emitter.emit(turn_failed_event(reason, None))?;
    }
    Ok(())
}

/// Prepare the next turn: validate input, split borrows, checkpoint, notes.
pub(super) async fn run_turn_prep<'a>(runtime: &'a mut AgentRuntime, gate: TurnPrep<'_>) -> Result<TurnPrepFlow<'a>> {
    let TurnPrep {
        plan_session,
        renderer,
        last_turn_result,
        session_end_reason,
        next_checkpoint_turn,
        pending_background_completions,
        pending_matrix_note,
        pending_monitor_note,
        tool_registry,
        goal_tracker,
        required_goal_activation,
        automatic_goal_limit,
        config,
        handle,
        ctrl_c_state,
        ctrl_c_notify,
        harness_emitter,
        checkpoint_manager,
        agent_touched_paths,
        turn_progress,
        next_turn_input,
        thread_id,
        turn_id,
        executing_approved_plan,
        active_task_follow_up,
        completed_turn_prompt_message_index,
        preparation_started_at,
    } = gate;

    let stages::AdmissionFlow::Proceed(parts) = stages::reset_and_begin_task(
        runtime,
        ctrl_c_state,
        next_turn_input,
        harness_emitter,
        executing_approved_plan,
        active_task_follow_up,
        turn_id,
        tool_registry,
        completed_turn_prompt_message_index,
    )?
    else {
        return Ok(TurnPrepFlow::ContinueLoop);
    };
    let stages::TurnPrepParts {
        working_history,
        runtime_steering,
        refused_turn_rollback,
    } = *parts;
    let reports_terminal = required_goal_activation.is_none() || !active_task_follow_up;
    if !stages::check_required_goal_activation(
        goal_tracker,
        required_goal_activation,
        &refused_turn_rollback,
        working_history,
        harness_emitter,
        reports_terminal,
        handle,
    )
    .await?
    {
        return Ok(TurnPrepFlow::ContinueLoop);
    }
    let mut waiter = stages::PreparationWaiter::new(
        ctrl_c_state,
        ctrl_c_notify,
        harness_emitter,
        reports_terminal,
        &refused_turn_rollback,
        handle,
        last_turn_result,
        session_end_reason,
    );
    let (prompt_checkpoint_lease, mut transient_system_notes, peer_delivery) =
        match stages::prepare_checkpoint_and_notes(
            &mut waiter,
            working_history,
            checkpoint_manager,
            handle,
            completed_turn_prompt_message_index,
            next_checkpoint_turn,
            next_turn_input,
            tool_registry,
            harness_emitter,
            renderer,
            required_goal_activation,
            reports_terminal,
            &refused_turn_rollback,
            config,
            agent_touched_paths,
            turn_progress,
        )
        .await?
        {
            stages::CheckpointNotesFlow::Proceed {
                prompt_checkpoint_lease,
                transient_system_notes,
                peer_delivery,
            } => (prompt_checkpoint_lease, transient_system_notes, peer_delivery),
            stages::CheckpointNotesFlow::ContinueLoop => return Ok(TurnPrepFlow::ContinueLoop),
            stages::CheckpointNotesFlow::BreakLoop => return Ok(TurnPrepFlow::BreakLoop),
        };
    if stages::apply_admitted_turn_state(
        goal_tracker,
        required_goal_activation,
        automatic_goal_limit,
        renderer,
        harness_emitter,
        &refused_turn_rollback,
        working_history,
        reports_terminal,
        handle,
        tool_registry,
        executing_approved_plan,
        next_turn_input,
        active_task_follow_up,
        plan_session,
        pending_background_completions,
        pending_matrix_note,
        pending_monitor_note,
        &mut transient_system_notes,
        &peer_delivery,
        config,
        thread_id,
        turn_id,
        turn_progress,
        preparation_started_at,
    )
    .await?
    {
        return Ok(TurnPrepFlow::ContinueLoop);
    }
    Ok(TurnPrepFlow::Proceed {
        working_history,
        runtime_steering,
        refused_turn_rollback,
        transient_system_notes,
        prompt_checkpoint_lease,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goal_prep_failure_only_publishes_for_an_owned_turn() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("events.jsonl");
        let emitter = HarnessEventEmitter::new(events.clone()).unwrap();
        emit_prep_failure(Some(&emitter), false, "superseded synthetic").unwrap();
        emit_prep_failure(Some(&emitter), true, "superseded explicit prompt").unwrap();
        let log = std::fs::read_to_string(events).unwrap();
        assert!(log.contains("superseded explicit prompt"));
        assert!(!log.contains("superseded synthetic"));
        // Session audit: `turn.failed` from preparation had no `turn.started`.
        let types: Vec<String> = log
            .lines()
            .map(|line| {
                serde_json::from_str::<serde_json::Value>(line).unwrap()["event"]["type"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(types, ["turn.started", "turn.failed"]);
    }
}
