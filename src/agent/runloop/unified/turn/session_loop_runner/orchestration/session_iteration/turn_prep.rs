//! Turn preparation: validate the input, capture the refused-turn rollback,
//! take the prompt checkpoint, and inject transient system notes.

use std::time::Instant;

use anyhow::Result;
use tokio_util::sync::CancellationToken;
use vtcode_commons::ui_protocol::{ActivityState, ProgressPhase};
use vtcode_core::core::agent::snapshots::{
    PromptCheckpointLease, checkpoint_failure_is_recoverable, classify_begin_prompt_error,
};
use vtcode_core::exec::events::planning::PlanningOutcome;
use vtcode_core::exec::events::{HarnessEventKind, InputOrigin};
use vtcode_core::hooks::SessionEndReason;
use vtcode_core::llm::provider::Message;
use vtcode_core::utils::session_archive::SessionMessage;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::ProgressGuard;

use super::super::super::support::{
    PeerMessageDelivery, RefusedTurnRollback, ack_peer_messages, build_unrelated_dirty_worktree_note,
    checkpoint_unavailable_notice, degraded_checkpoint_warning, prepare_transient_turn_notes, restore_kept_prompt,
    skipped_paths_turn_warning,
};
use super::{Phase, Session, TurnExit, TurnInput, TurnOrigin};
use crate::agent::runloop::unified::inline_events::harness::{
    HarnessEventEmitter, harness_event, harness_session_message_event, turn_failed_event, turn_started_event,
};
use crate::agent::runloop::unified::planning_workflow::recovery_state;
use crate::agent::runloop::unified::stop_requests::await_with_stop;
use crate::agent::runloop::unified::turn::context::{TurnLoopResult, tracker_request_explicitly_adopts};
use crate::agent::runloop::unified::turn::is_internal_harness_follow_up;

/// No turn runs from here until the next one opens the steering window, so
/// answer late steers now: rejection sends them to the queue.
pub(super) fn end_steering(s: &mut Session<'_>) {
    s.ctrl_c_state.close_steering_window();
    s.runtime.drain_rejected_steers();
    s.handle.set_turn_active(false);
}

/// What an admitted turn must undo or release when it ends.
pub(super) struct PreparedTurn {
    pub rollback: RefusedTurnRollback,
    pub transient_notes: Vec<String>,
    _checkpoint: Option<PromptCheckpointLease>,
}

/// Preparation runs before the turn loop emits `turn.started`, so a reported
/// prep failure opens the turn itself: every `turn.failed` has a start.
fn emit_prep_failure(emitter: Option<&HarnessEventEmitter>, reports_terminal: bool, reason: &str) -> Result<()> {
    if reports_terminal && let Some(emitter) = emitter {
        emitter.emit(turn_started_event())?;
        emitter.emit(turn_failed_event(reason, None))?;
    }
    Ok(())
}

/// Stop waiting because the user did. Preparation has not admitted tools, so
/// the request stays as a draft and needs a new submission.
fn cancel_preparation(s: &mut Session<'_>, input: &TurnInput, rollback: &RefusedTurnRollback) -> TurnExit {
    if !input.reports_terminal() {
        rollback.apply(s.runtime.state.messages_mut());
    }
    if let Err(error) =
        emit_prep_failure(s.harness_emitter.as_ref(), input.reports_terminal(), "turn cancelled during preparation")
    {
        return error.into();
    }
    s.handle
        .set_placeholder(Some(vtcode_config::constants::ui::CHAT_INPUT_PLACEHOLDER_INTERRUPTED.to_owned()));
    s.handle.set_activity_state(ActivityState::Idle);
    s.last_turn_result = Some(TurnLoopResult::Cancelled);
    if s.ctrl_c_state.is_exit_requested() {
        s.session_end_reason = SessionEndReason::Exit;
        return TurnExit::EndSession;
    }
    s.ctrl_c_state.mark_cancel_handled();
    s.session_end_reason = SessionEndReason::Cancelled;
    TurnExit::NextTurn
}

/// Undo a turn whose goal changed before the turn was admitted.
fn reject_superseded_goal(s: &mut Session<'_>, input: &TurnInput, rollback: &RefusedTurnRollback) -> TurnExit {
    rollback.apply(s.runtime.state.messages_mut());
    let reason = "goal changed or paused before turn admission";
    if let Err(error) = emit_prep_failure(s.harness_emitter.as_ref(), input.reports_terminal(), reason) {
        return error.into();
    }
    s.handle.set_activity_state(ActivityState::Idle);
    TurnExit::NextTurn
}

