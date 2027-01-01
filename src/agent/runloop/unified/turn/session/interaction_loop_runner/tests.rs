use super::planning_model::{PlanningModelSelection, planning_model_selection, queue_planning_model_recovery};
use super::*;
use crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState;
use vtcode_core::core::agent::runtime::RuntimeSteering;
use vtcode_core::exec::events::planning::PlanningOutcome;
use vtcode_ui::tui::app::SubmittedInput;

#[test]
fn matrix_only_completion_returns_to_orchestration_at_the_idle_boundary() {
    assert!(matches!(
        idle_completion_outcome(&InlineLoopAction::Continue, 0, true),
        Some(InteractionOutcome::BackgroundCompletionReady)
    ));
    assert!(idle_completion_outcome(&InlineLoopAction::Continue, 0, false).is_none());
    assert!(matches!(
        idle_completion_outcome(&InlineLoopAction::Continue, 2, false),
        Some(InteractionOutcome::BackgroundCompletionReady)
    ));
}

#[test]
fn matrix_completion_preserves_user_input_and_exit_precedence() {
    for action in [
        InlineLoopAction::Submit(SubmittedInput::new("user steering", vec![])),
        InlineLoopAction::Outcome(InteractionOutcome::Exit { reason: SessionEndReason::Exit }),
    ] {
        assert!(idle_completion_outcome(&action, 2, true).is_none());
    }
}

fn pending_planning_model_selection() -> PlanningWorkflowSessionState {
    let mut state = PlanningWorkflowSessionState::default();
    state.recovery.research_closed = true;
    state.recovery.requests_used = 3;
    state.recovery.outcome = PlanningOutcome::AwaitingInput;
    state.recovery.model_selection_pending = true;
    state.model_picker_opened = true;
    state
}

#[test]
fn planning_model_selection_requires_explicit_acceptance_even_when_configuration_changes() {
    let mut state = pending_planning_model_selection();
    // Different human/canonical provider labels and a changed model cannot
    // stand in for acceptance; neither is an input to this transition.
    state.recovery.provider = "Merge Gateway".into();
    state.recovery.model = "old-model".into();
    assert_eq!(planning_model_selection(&mut state, true, false), PlanningModelSelection::Waiting);
    assert_eq!(state.recovery.requests_used, 3);
    assert_eq!(state.recovery.cycle, 0);
    assert!(state.recovery.model_selection_pending);
}

#[test]
fn planning_same_model_acceptance_starts_exactly_one_bounded_cycle() {
    let mut state = pending_planning_model_selection();
    let mut stats = crate::agent::runloop::unified::state::SessionStats::default();
    assert!(!stats.take_accepted_model_selection());
    stats.record_accepted_model_selection();
    assert_eq!(
        planning_model_selection(&mut state, false, stats.take_accepted_model_selection()),
        PlanningModelSelection::Accepted
    );
    assert!(!stats.take_accepted_model_selection(), "acceptance is consumed once");
    assert_eq!(state.recovery.cycle, 1);
    assert_eq!(state.recovery.requests_used, 0);
    assert!(state.recovery.research_closed);
    assert!(!state.recovery.model_selection_pending && !state.model_picker_opened);
    assert_eq!(planning_model_selection(&mut state, false, false), PlanningModelSelection::Waiting);
    assert_eq!(state.recovery.cycle, 1);
}

#[test]
fn planning_cancelled_or_unavailable_picker_stays_idle_without_replenishing_requests() {
    let mut state = pending_planning_model_selection();
    assert_eq!(planning_model_selection(&mut state, false, false), PlanningModelSelection::Dismissed);
    assert_eq!(state.recovery.requests_used, 3);
    assert_eq!(state.recovery.cycle, 0);
    assert_eq!(state.recovery.outcome, PlanningOutcome::AwaitingInput);
    assert!(!state.recovery.model_selection_pending && !state.model_picker_opened);
}

