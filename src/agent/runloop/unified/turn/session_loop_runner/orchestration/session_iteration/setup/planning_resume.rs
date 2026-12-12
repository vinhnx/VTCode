//! Resume-time restoration of the planning workflow.
//!
//! When a resumed session left a plan active, this marks the explicit plan
//! request, recovers the saved plan (falling back to legacy-session
//! recovery), persists a resume checkpoint, and re-queues the continue input
//! when the plan can resume by itself.

use super::*;

/// The loop-lived values the planning-resume stage reads or mutates.
///
/// `resuming` gates the whole stage. `plan_session`, `runtime`, and
/// `renderer` are mutated; every other field is read.
pub(super) struct PlanningResumeContext<'a> {
    pub(super) resuming: bool,
    pub(super) tool_registry: &'a ToolRegistry,
    pub(super) plan_session: &'a mut PlanningWorkflowSessionState,
    pub(super) runtime: &'a mut AgentRuntime,
    pub(super) harness_emitter: Option<&'a HarnessEventEmitter>,
    pub(super) thread_id: &'a str,
    pub(super) provider_name: &'a str,
    pub(super) model: &'a str,
    pub(super) renderer: &'a mut AnsiRenderer,
}

/// Restore planning state for a resumed session that left a plan active.
/// A fresh session, or one without an active plan, is left untouched.
pub(super) async fn restore_planning_on_resume(context: PlanningResumeContext<'_>) -> Result<()> {
    let PlanningResumeContext {
        resuming,
        tool_registry,
        plan_session,
        runtime,
        harness_emitter,
        thread_id,
        provider_name,
        model,
        renderer,
    } = context;

    if resuming && tool_registry.is_planning_active() {
        plan_session.mark_explicit_plan_request();
    }
    if resuming
        && tool_registry.is_planning_active()
        && let Some(emitter) = harness_emitter
    {
        let saved_recovery = finalize_harness_on_err(harness_emitter, emitter.planning_recovery().await).await?;
        let legacy_progress = saved_recovery.is_none()
            && runtime
                .state
                .messages
                .iter()
                .any(|message| matches!(message.role, MessageRole::Assistant | MessageRole::Tool));
        if saved_recovery.is_some() || legacy_progress {
            plan_session.recovery = saved_recovery.unwrap_or_else(|| {
                crate::agent::runloop::unified::planning_workflow::recovery_state::recover_legacy_session(
                    &runtime.state.messages,
                    provider_name,
                    model,
                )
            });
            let planning_active = tool_registry.is_planning_active();
            plan_session.restore_pending_plan_approval(planning_active, thread_id);
            finalize_harness_on_err(
                harness_emitter,
                emitter
                    .persist_checkpoint(
                        &crate::agent::runloop::unified::planning_workflow::recovery_state::checkpoint_event(
                            &plan_session.recovery,
                            thread_id,
                            "planning-resume",
                        ),
                    )
                    .await,
            )
            .await?;
            if matches!(
                plan_session.recovery.outcome,
                vtcode_core::exec::events::planning::PlanningOutcome::Synthesizing
                    | vtcode_core::exec::events::planning::PlanningOutcome::Repairing
            ) || (plan_session.recovery.outcome
                == vtcode_core::exec::events::planning::PlanningOutcome::AwaitingInput
                && !plan_session.recovery.input_prompt_shown)
            {
                if let Err(error) = runtime.try_queue_synthetic_follow_up_input(
                    crate::agent::runloop::unified::turn::tool_outcomes::helpers::plan_mode_continue_follow_up(),
                ) {
                    plan_session.recovery.outcome = vtcode_core::exec::events::planning::PlanningOutcome::AwaitingInput;
                    finalize_harness_on_err(
                        harness_emitter,
                        renderer.line(
                            MessageStyle::Warning,
                            &format!("Planning could not resume automatically. Research and draft are saved. {error}"),
                        ),
                    )
                    .await?;
                }
            }
        }
    }

    Ok(())
}
