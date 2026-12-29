//! Headless waits on work the run started: matrix tasks and delegated agents.

use std::ops::ControlFlow;
use std::time::Duration;

use anyhow::{Context, Result};

use super::super::AgentRunner;
use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::runtime::{AgentRuntime, RuntimeControl};
use crate::core::agent::task::TaskOutcome;
use crate::subagents::AGENT_NOTE_RESULT_MAX_BYTES;

/// Results delivered to the model in one message.
const MAX_AGENT_RESULTS_PER_MESSAGE: usize = 8;
/// How often a wait looks for a stop request.
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(100);

impl AgentRunner {
    /// Hold a tool-free reply until the agents behind it report.
    ///
    /// An interactive session goes idle and resumes when an agent finishes. A
    /// headless run has no idle state: ending here would drop the results of
    /// background agents and stop those still running. One wait is bounded by
    /// `subagents.default_timeout_seconds`, like `agent action=wait`. Breaks
    /// only when the user stopped the run.
    pub(super) async fn settle_delegated_agents(
        &self,
        runtime: &mut AgentRuntime,
        event_recorder: &mut ExecEventRecorder,
        agent_prefix: &str,
        turn: usize,
        forced_continuation: &mut bool,
    ) -> ControlFlow<()> {
        // Results need a turn to be read in, and the synthesis reply after a
        // hard loop stop is final whatever it says.
        if *forced_continuation || turn + 1 >= self.max_turns || runtime.state.loop_synthesis_pending {
            return ControlFlow::Continue(());
        }
        let Some(controller) = self.tool_registry.subagent_controller() else {
            return ControlFlow::Continue(());
        };
        let limit = Duration::from_secs(self.config().subagents.default_timeout_seconds);
        let deadline = tokio::time::Instant::now() + limit;
        let finished = loop {
            let finished = controller.take_finished_agents(MAX_AGENT_RESULTS_PER_MESSAGE);
            if !finished.is_empty() {
                break finished;
            }
            let running = controller.agents_awaited().await;
            if running == 0 {
                return ControlFlow::Continue(());
            }
            if matches!(runtime.poll_turn_control().await, RuntimeControl::StopRequested) {
                runtime.state.outcome = TaskOutcome::Cancelled;
                return ControlFlow::Break(());
            }
            if runtime.has_pending_follow_up_inputs() {
                *forced_continuation = true;
                return ControlFlow::Continue(());
            }
            if tokio::time::Instant::now() >= deadline {
                let warning = format!(
                    "Stopped waiting for {running} delegated agent(s) after {} seconds; their results are not included.",
                    limit.as_secs()
                );
                self.record_warning(agent_prefix, &mut runtime.state, event_recorder, warning);
                return ControlFlow::Continue(());
            }
            tokio::time::sleep(STOP_POLL_INTERVAL).await;
        };
        let results = finished
            .iter()
            .map(|event| event.agent_note_line(AGENT_NOTE_RESULT_MAX_BYTES))
            .collect::<String>();
        let next = controller
            .awaited_agents_note()
            .await
            .unwrap_or_else(|| "Use these results, then give your final answer.".to_string());
        runtime
            .state
            .add_synthetic_user_message(format!("Agents that you started have finished:\n{results}{next}"));
        *forced_continuation = true;
        ControlFlow::Continue(())
    }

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
                    () = tokio::time::sleep(STOP_POLL_INTERVAL) => {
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
