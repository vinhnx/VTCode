//! Turn admission for the `execute_task` loop: steering stop, follow-up
//! input, completion check, history publication, and the planning
//! awaiting-input / awaiting-approval gates that run before any model
//! call in a turn.

use super::super::AgentRunner;
use crate::core::agent::runtime::{AgentRuntime, RuntimeControl};
use crate::core::agent::task::TaskOutcome;
use crate::exec::events::planning::{PlanningOutcome, PlanningRecoverySnapshot};
use crate::llm::provider::Message;
use crate::tools::handlers::planning_workflow::persist_plan_draft;
use crate::utils::colors::style;
use anyhow::Result;

impl AgentRunner {
    /// Run one turn-admission pass. Mirrors the head of the original loop
    /// body exactly, including which outcomes are set before breaking.
    pub(super) async fn admit_turn(
        &self,
        agent_prefix: &str,
        runtime: &mut AgentRuntime,
        planning_recovery: &mut PlanningRecoverySnapshot,
        planning_failure_detail: &mut Option<String>,
    ) -> Result<super::TurnFlow> {
        if matches!(runtime.poll_turn_control().await, RuntimeControl::StopRequested) {
            self.runner_println(format_args!("{} {}", agent_prefix, style("Stopped by steering signal.").red().bold()));
            runtime.state.outcome = TaskOutcome::Cancelled;
            return Ok(super::TurnFlow::Break);
        }

        if let Some(input) = runtime.run_until_idle() {
            self.runner_println(format_args!("{} {}: {}", agent_prefix, style("Follow-up Input").cyan().bold(), input));
        }

        if runtime.state.is_completed {
            return Ok(super::TurnFlow::Break);
        }
        self.publish_history(&runtime.state.messages);
        if self.tool_registry.is_planning_active() {
            if planning_recovery.outcome == PlanningOutcome::AwaitingInput {
                *planning_failure_detail =
                    Some("Planning remains idle until an explicit recovery action is supplied.".to_owned());
                runtime.state.outcome = TaskOutcome::failed(
                    "Planning needs your input.".to_owned(),
                    vec![],
                    Some("Retry from retained evidence, add clarification, or choose another model.".to_owned()),
                    None,
                );
                return Ok(super::TurnFlow::Break);
            }
            if planning_recovery.outcome == PlanningOutcome::AwaitingApproval {
                if let Some(draft) = planning_recovery.best_draft.as_deref() {
                    match persist_plan_draft(&self.tool_registry.planning_workflow_state(), draft).await {
                        Ok(_) => {
                            runtime.state.messages_mut().push(Message::assistant(draft.to_owned()));
                            runtime.state.is_completed = true;
                            runtime.state.outcome = TaskOutcome::Success;
                        }
                        Err(error) => {
                            *planning_failure_detail =
                                Some(format!("The retained plan could not be persisted: {error:#}"));
                            planning_recovery.outcome = PlanningOutcome::AwaitingInput;
                            runtime.state.outcome = TaskOutcome::failed(
                                "Planning needs your input; the plan could not be saved.".to_owned(),
                                vec![],
                                None,
                                None,
                            );
                        }
                    }
                } else {
                    *planning_failure_detail = Some("The saved approval checkpoint has no retained plan.".to_owned());
                    planning_recovery.outcome = PlanningOutcome::AwaitingInput;
                    runtime.state.outcome = TaskOutcome::failed(
                        "Planning needs your input; no saved plan is available.".to_owned(),
                        vec![],
                        None,
                        None,
                    );
                }
                return Ok(super::TurnFlow::Break);
            }
        }
        Ok(super::TurnFlow::Continue)
    }
}
