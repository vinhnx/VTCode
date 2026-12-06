//! Headless coordinator wait on owned matrix work.

use anyhow::{Context, Result};

use super::super::AgentRunner;
use crate::core::agent::runtime::{AgentRuntime, RuntimeControl};
use crate::core::agent::task::TaskOutcome;

impl AgentRunner {
    /// Await a running coordinator matrix before the next model turn.
    ///
    /// Headless sessions settle owned work instead of polling its status, so
    /// polling cannot exhaust the coordinator's loop budget. Returns `true`
    /// when the user stopped the run and the turn loop must break; otherwise
    /// the settled result is queued for the model as a synthetic message.
    pub(super) async fn await_coordinator_matrix(&self, runtime: &mut AgentRuntime) -> Result<bool> {
        if self
            .active_primary_agent
            .as_ref()
            .is_some_and(|agent| agent.identity.name == crate::constants::defaults::COORDINATOR_PRIMARY_AGENT_NAME)
            && let Some(controller) = self.tool_registry.subagent_controller()
            && let Some(snapshot) = controller.matrix_snapshot().await
            && (matches!(
                snapshot.lifecycle,
                crate::exec::events::matrix::MatrixLifecycle::Running
                    | crate::exec::events::matrix::MatrixLifecycle::Verifying
            ) || controller.matrix_is_driving())
        {
            // Headless sessions await owned work before another model turn;
            // status polling must not exhaust the coordinator's loop budget.
            let settled = loop {
                tokio::select! {
                    settled = controller.wait_matrix_idle() => break settled.context("matrix disappeared before completion")?,
                    () = tokio::time::sleep(std::time::Duration::from_millis(100)) => {
                        if matches!(runtime.poll_turn_control().await, RuntimeControl::StopRequested) {
                            controller.cancel_matrix().await?;
                            runtime.state.outcome = TaskOutcome::Cancelled;
                        }
                    }
                }
            };
            anyhow::ensure!(
                !matches!(
                    settled.lifecycle,
                    crate::exec::events::matrix::MatrixLifecycle::Running
                        | crate::exec::events::matrix::MatrixLifecycle::Verifying
                ),
                "matrix stopped without a durable result; reconcile owned cleanup before continuation"
            );
            if matches!(runtime.state.outcome, TaskOutcome::Cancelled) {
                return Ok(true);
            }
            runtime.state.add_synthetic_user_message(format!(
                "Durable matrix results: {}. Report success only for Succeeded; other states require a coordinator decision.",
                serde_json::to_string(&settled)?
            ));
        }
        Ok(false)
    }
}
