//! One session iteration of the unified agent loop: setup, turns, teardown.
//!
//! `run_single_agent_loop_unified_impl` owns the outer `loop` plus the state
//! that outlives a single session (resume handoffs and `/new` restarts).
//! Setup hands a [`Session`] to the turn loop, and every phase borrows it.

use std::ops::ControlFlow;

use super::super::harness;
use super::*;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::model_switch_compaction::{ResumedRouteContext, settle_resumed_route};
use crate::agent::runloop::unified::state::ActiveTurn;
use crate::agent::runloop::unified::stop_requests::{allows_auto_resume, stop_outcome};
use crate::agent::runloop::unified::turn::SteeredImageInput;
use crate::agent::runloop::unified::turn::session::interaction_loop::{self, InteractionOutcome};
use crate::agent::runloop::unified::turn::turn_loop::TurnLoopOutcome;

mod corrective;
mod goal_loop;
mod initialization;
mod outcome;
mod plan_handoff;
mod resume;
mod setup;
mod turn_prep;

/// Cross-iteration state owned by the unified loop, borrowed for one session.
///
/// Borrowed rather than owned: the loop keeps ownership of every value, so
/// drop order and lifetimes stay exactly where the facade put them.
pub(super) struct SessionLoopState<'a> {
    pub(super) config: &'a mut CoreAgentConfig,
    pub(super) session_skip_confirmations: &'a mut bool,
    pub(super) resume_state: &'a mut Option<ResumeSession>,
    pub(super) config_watcher: &'a mut SimpleConfigWatcher,
    pub(super) vt_cfg: &'a mut Option<VTCodeConfig>,
    pub(super) pending_session_start_trigger: &'a mut Option<SessionStartTrigger>,
    pub(super) next_session_primary_agent: &'a mut Option<String>,
    pub(super) steering_receiver: &'a mut Option<mpsc::UnboundedReceiver<SteeringMessage>>,
    pub(super) host_session: &'a mut Option<InlineSession>,
    pub(super) event_sender: Option<vtcode_desktop_protocol::LiveEventSender>,
    pub(super) stop_slot: Option<crate::agent::runloop::unified::stop_requests::StopHandleSlot>,
    pub(super) terminal_enabled: bool,
    pub(super) skip_confirmations: bool,
    pub(super) full_auto: bool,
    pub(super) primary_agent_explicitly_configured: bool,
    pub(super) planning_entry_source: PlanningEntrySource,
}

/// Why a phase ended its turn early. Phases return it as the error, so `?`
/// carries every early exit to the loop.
enum TurnExit {
    NextTurn,
    EndSession,
    Failed(anyhow::Error),
}

type Phase<T = ()> = Result<T, TurnExit>;

impl From<anyhow::Error> for TurnExit {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(error)
    }
}

/// What started a turn.
#[derive(Clone, Copy)]
enum TurnOrigin {
    User,
    ApprovedPlan,
    /// A queued follow-up of the running task.
    FollowUp,
    /// An automatic turn of this goal activation.
    Goal(uuid::Uuid),
}

impl TurnOrigin {
    fn is_follow_up(self) -> bool {
        matches!(self, Self::FollowUp | Self::Goal(_))
    }
}

/// The request one turn answers.
struct TurnInput {
    text: String,
    /// Where the prompt sits in the history, if known.
    prompt_message_index: Option<usize>,
    origin: TurnOrigin,
    required_goal_activation: Option<uuid::Uuid>,
    goal_turn: goal_loop::GoalTurn,
}

impl TurnInput {
    /// Whether a turn that fails before it starts must still be reported. A
    /// goal follow-up nobody typed disappears without a trace.
    fn reports_terminal(&self) -> bool {
        self.required_goal_activation.is_none() || !self.origin.is_follow_up()
    }
}

/// Once canonical persistence is open, a session that ends on an error must
/// still publish its terminal events and drain the sink.
async fn finish_on_error<T>(emitter: Option<&HarnessEventEmitter>, result: Result<T>) -> Result<T> {
    if result.is_err()
        && let Some(emitter) = emitter
    {
        emitter.finish_after_unexpected_exit().await;
    }
    result
}

/// Run one session iteration: critical setup, interaction loop, teardown.
///
/// [`ControlFlow::Continue`] restarts the unified loop (resume handoff or
/// `/new`); [`ControlFlow::Break`] ends it.
pub(super) async fn run_session_iteration(state: SessionLoopState<'_>) -> Result<ControlFlow<()>> {
    let Some(mut session) = setup::run_session_setup(state).await? else {
        return Ok(ControlFlow::Break(()));
    };
    let s = &mut *session;
    if !s.startup_update_requested_restart {
        let result = run_turns(s).await;
        finish_on_error(s.harness_emitter.as_ref(), result).await?;
    }
    let flow = session_teardown::run_session_tail(s).await?;
    if let Some(resumed) = s.resumed_config.take() {
        *s.config = resumed;
        crate::agent::agents::apply_runtime_overrides(s.vt_cfg.as_mut(), s.config);
    }
    Ok(flow)
}