#[test]
fn planning_model_selection_queue_failure_restores_input_handoff_and_preserves_existing_queue() {
    use vtcode_core::core::agent::steering::{MAX_OVERFLOW_FOLLOW_UP_INTENTS, MAX_QUEUED_FOLLOW_UP_INTENTS};
    let mut state = pending_planning_model_selection();
    assert_eq!(planning_model_selection(&mut state, false, true), PlanningModelSelection::Accepted);
    let mut steering = RuntimeSteering::default();
    let capacity = MAX_QUEUED_FOLLOW_UP_INTENTS + MAX_OVERFLOW_FOLLOW_UP_INTENTS;
    for index in 0..capacity {
        steering
            .try_queue_follow_up_input(format!("existing-{index}"))
            .expect("fill known capacity");
    }
    assert!(queue_planning_model_recovery(&mut state, &mut steering).is_err());
    assert_eq!(state.recovery.outcome, PlanningOutcome::AwaitingInput);
    assert!(state.recovery.input_prompt_shown);
    assert!(state.recovery.research_closed);
    assert!(!state.recovery.model_selection_pending && !state.model_picker_opened);
    assert_eq!(steering.pending_follow_up_intents_snapshot().len(), capacity);
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("existing-0"));
}

#[test]
fn planning_model_selection_success_queues_one_tool_free_follow_up() {
    let mut state = pending_planning_model_selection();
    assert_eq!(planning_model_selection(&mut state, false, true), PlanningModelSelection::Accepted);
    let mut steering = RuntimeSteering::default();
    queue_planning_model_recovery(&mut state, &mut steering).expect("queue selected-model synthesis");
    assert_eq!(state.recovery.outcome, PlanningOutcome::Synthesizing);
    assert!(state.recovery.research_closed);
    assert_eq!(steering.pending_follow_up_intents_snapshot().len(), 1);
}

fn phases(
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<vtcode_ui::tui::app::InlineCommand>,
) -> Vec<SubmissionPhase> {
    std::iter::from_fn(|| receiver.try_recv().ok())
        .filter_map(|command| match command {
            vtcode_ui::tui::app::InlineCommand::SetSubmissionPhase(phase) => Some(phase),
            _ => None,
        })
        .collect()
}

#[test]
fn a_submission_settles_once_and_only_after_its_dialog_closes() {
    use vtcode_ui::tui::app::{InlineEvent, TransientEvent};

    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut status = status_line::InputStatusState::default();
    settle_submission_without_turn(&mut status, &handle);
    assert!(phases(&mut receiver).is_empty(), "nothing was submitted");

    status.submission_open = true;
    handle.show_modal("Log".into(), vec!["line".into()], None);
    settle_submission_without_turn(&mut status, &handle);
    assert!(phases(&mut receiver).is_empty(), "the command still waits for its answer");

    handle.release_answered_transient(&InlineEvent::Transient(TransientEvent::Cancelled));
    settle_submission_without_turn(&mut status, &handle);
    settle_submission_without_turn(&mut status, &handle);
    assert_eq!(phases(&mut receiver), [SubmissionPhase::Settled]);
}

#[test]
fn only_outcomes_that_start_a_turn_take_over_the_submission() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut status = status_line::InputStatusState { submission_open: true, ..Default::default() };
    let background = InteractionOutcome::DirectBackgroundToolHandled { completion_identity: "agent:exec".into() };
    close_submission_for_turn(&mut status, &handle, &background);
    assert!(status.submission_open);

    let turn = InteractionOutcome::Continue {
        input: "hi".into(),
        prompt_message_index: None,
        turn_id: "turn".into(),
    };
    close_submission_for_turn(&mut status, &handle, &turn);
    settle_submission_without_turn(&mut status, &handle);
    assert_eq!(phases(&mut receiver), [SubmissionPhase::TurnStarted]);
}

#[test]
fn an_accepted_steer_waits_for_the_model_picker_and_a_pending_quit() {
    let state = CtrlCState::new();
    assert!(may_start_accepted_steer(false, &state));
    assert!(
        !may_start_accepted_steer(true, &state),
        "polling without a delay would spin until the picker closes"
    );
    let _ = state.request_quit_intent();
    assert!(!may_start_accepted_steer(false, &state));
}