/// Open the admission window for a new turn.
///
/// The prep drain rejects channel steers left over from the previous turn, and
/// the matching unprocessed rows are abandoned so their inputs fall through to
/// the ordinary queue exactly once when their events drain. Admitted rows stay:
/// their intents may still sit in the FIFO for a later turn.
fn open_admission(s: &mut Session<'_>) {
    // Watermark before the drain: steers registered after this point land
    // after the drain snapshot (another thread owns registration), so
    // abandonment must retain them regardless of admission state.
    let registered_after = s.ctrl_c_state.pending_steer_watermark();
    s.runtime.drain_rejected_steers();
    s.runtime.open_admission();
    s.ctrl_c_state.open_steering_window();
    // Admission alone does not mark a registry row (the outcome watcher marks
    // it when the Steer event drains, which can lag a turn), so hand the
    // abandonment every seq with a live admitted intent.
    let (_, steering) = s.runtime.split_mut();
    let admitted_seqs: Vec<u64> = steering
        .pending_follow_up_intents_snapshot()
        .iter()
        .filter_map(|intent| intent.client_id())
        .collect();
    s.ctrl_c_state
        .abandon_unadmitted_pending_steers(&admitted_seqs, registered_after);
}

fn begin_harness_task(s: &Session<'_>, input: &TurnInput) -> Result<()> {
    let Some(emitter) = s.harness_emitter.as_ref() else {
        return Ok(());
    };
    let origin = match input.origin {
        TurnOrigin::ApprovedPlan => InputOrigin::PlanApproval,
        _ if is_internal_harness_follow_up(&input.text) => InputOrigin::Continuation,
        TurnOrigin::FollowUp | TurnOrigin::Goal(_) => InputOrigin::Correction,
        TurnOrigin::User => InputOrigin::User,
    };
    let task_id = emitter.begin_task_turn(&s.turn_id, &input.text, origin)?;
    if let Some(validator) = emitter.decision_validator() {
        s.tool_registry.set_decision_evidence_validator(validator);
    }
    s.tool_registry.set_harness_task(Some(task_id));
    Ok(())
}

enum PromptCheckpoint {
    /// The turn may run, without rewind when there is no lease.
    Ready(Option<PromptCheckpointLease>),
    /// The turn must not run; the notice says why the prompt was kept.
    PromptKept(String),
}

/// Disabled checkpoints skip the lease entirely: no lock, no capture, and the
/// turn proceeds exactly like a checkpoint-less session.
async fn begin_checkpoint(
    s: &mut Session<'_>,
    input: &TurnInput,
    rollback: &RefusedTurnRollback,
) -> Phase<PromptCheckpoint> {
    let Some(manager) = s.checkpoint_manager.as_ref().filter(|manager| manager.enabled()) else {
        return Ok(PromptCheckpoint::Ready(None));
    };
    s.handle.set_progress_phase(ProgressPhase::SavingCheckpoint);
    let history = &s.runtime.state.messages;
    let prefix = input.prompt_message_index.unwrap_or(history.len()).min(history.len());
    let conversation: Vec<_> = history[..prefix].iter().map(SessionMessage::from).collect();
    let session_id = s.harness_session_id();
    let turn = s.next_checkpoint_turn;
    let begun = await_with_stop(
        &s.ctrl_c_state,
        &s.ctrl_c_notify,
        manager.begin_prompt_with_cancellation(turn, &session_id, &input.text, &conversation, CancellationToken::new()),
    )
    .await;
    match begun {
        None => Err(cancel_preparation(s, input, rollback)),
        Some(Ok(Some(lease))) => {
            let skipped = lease.skipped_paths().filter(|skipped| !skipped.is_empty());
            if let Some(emitter) = s.harness_emitter.as_ref() {
                let suffix = skipped.map_or(String::new(), |skipped| format!(" ({} skipped)", skipped.total));
                let _ = emitter.emit(harness_event(
                    HarnessEventKind::SnapshotCreated,
                    Some(format!("Before prompt {turn} snapshot saved{suffix}")),
                    None,
                    None,
                    None,
                ));
            }
            if let Some(skipped) = skipped {
                tracing::warn!(skipped = %skipped.summary(), "Checkpoint skipped paths; turn proceeds degraded");
                let _ = s.renderer.line(MessageStyle::Warning, &skipped_paths_turn_warning(skipped));
            }
            s.next_checkpoint_turn = turn.saturating_add(1);
            Ok(PromptCheckpoint::Ready(Some(lease)))
        }
        // Cooperative cancellation: retain the prompt and retry rather than
        // dropping the user's request.
        Some(Ok(None)) => {
            tracing::debug!("Checkpoint preparation cancelled; prompt retained in input");
            Ok(PromptCheckpoint::PromptKept("Prompt kept — checkpoint cancelled. Retry when ready.".to_owned()))
        }
        // Deterministic failures (storage, capture, worker) carry no concurrent
        // writer, so the turn proceeds without rewind for it instead of wedging
        // the session. The counter stays: no record was written, so the turn-end
        // snapshot keeps this turn's number.
        Some(Err(error)) if checkpoint_failure_is_recoverable(classify_begin_prompt_error(&error)) => {
            tracing::warn!(%error, "Checkpoint unavailable; proceeding without rewind for this turn");
            let _ = s.renderer.line(MessageStyle::Warning, &degraded_checkpoint_warning(&error));
            Ok(PromptCheckpoint::Ready(None))
        }
        Some(Err(error)) => {
            tracing::warn!(%error, "Checkpoint unavailable; prompt retained in input");
            Ok(PromptCheckpoint::PromptKept(checkpoint_unavailable_notice(&error).into_owned()))
        }
    }
}