async fn run_turns(s: &mut Session<'_>) -> Result<()> {
    // Held between interaction loops, so that clicks take the live lane.
    let mut parked = None;
    loop {
        match run_turn(s, &mut parked).await {
            Ok(()) | Err(TurnExit::NextTurn) => {}
            Err(TurnExit::EndSession) => return Ok(()),
            Err(TurnExit::Failed(error)) => return Err(error),
        }
    }
}

/// Wait for one request, run it, and apply its outcome.
async fn run_turn(s: &mut Session<'_>, parked: &mut Option<ActiveTurn>) -> Phase {
    turn_prep::end_steering(s);
    let executing_approved_plan = std::mem::take(&mut s.approved_plan_execution_turn);
    if executing_approved_plan {
        plan_handoff::restore_execution_boundary(s).await?;
    }
    sync_subagent_matrix(s).await;
    queue_background_continuation(s);

    let (origin, outcome) = next_interaction(s, parked).await?;
    *parked = Some(s.ctrl_c_state.begin_turn());
    // User-driven mode switches are applied inside the interaction loop.
    // Capture them before any turn outcome can block or hand off so an archive
    // resume never falls back to Duck/Plan.
    s.persist_primary_agent();
    if std::mem::take(&mut s.input_status_state.is_blocked) {
        s.handle.set_placeholder(s.default_placeholder.clone());
        s.handle.set_activity_state(ActivityState::Idle);
    }
    let progress = s
        .handle
        .resume_progress(vtcode_commons::ui_protocol::ProgressPhase::PreparingContext);
    let preparation_started_at = Instant::now();
    let origin = if executing_approved_plan {
        TurnOrigin::ApprovedPlan
    } else {
        origin
    };
    let input = accept_outcome(s, origin, outcome).await?;

    let prepared = turn_prep::prepare_turn(s, &input, &progress, preparation_started_at).await?;
    let ran = run_request(s, &input, progress).await;
    outcome::finish_turn(s, &input, &prepared, ran).await
}

/// Give subagents the current history, and show the matrix they work through.
async fn sync_subagent_matrix(s: &mut Session<'_>) {
    let Some(controller) = s.tool_registry.subagent_controller() else {
        return;
    };
    controller.set_parent_messages(&s.runtime.state.messages).await;
    if let Some(projection) = controller.matrix_tracker_projection().await {
        let revision = (
            projection["matrix_id"].as_str().unwrap_or_default().to_owned(),
            projection["revision"].as_u64().unwrap_or_default(),
        );
        if s.displayed_matrix_revision.as_ref() != Some(&revision) {
            let (rows, statuses, current) = crate::agent::runloop::tool_output::tracker_panel_rows(&projection);
            s.handle.update_task_panel_with_statuses(
                rows,
                statuses,
                current,
                crate::agent::runloop::tool_output::tracker_panel_metadata(&projection),
            );
            s.displayed_matrix_revision = Some(revision);
        }
    }
    if let Some(snapshot) = controller.take_matrix_completion() {
        s.pending_matrix_note = Some(format!(
            "Authoritative matrix completion: {} is {:?}. Use matrix status for task outcomes and verification evidence before reporting results.",
            snapshot.spec.id, snapshot.lifecycle
        ));
    }
}

/// Queue the turn that reports finished background work, a completed matrix,
/// or a monitor match, unless the user's own input runs first.
fn queue_background_continuation(s: &mut Session<'_>) {
    s.pending_background_completions.observe_terminal_exec_results(&s.tool_registry);
    let user_input_waits = s.has_user_input();
    let follow_up_waits = s.runtime.has_pending_follow_up_inputs();
    let completion = s
        .pending_background_completions
        .should_schedule_continuation(user_input_waits, follow_up_waits);
    let noted = s.pending_matrix_note.is_some() || s.pending_monitor_note.is_some();
    if stop_outcome(&s.ctrl_c_state).is_some()
        || matches!(s.last_turn_result, Some(RunLoopTurnLoopResult::Cancelled | RunLoopTurnLoopResult::Exit))
        || !(completion || noted && !user_input_waits && !follow_up_waits)
    {
        return;
    }
    // Monitor-only wake gets its own prompt: the commands are still running, so
    // the completion prompt's "do not poll those completed tasks" would mislead
    // the model.
    let prompt = if completion || s.pending_matrix_note.is_some() {
        background_completion_continuation_prompt()
    } else {
        monitor_continuation_prompt()
    };
    match s.runtime.try_queue_synthetic_follow_up_input(prompt) {
        Ok(()) if completion => s.pending_background_completions.mark_continuation_queued(),
        Ok(()) => {}
        Err(error) => tracing::warn!(%error, "Unable to queue background completion continuation"),
    }
}

