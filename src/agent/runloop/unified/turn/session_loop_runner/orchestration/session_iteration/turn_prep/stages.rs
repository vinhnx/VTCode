//! Stages of `run_turn_prep`, extracted from the turn-prep orchestrator.
//! The orchestrator in `turn_prep.rs` keeps the phase order; the old
//! `preparation_wait!` macro (which returned from the enclosing fn) is now
//! [`PreparationWaiter::wait`] returning flow values.

use super::*;

use std::future::Future;

/// Products of the admission-reset stage.
pub(super) struct TurnPrepParts<'a> {
    pub(super) working_history: &'a mut Vec<Message>,
    pub(super) runtime_steering: &'a mut RuntimeSteering,
    pub(super) refused_turn_rollback: RefusedTurnRollback,
}

/// How the admission-reset stage ends.
pub(super) enum AdmissionFlow<'a> {
    ContinueLoop,
    Proceed(Box<TurnPrepParts<'a>>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins runtime reset and harness task begin inputs"
)]
pub(super) fn reset_and_begin_task<'a>(
    runtime: &'a mut AgentRuntime,
    ctrl_c_state: &Arc<CtrlCState>,
    next_turn_input: &str,
    harness_emitter: &Option<HarnessEventEmitter>,
    executing_approved_plan: bool,
    active_task_follow_up: bool,
    turn_id: &str,
    tool_registry: &ToolRegistry,
    completed_turn_prompt_message_index: Option<usize>,
) -> Result<AdmissionFlow<'a>> {
    // A new turn owns a fresh admission window. The prep drain rejects
    // channel steers left over from the previous turn, and the matching
    // unprocessed rows are abandoned so their inputs fall through to the
    // ordinary queue exactly once when their events drain. Admitted rows
    // stay: their intents may still sit in the FIFO for a later turn.
    // Watermark before the drain: steers registered after this point
    // land after the drain snapshot (another thread owns registration),
    // so abandonment must retain them regardless of admission state.
    let registered_after = ctrl_c_state.pending_steer_watermark();
    runtime.drain_rejected_steers();
    runtime.open_admission();
    ctrl_c_state.open_steering_window();
    // Admission alone does not mark a registry row (the outcome watcher
    // marks it when the Steer event drains, which can lag a turn), so
    // hand the abandonment every seq with a live admitted intent.
    let admitted_seqs: Vec<u64> = runtime
        .split_mut()
        .1
        .pending_follow_up_intents_snapshot()
        .iter()
        .filter_map(|intent| intent.client_id())
        .collect();
    ctrl_c_state.abandon_unadmitted_pending_steers(&admitted_seqs, registered_after);
    if next_turn_input.trim().is_empty() {
        return Ok(AdmissionFlow::ContinueLoop);
    }
    if let Some(emitter) = harness_emitter.as_ref() {
        use vtcode_core::exec::events::InputOrigin;
        let origin = if executing_approved_plan {
            InputOrigin::PlanApproval
        } else if crate::agent::runloop::unified::turn::is_internal_harness_follow_up(next_turn_input) {
            InputOrigin::Continuation
        } else if active_task_follow_up {
            InputOrigin::Correction
        } else {
            InputOrigin::User
        };
        let task_id = emitter.begin_task_turn(turn_id, next_turn_input, origin)?;
        if let Some(validator) = emitter.decision_validator() {
            tool_registry.set_decision_evidence_validator(validator);
        }
        tool_registry.set_harness_task(Some(task_id));
    }
    let (session_state, runtime_steering) = runtime.split_mut();
    let working_history = Arc::make_mut(&mut session_state.messages);
    let refused_turn_rollback =
        RefusedTurnRollback::capture(working_history, completed_turn_prompt_message_index, next_turn_input);
    Ok(AdmissionFlow::Proceed(Box::new(TurnPrepParts {
        working_history,
        runtime_steering,
        refused_turn_rollback,
    })))
}

/// Roll back a superseded goal turn and report the prep failure.
pub(super) fn reject_superseded_goal(
    refused_turn_rollback: &RefusedTurnRollback,
    working_history: &mut Vec<Message>,
    harness_emitter: &Option<HarnessEventEmitter>,
    reports_terminal: bool,
    handle: &InlineHandle,
) -> Result<()> {
    refused_turn_rollback.apply(working_history);
    emit_prep_failure(harness_emitter.as_ref(), reports_terminal, "goal changed or paused before turn admission")?;
    handle.set_activity_state(ActivityState::Idle);
    Ok(())
}

