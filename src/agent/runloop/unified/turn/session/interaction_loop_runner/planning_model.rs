//! Planning-recovery model selection: settles the picker opened while
//! planning waits for a model and resumes or parks the plan accordingly.

use anyhow::Result;
use vtcode_core::core::agent::runtime::RuntimeSteering;
use vtcode_core::exec::events::planning::PlanningOutcome;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState;
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PlanningModelSelection {
    Waiting,
    Accepted,
    Dismissed,
}

pub(super) fn planning_model_selection(
    plan_session: &mut PlanningWorkflowSessionState,
    picker_active: bool,
    accepted: bool,
) -> PlanningModelSelection {
    if !plan_session.recovery.model_selection_pending || !plan_session.model_picker_opened {
        return PlanningModelSelection::Waiting;
    }
    if !accepted && picker_active {
        return PlanningModelSelection::Waiting;
    }
    plan_session.recovery.model_selection_pending = false;
    plan_session.model_picker_opened = false;
    if accepted {
        plan_session.begin_explicit_recovery_cycle();
        PlanningModelSelection::Accepted
    } else {
        plan_session.recovery.outcome = PlanningOutcome::AwaitingInput;
        PlanningModelSelection::Dismissed
    }
}

pub(super) fn queue_planning_model_recovery(
    plan_session: &mut PlanningWorkflowSessionState,
    steering: &mut RuntimeSteering,
) -> Result<()> {
    if let Err(error) = steering.try_queue_synthetic_follow_up_input(
        crate::agent::runloop::unified::turn::tool_outcomes::helpers::plan_mode_continue_follow_up(),
    ) {
        plan_session.recovery.outcome = PlanningOutcome::AwaitingInput;
        plan_session.recovery.input_prompt_shown = true;
        return Err(error.into());
    }
    Ok(())
}

async fn persist_planning_model_selection(s: &Session<'_>) -> Result<()> {
    if let Some(emitter) = s.harness_emitter.as_ref() {
        emitter
            .persist_checkpoint(&crate::agent::runloop::unified::planning_workflow::recovery_state::checkpoint_event(
                &s.plan_session.recovery,
                &s.turn_run_id.0,
                "planning-input",
            ))
            .await?;
    }
    Ok(())
}

pub(super) async fn finish_planning_model_selection(s: &mut Session<'_>) -> Result<Option<InteractionOutcome>> {
    if !s.plan_session.recovery.model_selection_pending || !s.plan_session.model_picker_opened {
        return Ok(None);
    }
    let accepted = s.session_stats.take_accepted_model_selection();
    let selection = planning_model_selection(&mut s.plan_session, s.model_picker_state.is_some(), accepted);
    if selection == PlanningModelSelection::Waiting {
        return Ok(None);
    }
    s.handle.set_activity_state(vtcode_commons::ui_protocol::ActivityState::Idle);
    if let Err(error) = persist_planning_model_selection(s).await {
        s.plan_session.recovery.outcome = PlanningOutcome::AwaitingInput;
        s.renderer.line(
            MessageStyle::Error,
            &format!(
                "Planning model selection could not be saved. Planning is waiting for your input. Details: {error}"
            ),
        )?;
        return Ok(None);
    }
    if selection == PlanningModelSelection::Accepted {
        if let Err(error) = queue_planning_model_recovery(&mut s.plan_session, s.runtime.split_mut().1) {
            persist_planning_model_selection(s).await?;
            s.renderer.line(
                MessageStyle::Error,
                &format!(
                    "The selected model is ready, but planning could not resume. Retry when ready. Details: {error}"
                ),
            )?;
            return Ok(None);
        }
        return Ok(Some(InteractionOutcome::BackgroundCompletionReady));
    }
    Ok(None)
}