/// Take the next request: an approved plan, a goal turn, a queued follow-up,
/// or whatever the user does at the prompt.
async fn next_interaction(
    s: &mut Session<'_>,
    parked: &mut Option<ActiveTurn>,
) -> Result<(TurnOrigin, InteractionOutcome)> {
    let can_resume = allows_auto_resume(&s.ctrl_c_state);
    let user_input_waits = s.has_user_input();
    let goal = goal_loop::admit_pending_goal_continuation(goal_loop::PendingGoalAdmission {
        pending: &mut s.pending_goal_continuation,
        session_stats: &mut s.session_stats,
        can_resume,
        pending_approved_plan_execution_input: s.pending_approved_plan_execution_input,
        user_input_waits,
        tool_registry: &s.tool_registry,
        goal_tracker: &s.goal_tracker,
        runtime: &mut s.runtime,
        ctrl_c_state: &s.ctrl_c_state,
        vt_cfg: s.vt_cfg.as_ref(),
    })
    .await;
    drop(parked.take());
    if s.pending_approved_plan_execution_input && can_resume {
        // An approved-plan handoff is an internal state transition, not
        // ordinary user steering. Consume it directly so a full or reordered
        // steering FIFO cannot leave the newly selected build agent waiting for
        // another `continue`.
        s.pending_approved_plan_execution_input = false;
        let (input, index) = append_approved_plan_execution_input(&mut s.runtime);
        return Ok((TurnOrigin::User, goal_loop::continue_outcome(input, Some(index))));
    }
    if let Some((input, activation)) = goal {
        return Ok((TurnOrigin::Goal(activation), goal_loop::continue_outcome(input, None)));
    }
    let events_empty = s.session.events.is_empty();
    if goal_loop::prepare_follow_up_pop(&mut s.runtime, &s.ctrl_c_state, can_resume, events_empty)
        && let Some(delivered) = s.runtime.pop_follow_up_for_turn()
    {
        s.ctrl_c_state.retire_delivered_follow_up(delivered.client_id, &s.handle);
        let images = SteeredImageInput::new(s.config, s.provider_client.as_ref(), &s.ctrl_c_state, &s.ctrl_c_notify);
        let outcome =
            goal_loop::delivered_follow_up_outcome(&mut s.runtime, &mut s.renderer, images, delivered.text).await;
        return Ok((TurnOrigin::FollowUp, outcome));
    }
    Ok((TurnOrigin::User, interaction_loop::run_interaction_loop(s).await?))
}

/// Turn what the prompt produced into the input of a turn.
async fn accept_outcome(s: &mut Session<'_>, origin: TurnOrigin, outcome: InteractionOutcome) -> Phase<TurnInput> {
    let (origin, text, prompt_message_index) = match outcome {
        InteractionOutcome::Exit { reason } => {
            s.session_end_reason = reason;
            return Err(TurnExit::EndSession);
        }
        InteractionOutcome::Resume { resume_session } => {
            let metadata = &resume_session.snapshot().metadata;
            s.resumed_config =
                resume::restore_in_chat_resume_route(s.config, s.vt_cfg.as_ref(), metadata, &mut s.renderer).await?;
            *s.resume_state = Some(*resume_session);
            s.session_end_reason = SessionEndReason::Completed;
            return Err(TurnExit::EndSession);
        }
        InteractionOutcome::BackgroundCompletionReady | InteractionOutcome::DirectToolHandled => {
            return Err(TurnExit::NextTurn);
        }
        InteractionOutcome::DirectBackgroundToolHandled { completion_identity } => {
            s.pending_background_completions
                .suppress_autonomous_continuation(completion_identity);
            return Err(TurnExit::NextTurn);
        }
        InteractionOutcome::Continue { input, prompt_message_index, turn_id } => {
            s.turn_id = turn_id;
            (origin, input, prompt_message_index)
        }
        InteractionOutcome::PlanApproved { target } => {
            let (input, prompt_message_index) = plan_handoff::start_approved_plan(s, target).await?;
            (TurnOrigin::ApprovedPlan, input, prompt_message_index)
        }
    };
    s.handle.set_turn_active(true);
    let session_id = s.harness_session_id();
    let route = ResumedRouteContext {
        config: s.config,
        vt_cfg: s.vt_cfg.as_ref(),
        provider: s.provider_client.as_ref(),
        renderer: &mut s.renderer,
        handle: &s.handle,
        ctrl_c_state: &s.ctrl_c_state,
        ctrl_c_notify: &s.ctrl_c_notify,
        history: s.runtime.state.messages_mut(),
        session_stats: &mut s.session_stats,
        context_manager: &mut s.context_manager,
        session_archive: &mut s.session_archive,
        session_id: &session_id,
        thread_id: &s.turn_run_id.0,
        lifecycle_hooks: s.lifecycle_hooks.as_ref(),
        harness_emitter: s.harness_emitter.as_ref(),
    };
    let prompt_message_index = settle_resumed_route(route, prompt_message_index).await?;
    let admitted = match origin {
        TurnOrigin::Goal(activation) => Some(activation),
        TurnOrigin::User | TurnOrigin::ApprovedPlan | TurnOrigin::FollowUp => None,
    };
    let (required_goal_activation, running_goal) = goal_loop::turn_activations(admitted, &s.goal_tracker, &text).await;
    Ok(TurnInput {
        goal_turn: goal_loop::GoalTurn::new(running_goal, &text),
        text,
        prompt_message_index,
        origin,
        required_goal_activation,
    })
}