fn keep_prompt(s: &mut Session<'_>, input: &TurnInput, rollback: &RefusedTurnRollback, notice: &str) -> TurnExit {
    let _ = s.renderer.line(MessageStyle::Info, notice);
    let history = s.runtime.state.messages_mut();
    if input.reports_terminal() {
        restore_kept_prompt(history, &s.handle, input.prompt_message_index, &input.text);
    } else {
        rollback.apply(history);
        s.handle.set_activity_state(ActivityState::Idle);
    }
    if input.required_goal_activation.is_some() {
        let reason = "goal turn checkpoint preparation did not complete";
        if let Err(error) = emit_prep_failure(s.harness_emitter.as_ref(), input.reports_terminal(), reason) {
            return error.into();
        }
    }
    TurnExit::NextTurn
}

/// Apply request-scoped planning state only after the input is admitted.
async fn begin_request(s: &mut Session<'_>, input: &TurnInput) -> Result<()> {
    if is_internal_harness_follow_up(&input.text) {
        return Ok(());
    }
    let approved_plan = matches!(input.origin, TurnOrigin::ApprovedPlan);
    let follow_up = input.origin.is_follow_up();
    s.tool_registry
        .begin_tracker_request(approved_plan || tracker_request_explicitly_adopts(&input.text));
    let planning_active = s.tool_registry.is_planning_active();
    let typed_by_user = !follow_up
        || s.runtime.state.messages.last().is_some_and(|message| {
            message.metadata.as_ref().and_then(|metadata| metadata.source()) == Some("user_input")
        });
    if !approved_plan
        && typed_by_user
        && planning_active
        && recovery_state::begin_user_revision(&mut s.plan_session.recovery)
        && let Some(emitter) = s.harness_emitter.as_ref()
    {
        let event = recovery_state::checkpoint_event(&s.plan_session.recovery, &s.turn_run_id.0, &s.turn_id);
        emitter.persist_checkpoint(&event).await?;
    }
    // An explicit user turn after a terminal plan rejection rearms the
    // validation-repair budget. Planning mode parks recovery in
    // AwaitingInput/AwaitingApproval; execution mode (no recovery cycle) sets a
    // one-shot pending flag, taken last so nothing else consumes the rearm.
    let planning_retry_ready = planning_active
        && matches!(
            s.plan_session.recovery.outcome,
            PlanningOutcome::AwaitingInput | PlanningOutcome::AwaitingApproval
        );
    if !follow_up && (planning_retry_ready || s.plan_session.take_execution_plan_rejection_pending()) {
        s.plan_session.begin_explicit_recovery_cycle_for_user_input();
        if planning_active {
            recovery_state::record_clarification(&mut s.plan_session.recovery, &input.text, false);
        }
    }
    Ok(())
}

/// What woke this turn: finished background work, a matrix, or a monitor.
async fn take_wake_note(s: &mut Session<'_>) -> Option<String> {
    let mut completion = s.pending_background_completions.take_transient_note();
    if let Some(note) = completion.as_mut()
        && let Some(controller) = s.tool_registry.subagent_controller()
        && let Some(awaited) = controller.awaited_agents_note().await
    {
        note.push_str(&awaited);
    }
    let notes: Vec<String> = [completion, s.pending_matrix_note.take(), s.pending_monitor_note.take()]
        .into_iter()
        .flatten()
        .collect();
    (!notes.is_empty()).then(|| notes.join("\n"))
}