/// Check the required goal activation still matches the tracked goal.
/// Returns `false` when the turn must not proceed.
pub(super) async fn check_required_goal_activation(
    goal_tracker: &crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
    required_goal_activation: Option<uuid::Uuid>,
    refused_turn_rollback: &RefusedTurnRollback,
    working_history: &mut Vec<Message>,
    harness_emitter: &Option<HarnessEventEmitter>,
    reports_terminal: bool,
    handle: &InlineHandle,
) -> Result<bool> {
    if let Some(expected) = required_goal_activation
        && goal_tracker.lock().await.active_activation_id() != Some(expected)
    {
        reject_superseded_goal(refused_turn_rollback, working_history, harness_emitter, reports_terminal, handle)?;
        return Ok(false);
    }
    Ok(true)
}

/// Outcome of a stop-aware preparation wait.
pub(super) enum PreparationWait<T> {
    Completed(T),
    BreakLoop,
    ContinueLoop,
}

/// Stop-aware waiter replacing the old `preparation_wait!` macro: on stop it
/// rolls back the refused turn, reports the prep failure, and hands the
/// loop-flow decision back to the caller.
pub(super) struct PreparationWaiter<'a> {
    ctrl_c_state: &'a Arc<CtrlCState>,
    ctrl_c_notify: &'a Arc<Notify>,
    harness_emitter: &'a Option<HarnessEventEmitter>,
    reports_terminal: bool,
    refused_turn_rollback: &'a RefusedTurnRollback,
    handle: &'a InlineHandle,
    last_turn_result: &'a mut Option<RunLoopTurnLoopResult>,
    session_end_reason: &'a mut SessionEndReason,
}

impl<'a> PreparationWaiter<'a> {
    pub(super) fn new(
        ctrl_c_state: &'a Arc<CtrlCState>,
        ctrl_c_notify: &'a Arc<Notify>,
        harness_emitter: &'a Option<HarnessEventEmitter>,
        reports_terminal: bool,
        refused_turn_rollback: &'a RefusedTurnRollback,
        handle: &'a InlineHandle,
        last_turn_result: &'a mut Option<RunLoopTurnLoopResult>,
        session_end_reason: &'a mut SessionEndReason,
    ) -> Self {
        Self {
            ctrl_c_state,
            ctrl_c_notify,
            harness_emitter,
            reports_terminal,
            refused_turn_rollback,
            handle,
            last_turn_result,
            session_end_reason,
        }
    }

    pub(super) async fn wait<T>(
        &mut self,
        working_history: &mut Vec<Message>,
        future: impl Future<Output = T>,
    ) -> Result<PreparationWait<T>> {
        match crate::agent::runloop::unified::stop_requests::await_with_stop(
            self.ctrl_c_state,
            self.ctrl_c_notify,
            future,
        )
        .await
        {
            Some(value) => Ok(PreparationWait::Completed(value)),
            None => {
                if !self.reports_terminal {
                    self.refused_turn_rollback.apply(working_history);
                }
                emit_prep_failure(
                    self.harness_emitter.as_ref(),
                    self.reports_terminal,
                    "turn cancelled during preparation",
                )?;
                // Preparation has not admitted tools. Keep the user's
                // request as a draft, and require a new submission.
                self.handle
                    .set_placeholder(Some(vtcode_config::constants::ui::CHAT_INPUT_PLACEHOLDER_INTERRUPTED.to_owned()));
                self.handle.set_activity_state(ActivityState::Idle);
                *self.last_turn_result = Some(RunLoopTurnLoopResult::Cancelled);
                if self.ctrl_c_state.is_exit_requested() {
                    *self.session_end_reason = SessionEndReason::Exit;
                    return Ok(PreparationWait::BreakLoop);
                }
                self.ctrl_c_state.mark_cancel_handled();
                *self.session_end_reason = SessionEndReason::Cancelled;
                Ok(PreparationWait::ContinueLoop)
            }
        }
    }
}