/// A turn that ran, before its outcome touches the session.
struct RanTurn {
    outcome: TurnLoopOutcome,
    goal_turn: goal_loop::GoalTurn,
    cross_turn_warning: Option<String>,
    started_at: Instant,
    history_snapshot_bytes: usize,
}

async fn run_request(s: &mut Session<'_>, input: &TurnInput, progress: vtcode_ui::tui::app::ProgressGuard) -> RanTurn {
    let started_at = Instant::now();
    let history_snapshot_bytes = estimate_history_bytes(&s.runtime.state.messages);
    let planning_active = s.tool_registry.is_planning_active();
    s.tool_registry.begin_patch_recovery_turn();
    let mut harness_state = HarnessTurnState::new(
        TurnRunId(s.turn_run_id.0.clone()),
        TurnId(s.turn_id.clone()),
        s.harness_config.max_tool_wall_clock_secs,
        s.harness_config.max_tool_retries,
    );
    harness_state.set_approved_plan_execution(matches!(input.origin, TurnOrigin::ApprovedPlan));
    harness_state.goal.bind(input.goal_turn.activation);

    let primary_agent = s.active_primary_agent.active().clone();
    let skip_confirmations = s.skips_confirmations();
    let mut auto_finish_planning_attempted = false;
    let mut turn_metadata_cache = None;
    let turn_ctx = s.turn_context(
        &mut harness_state,
        &mut auto_finish_planning_attempted,
        &mut turn_metadata_cache,
        skip_confirmations,
    );
    let result = crate::agent::runloop::unified::turn::run_turn_loop(turn_ctx).await;
    s.handle.set_turn_active(false);

    // Prompt overlays can receive queued mode events while the turn owns the
    // input surface. Restore the write-capable agent selected at prompt time
    // before handling the turn outcome; legitimate handoffs are applied later
    // from the explicit outcome, not through leaked UI input.
    if s.active_primary_agent.active() != &primary_agent {
        s.active_primary_agent.restore_snapshot(primary_agent);
    }
    let cross_turn_warning = s.cross_turn_tracker.seal_turn_with_progress(
        &harness_state
            .seen_successful_readonly_signatures
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
        &harness_state.recently_written_files,
        harness_state.last_admitted_shell_command_signature.as_deref(),
        harness_state.last_failed_shell_key(),
        harness_state.has_out_of_band_tool_progress(),
        planning_active,
    );
    drop(progress);
    RanTurn {
        outcome: match result {
            Ok(outcome) => outcome,
            // Keep the authoritative turn state even though the turn loop
            // failed before it could construct a normal outcome.
            Err(error) => {
                report_turn_error(s, &error);
                TurnLoopOutcome {
                    turn_diagnostics: harness_state.snapshot_turn_diagnostics(Default::default(), 0),
                    ..TurnLoopOutcome::new(RunLoopTurnLoopResult::Aborted)
                }
            }
        },
        goal_turn: input.goal_turn.finished(harness_state.goal),
        cross_turn_warning,
        started_at,
        history_snapshot_bytes,
    }
}

fn report_turn_error(s: &mut Session<'_>, error: &anyhow::Error) {
    use vtcode_commons::program_status::{ProgramState, ProgramStatusUpdate};

    crate::agent::runloop::unified::status_line::clear_input_status(&s.handle, &mut s.input_status_state);
    s.handle.set_activity_state(ActivityState::Idle);
    let _ = s.renderer.line_if_not_empty(MessageStyle::Output);
    s.handle.program_status(ProgramStatusUpdate::Outcome(ProgramState::Error));
    tracing::error!("Turn execution error: {error}");
    let _ = s.renderer.line(MessageStyle::Error, &format!("Error: {error}"));
}