/// Ack only after admission: a stop accepted before the notes reach history
/// leaves the mail queued for redelivery instead of losing it.
fn acknowledge_peer_mail(s: &Session<'_>, delivery: &PeerMessageDelivery) {
    let received = ack_peer_messages(&s.config.workspace, &s.harness_session_id(), &delivery.pending);
    let Some(emitter) = s.harness_emitter.as_ref() else {
        return;
    };
    for receipt in &received {
        let _ = emitter.emit(harness_session_message_event(
            HarnessEventKind::SessionMessageReceived,
            Some(format!("{} from session {}", receipt.kind_label, receipt.peer_session)),
            Some(receipt.peer_session.clone()),
            Some(receipt.message_id.clone()),
        ));
    }
    for expired_id in &delivery.expired_ids {
        let _ = emitter.emit(harness_session_message_event(
            HarnessEventKind::SessionMessageExpired,
            Some("peer message expired before delivery".to_string()),
            None,
            Some(expired_id.clone()),
        ));
    }
}

/// Prepare the next turn, or end it before it starts.
pub(super) async fn prepare_turn(
    s: &mut Session<'_>,
    input: &TurnInput,
    progress: &ProgressGuard,
    started_at: Instant,
) -> Phase<PreparedTurn> {
    open_admission(s);
    if input.text.trim().is_empty() {
        return Err(TurnExit::NextTurn);
    }
    begin_harness_task(s, input)?;
    let rollback = RefusedTurnRollback::capture(&s.runtime.state.messages, input.prompt_message_index, &input.text);
    if let Some(expected) = input.required_goal_activation
        && s.goal_tracker.lock().await.active_activation_id() != Some(expected)
    {
        return Err(reject_superseded_goal(s, input, &rollback));
    }

    let workspace = s.config.workspace.clone();
    let touched = s.agent_touched_paths.clone();
    let dirty_worktree = tokio::task::spawn_blocking(move || build_unrelated_dirty_worktree_note(&workspace, &touched));
    let checkpoint_started_at = Instant::now();
    let checkpoint = begin_checkpoint(s, input, &rollback).await?;
    tracing::debug!(target: "vtcode.response_latency", operation_id = progress.operation().id(),
        checkpoint_ms = checkpoint_started_at.elapsed().as_secs_f64() * 1000.0, "checkpoint preparation complete");
    s.handle.set_progress_phase(ProgressPhase::PreparingContext);
    let Some(dirty_worktree) = await_with_stop(&s.ctrl_c_state, &s.ctrl_c_notify, dirty_worktree).await else {
        return Err(cancel_preparation(s, input, &rollback));
    };
    let lease = match checkpoint {
        PromptCheckpoint::Ready(lease) => lease,
        PromptCheckpoint::PromptKept(notice) => return Err(keep_prompt(s, input, &rollback, &notice)),
    };
    let dirty_note = dirty_worktree.map_err(anyhow::Error::from).flatten().unwrap_or_else(|error| {
        tracing::warn!(%error, "Failed to inspect unrelated dirty worktree entries before turn");
        None
    });
    let notes = prepare_transient_turn_notes(&s.config.workspace, &s.tool_registry, dirty_note);
    let Some((mut transient_notes, peer_mail)) = await_with_stop(&s.ctrl_c_state, &s.ctrl_c_notify, notes).await else {
        return Err(cancel_preparation(s, input, &rollback));
    };

    if !super::goal_loop::admit_goal_turn(
        &s.goal_tracker,
        input.required_goal_activation,
        input.goal_turn.automatic_limit(s.vt_cfg.as_ref()),
        &mut s.renderer,
        s.harness_emitter.as_ref(),
    )
    .await
    {
        return Err(reject_superseded_goal(s, input, &rollback));
    }
    begin_request(s, input).await?;
    if let Some(note) = take_wake_note(s).await {
        // The peer note, when there is one, stays last.
        let before_peer_note = transient_notes.len().saturating_sub(usize::from(peer_mail.note.is_some()));
        transient_notes.insert(before_peer_note, note);
    }
    s.runtime
        .state
        .messages_mut()
        .extend(transient_notes.iter().cloned().map(Message::system));
    acknowledge_peer_mail(s, &peer_mail);
    tracing::debug!(target: "vtcode.response_latency", operation_id = progress.operation().id(),
        preparation_ms = started_at.elapsed().as_secs_f64() * 1000.0,
        accepted_to_prepared_ms = progress.operation().started_at().elapsed().as_secs_f64() * 1000.0,
        "turn preparation complete");
    Ok(PreparedTurn { rollback, transient_notes, _checkpoint: lease })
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