/// How the checkpoint-and-notes stage ends.
pub(super) enum CheckpointNotesFlow {
    ContinueLoop,
    BreakLoop,
    Proceed {
        prompt_checkpoint_lease: Option<PromptCheckpointLease>,
        transient_system_notes: Vec<String>,
        peer_delivery: super::super::super::super::support::PeerMessageDelivery,
    },
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins checkpoint lease and transient-note inputs"
)]
pub(super) async fn prepare_checkpoint_and_notes(
    waiter: &mut PreparationWaiter<'_>,
    working_history: &mut Vec<Message>,
    checkpoint_manager: &Option<vtcode_core::core::agent::snapshots::SnapshotManager>,
    handle: &InlineHandle,
    completed_turn_prompt_message_index: Option<usize>,
    next_checkpoint_turn: &mut usize,
    next_turn_input: &str,
    tool_registry: &ToolRegistry,
    harness_emitter: &Option<HarnessEventEmitter>,
    renderer: &mut AnsiRenderer,
    required_goal_activation: Option<uuid::Uuid>,
    reports_terminal: bool,
    refused_turn_rollback: &RefusedTurnRollback,
    config: &CoreAgentConfig,
    agent_touched_paths: &BTreeSet<PathBuf>,
    turn_progress: &ProgressGuard,
) -> Result<CheckpointNotesFlow> {
    let workspace_buf = config.workspace.clone();
    let touched_clone = agent_touched_paths.clone();
    let dirty_worktree_task =
        tokio::task::spawn_blocking(move || build_unrelated_dirty_worktree_note(&workspace_buf, &touched_clone));
    let checkpoint_started_at = Instant::now();
    // Disabled checkpoints skip the lease entirely: no lock, no capture, and
    // the turn proceeds exactly like a checkpoint-less session.
    let prompt_checkpoint_lease = if let Some(manager) = checkpoint_manager.as_ref().filter(|manager| manager.enabled())
    {
        handle.set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::SavingCheckpoint);
        let prefix = completed_turn_prompt_message_index
            .unwrap_or(working_history.len())
            .min(working_history.len());
        let conversation: Vec<_> = working_history[..prefix].iter().map(SessionMessage::from).collect();
        let session_id = tool_registry.harness_context_snapshot().session_id;
        let lease_result = match waiter
            .wait(
                working_history,
                manager.begin_prompt_with_cancellation(
                    *next_checkpoint_turn,
                    &session_id,
                    next_turn_input,
                    &conversation,
                    CancellationToken::new(),
                ),
            )
            .await?
        {
            PreparationWait::Completed(result) => result,
            PreparationWait::BreakLoop => return Ok(CheckpointNotesFlow::BreakLoop),
            PreparationWait::ContinueLoop => return Ok(CheckpointNotesFlow::ContinueLoop),
        };
        match lease_result {
            Ok(Some(lease)) => {
                if let Some(emitter) = harness_emitter.as_ref() {
                    let detail = match lease.skipped_paths().filter(|skipped| !skipped.is_empty()) {
                        Some(skipped) => {
                            format!("Before prompt {next_checkpoint_turn} snapshot saved ({} skipped)", skipped.total)
                        }
                        None => format!("Before prompt {next_checkpoint_turn} snapshot saved"),
                    };
                    let _ = emitter.emit(harness_event(
                        vtcode_core::exec::events::HarnessEventKind::SnapshotCreated,
                        Some(detail),
                        None,
                        None,
                        None,
                    ));
                }
                if let Some(skipped) = lease.skipped_paths().filter(|skipped| !skipped.is_empty()) {
                    tracing::warn!(skipped = %skipped.summary(), "Checkpoint skipped paths; turn proceeds degraded");
                    let _ = renderer.line(MessageStyle::Warning, &skipped_paths_turn_warning(skipped));
                }
                *next_checkpoint_turn = next_checkpoint_turn.saturating_add(1);
                Some(lease)
            }
            // Cooperative cancellation: retain the prompt and retry rather
            // than dropping the user's request.
            Ok(None) => {
                // Drain the independent worker before retrying this prompt.
                let _ = match waiter.wait(working_history, dirty_worktree_task).await? {
                    PreparationWait::Completed(joined) => joined,
                    PreparationWait::BreakLoop => return Ok(CheckpointNotesFlow::BreakLoop),
                    PreparationWait::ContinueLoop => return Ok(CheckpointNotesFlow::ContinueLoop),
                };
                tracing::debug!("Checkpoint preparation cancelled; prompt retained in input");
                let _ = renderer.line(MessageStyle::Info, "Prompt kept — checkpoint cancelled. Retry when ready.");
                if reports_terminal {
                    restore_kept_prompt(working_history, handle, completed_turn_prompt_message_index, next_turn_input);
                } else {
                    refused_turn_rollback.apply(working_history);
                    handle.set_activity_state(ActivityState::Idle);
                }
                if required_goal_activation.is_some() {
                    emit_prep_failure(
                        harness_emitter.as_ref(),
                        reports_terminal,
                        "goal turn checkpoint preparation did not complete",
                    )?;
                }
                return Ok(CheckpointNotesFlow::ContinueLoop);
            }
            // Deterministic failures (storage, capture, worker) carry no
            // concurrent writer, so the turn proceeds without rewind for it
            // instead of wedging the session. The counter stays: no record
            // was written, so the turn-end snapshot keeps this turn's number.
            Err(err) if checkpoint_failure_is_recoverable(classify_begin_prompt_error(&err)) => {
                tracing::warn!(error = %err, "Checkpoint unavailable; proceeding without rewind for this turn");
                let _ = renderer.line(MessageStyle::Warning, &degraded_checkpoint_warning(&err));
                None
            }
            Err(err) => {
                // Drain the independent worker before retrying this prompt.
                let _ = match waiter.wait(working_history, dirty_worktree_task).await? {
                    PreparationWait::Completed(joined) => joined,
                    PreparationWait::BreakLoop => return Ok(CheckpointNotesFlow::BreakLoop),
                    PreparationWait::ContinueLoop => return Ok(CheckpointNotesFlow::ContinueLoop),
                };
                tracing::warn!(error = %err, "Checkpoint unavailable; prompt retained in input");
                let message = checkpoint_unavailable_notice(&err);
                let _ = renderer.line(MessageStyle::Info, &message);
                if reports_terminal {
                    restore_kept_prompt(working_history, handle, completed_turn_prompt_message_index, next_turn_input);
                } else {
                    refused_turn_rollback.apply(working_history);
                    handle.set_activity_state(ActivityState::Idle);
                }
                if required_goal_activation.is_some() {
                    emit_prep_failure(
                        harness_emitter.as_ref(),
                        reports_terminal,
                        "goal turn checkpoint preparation did not complete",
                    )?;
                }
                return Ok(CheckpointNotesFlow::ContinueLoop);
            }
        }
    } else {
        None
    };
    tracing::debug!(target: "vtcode.response_latency", operation_id = turn_progress.operation().id(),
                checkpoint_ms = checkpoint_started_at.elapsed().as_secs_f64() * 1000.0, "checkpoint preparation complete");
    handle.set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::PreparingContext);
    let unrelated_dirty_note = match match waiter.wait(working_history, dirty_worktree_task).await? {
        PreparationWait::Completed(joined) => joined,
        PreparationWait::BreakLoop => return Ok(CheckpointNotesFlow::BreakLoop),
        PreparationWait::ContinueLoop => return Ok(CheckpointNotesFlow::ContinueLoop),
    } {
        Ok(Ok(Some(note))) => Some(note),
        Ok(Err(err)) => {
            tracing::warn!(
                error = %err,
                "Failed to inspect unrelated dirty worktree entries before turn"
            );
            None
        }
        Err(error) => {
            tracing::warn!(%error, "Dirty worktree inspection worker failed");
            None
        }
        Ok(Ok(None)) => None,
    };
    let (transient_system_notes, peer_delivery) = match waiter
        .wait(
            working_history,
            prepare_transient_turn_notes(config.workspace.as_path(), tool_registry, unrelated_dirty_note),
        )
        .await?
    {
        PreparationWait::Completed(pair) => pair,
        PreparationWait::BreakLoop => return Ok(CheckpointNotesFlow::BreakLoop),
        PreparationWait::ContinueLoop => return Ok(CheckpointNotesFlow::ContinueLoop),
    };
    Ok(CheckpointNotesFlow::Proceed {
        prompt_checkpoint_lease,
        transient_system_notes,
        peer_delivery,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins admitted-turn state mutated in place"
)]
pub(super) async fn apply_admitted_turn_state(
    goal_tracker: &crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
    required_goal_activation: Option<uuid::Uuid>,
    automatic_goal_limit: Option<u8>,
    renderer: &mut AnsiRenderer,
    harness_emitter: &Option<HarnessEventEmitter>,
    refused_turn_rollback: &RefusedTurnRollback,
    working_history: &mut Vec<Message>,
    reports_terminal: bool,
    handle: &InlineHandle,
    tool_registry: &ToolRegistry,
    executing_approved_plan: bool,
    next_turn_input: &str,
    active_task_follow_up: bool,
    plan_session: &mut PlanningWorkflowSessionState,
    pending_background_completions: &mut PendingBackgroundCompletions,
    pending_matrix_note: &mut Option<String>,
    pending_monitor_note: &mut Option<String>,
    transient_system_notes: &mut Vec<String>,
    peer_delivery: &super::super::super::super::support::PeerMessageDelivery,
    config: &CoreAgentConfig,
    thread_id: &str,
    turn_id: &str,
    turn_progress: &ProgressGuard,
    preparation_started_at: Instant,
) -> Result<bool> {
    if !super::super::goal_loop::admit_goal_turn(
        goal_tracker,
        required_goal_activation,
        automatic_goal_limit,
        renderer,
        harness_emitter.as_ref(),
    )
    .await
    {
        reject_superseded_goal(refused_turn_rollback, working_history, harness_emitter, reports_terminal, handle)?;
        return Ok(true);
    }
    // Apply request-scoped state only after the prepared input is admitted.
    if !crate::agent::runloop::unified::turn::is_internal_harness_follow_up(next_turn_input) {
        tool_registry.begin_tracker_request(
            executing_approved_plan
                || crate::agent::runloop::unified::turn::context::tracker_request_explicitly_adopts(next_turn_input),
        );
    }
    let user_revision = !executing_approved_plan
        && !crate::agent::runloop::unified::turn::is_internal_harness_follow_up(next_turn_input)
        && (!active_task_follow_up
            || working_history.last().is_some_and(|message| {
                message.metadata.as_ref().and_then(|metadata| metadata.source()) == Some("user_input")
            }));
    if user_revision
        && tool_registry.is_planning_active()
        && crate::agent::runloop::unified::planning_workflow::recovery_state::begin_user_revision(
            &mut plan_session.recovery,
        )
        && let Some(emitter) = harness_emitter.as_ref()
    {
        emitter
            .persist_checkpoint(&crate::agent::runloop::unified::planning_workflow::recovery_state::checkpoint_event(
                &plan_session.recovery,
                thread_id,
                turn_id,
            ))
            .await?;
    }
    // An explicit user turn after a terminal plan rejection rearms the
    // validation-repair budget. Planning mode parks recovery in
    // AwaitingInput/AwaitingApproval; execution mode (no recovery cycle)
    // sets a one-shot pending flag. Internal follow-ups must not consume
    // the rearm, so the pending flag is taken last for short-circuiting.
    let planning_retry_ready = tool_registry.is_planning_active()
        && matches!(
            plan_session.recovery.outcome,
            vtcode_core::exec::events::planning::PlanningOutcome::AwaitingInput
                | vtcode_core::exec::events::planning::PlanningOutcome::AwaitingApproval
        );
    if !active_task_follow_up
        && !crate::agent::runloop::unified::turn::is_internal_harness_follow_up(next_turn_input)
        && (planning_retry_ready || plan_session.take_execution_plan_rejection_pending())
    {
        plan_session.begin_explicit_recovery_cycle_for_user_input();
        if tool_registry.is_planning_active() {
            crate::agent::runloop::unified::planning_workflow::recovery_state::record_clarification(
                &mut plan_session.recovery,
                next_turn_input,
                false,
            );
        }
    }
    let mut completion_note = pending_background_completions.take_transient_note();
    if let Some(note) = completion_note.as_mut()
        && let Some(controller) = tool_registry.subagent_controller()
        && let Some(awaited) = controller.awaited_agents_note().await
    {
        note.push_str(&awaited);
    }
    let wake_notes = [completion_note, pending_matrix_note.take(), pending_monitor_note.take()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if !wake_notes.is_empty() {
        let before_peer_note = transient_system_notes
            .len()
            .saturating_sub(usize::from(peer_delivery.note.is_some()));
        transient_system_notes.insert(before_peer_note, wake_notes.join("\n"));
    }
    working_history.extend(transient_system_notes.iter().cloned().map(Message::system));
    // Ack only after admission: a stop accepted between preparation and this
    // extend leaves the mail queued for redelivery instead of losing it.
    let received = ack_peer_messages(
        config.workspace.as_path(),
        &tool_registry.harness_context_snapshot().session_id,
        &peer_delivery.pending,
    );
    if let Some(emitter) = harness_emitter.as_ref() {
        use vtcode_core::exec::events::HarnessEventKind;
        for receipt in &received {
            let _ = emitter.emit(harness_session_message_event(
                HarnessEventKind::SessionMessageReceived,
                Some(format!("{} from session {}", receipt.kind_label, receipt.peer_session)),
                Some(receipt.peer_session.clone()),
                Some(receipt.message_id.clone()),
            ));
        }
        for expired_id in &peer_delivery.expired_ids {
            let _ = emitter.emit(harness_session_message_event(
                HarnessEventKind::SessionMessageExpired,
                Some("peer message expired before delivery".to_string()),
                None,
                Some(expired_id.clone()),
            ));
        }
    }
    tracing::debug!(target: "vtcode.response_latency", operation_id = turn_progress.operation().id(),
                preparation_ms = preparation_started_at.elapsed().as_secs_f64() * 1000.0,
                accepted_to_prepared_ms = turn_progress.operation().started_at().elapsed().as_secs_f64() * 1000.0,
                "turn preparation complete");
    Ok(false)
}
