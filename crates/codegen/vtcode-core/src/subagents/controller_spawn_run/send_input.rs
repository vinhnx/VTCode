//! `agent action=send_input`: parent-to-child message delivery.
//!
//! See [`crate::subagents::messaging`] for the delivery contract.

use super::*;
use crate::subagents::messaging::{SendInputDelivery, SendInputRequest, SendInputResult, SendInputTargetResult};

/// What `send_input` must do for one target after updating its record.
enum DeliveryStep {
    /// The record update alone delivered the input.
    Done(SendInputDelivery),
    /// The child has no live launch consuming input; relaunch it.
    Restart(SendInputDelivery),
    /// A graceful stop was requested for the live run of this generation.
    AwaitStop { generation: u64, notify: Arc<Notify> },
}

impl SubagentController {
    /// Sends input to one or more delegated children.
    ///
    /// Each target is handled independently: an unknown or closed target
    /// reports an error entry without blocking the others. The call fails as
    /// a whole only for request-level problems or when every target failed.
    pub(crate) async fn send_input(&self, request: SendInputRequest) -> Result<SendInputResult> {
        self.ensure_ordinary_delegation_allowed()?;
        let prompt = request_prompt(request.message.as_deref(), &request.items)
            .ok_or_else(|| anyhow!("send_input requires a message or items"))?;
        anyhow::ensure!(
            prompt.len() <= MAX_SEND_INPUT_BYTES,
            "send_input message is {} bytes; the limit is {MAX_SEND_INPUT_BYTES}",
            prompt.len()
        );
        let targets = request.normalized_targets()?;

        let mut results = Vec::with_capacity(targets.len());
        for target in &targets {
            let result = match self.deliver_input(target, &prompt, request.interrupt).await {
                Ok(delivery) => self.delivery_result(target, delivery).await,
                Err(error) => SendInputTargetResult::failed(target, &error),
            };
            results.push(result);
        }

        let result = SendInputResult::from_results(results);
        if result.delivered == 0 {
            let reasons = result
                .results
                .iter()
                .filter_map(|entry| entry.error.as_deref())
                .collect::<Vec<_>>()
                .join("; ");
            bail!("{reasons}");
        }
        Ok(result)
    }

    async fn deliver_input(&self, target: &str, prompt: &str, interrupt: bool) -> Result<SendInputDelivery> {
        let step = {
            let mut state = self.state.write().await;
            let record = state
                .children
                .get_mut(target)
                .ok_or_else(|| anyhow!("Unknown subagent id {target}"))?;
            if record.status == SubagentStatus::Closed || record.closing {
                bail!("Subagent {target} is closed");
            }
            // Counts input steered into the current run even once applied:
            // the runner's follow-up queue never releases applied intents, so
            // this cap also keeps it below the capacity where it would drop.
            anyhow::ensure!(
                record.pending_input_len() < MAX_QUEUED_SUBAGENT_INPUTS,
                "Subagent {target} already holds {MAX_QUEUED_SUBAGENT_INPUTS} inputs for its current run and queue; wait for it before sending more"
            );
            record.updated_at = Utc::now();
            record.last_prompt = Some(prompt.to_owned());
            plan_delivery(record, prompt, interrupt)
        };

        match step {
            DeliveryStep::Done(delivery) => Ok(delivery),
            DeliveryStep::Restart(delivery) => {
                self.restart_child(target).await?;
                Ok(delivery)
            }
            DeliveryStep::AwaitStop { generation, notify } => {
                self.arm_interrupt_watchdog(target.to_owned(), generation, notify, SUBAGENT_INTERRUPT_GRACE);
                Ok(SendInputDelivery::Interrupted)
            }
        }
    }

    async fn delivery_result(&self, target: &str, delivery: SendInputDelivery) -> SendInputTargetResult {
        match self.status_for(target).await {
            Ok(entry) => SendInputTargetResult {
                id: entry.id,
                session_id: Some(entry.session_id),
                display_label: Some(entry.display_label),
                delivery: Some(delivery),
                status: Some(entry.status),
                error: None,
            },
            // The input was accepted; a concurrent close only hides the status.
            Err(_) => SendInputTargetResult {
                id: target.to_owned(),
                session_id: None,
                display_label: None,
                delivery: Some(delivery),
                status: None,
                error: None,
            },
        }
    }

    /// Abort an interrupted run that has not honored its graceful stop within
    /// `grace` ([`SUBAGENT_INTERRUPT_GRACE`] in production), then relaunch it
    /// with the queued input.
    pub(in crate::subagents) fn arm_interrupt_watchdog(
        &self,
        target: String,
        generation: u64,
        notify: Arc<Notify>,
        grace: std::time::Duration,
    ) -> JoinHandle<()> {
        let controller = self.clone();
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + grace;
            loop {
                let notified = notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if !controller.run_is_live(&target, generation).await {
                    return;
                }
                if tokio::time::timeout_at(deadline, notified).await.is_err() {
                    break;
                }
            }

            let abort = {
                let mut state = controller.state.write().await;
                match state.children.get_mut(&target) {
                    Some(record)
                        if !record.closing && record.live.is_open() && record.live.run_generation() == generation =>
                    {
                        if let Some(handle) = record.handle.as_ref() {
                            handle.abort();
                        }
                        // The aborted run's history is lost; redeliver what
                        // was steered into it.
                        record.requeue_unconfirmed_live_input();
                        record.status = SubagentStatus::Queued;
                        record.updated_at = Utc::now();
                        true
                    }
                    _ => false,
                }
            };
            if abort {
                tracing::warn!(
                    child_id = target.as_str(),
                    grace = ?grace,
                    "Interrupted subagent did not stop in time; aborting its run"
                );
                if let Err(error) = controller.restart_child(&target).await {
                    tracing::warn!(child_id = target.as_str(), %error, "Failed to relaunch interrupted subagent");
                }
            }
        })
    }

    async fn run_is_live(&self, target: &str, generation: u64) -> bool {
        let state = self.state.read().await;
        state
            .children
            .get(target)
            .is_some_and(|record| record.live.is_open() && record.live.run_generation() == generation)
    }
}

/// Decide delivery for one child and apply the record mutation. Runs under
/// the controller state lock, which also guards the child's run finalization,
/// so a run cannot finish between the decision and the mutation.
fn plan_delivery(record: &mut ChildRecord, prompt: &str, interrupt: bool) -> DeliveryStep {
    // A terminal child is relaunched. This is checked first: after the final
    // `apply_result` the launch may still be tearing down, and input queued
    // to it then would never be consumed.
    if record.status.is_terminal() {
        record.status = SubagentStatus::Queued;
        // Interrupt input keeps its priority until the relaunch dequeues it,
        // so a later interrupt sent before then still runs after it.
        if interrupt {
            record.live.queue_priority(&mut record.queued_prompts, prompt.to_owned());
        } else {
            record.queued_prompts.push_back(prompt.to_owned());
        }
        return DeliveryStep::Restart(SendInputDelivery::Started);
    }

    let launch = record.handle.as_ref().map(|handle| !handle.is_finished());
    // A non-terminal child whose launch already ended (panic or abort) has
    // nothing consuming its queue.
    let orphaned = launch == Some(false);

    if interrupt {
        record.live.queue_priority(&mut record.queued_prompts, prompt.to_owned());
        // An earlier interrupt already stopped this run and armed its
        // watchdog; the input just runs after that interrupt's input.
        if record.live.is_stopping() {
            return DeliveryStep::Done(SendInputDelivery::Interrupted);
        }
        if record.live.request_stop() {
            return DeliveryStep::AwaitStop {
                generation: record.live.run_generation(),
                notify: Arc::clone(&record.notify),
            };
        }
        // No live run means nothing to stop: the launch is between runs or
        // finalizing one that already finished. Aborting it there would throw
        // away a completed run's history, so the input simply runs next, after
        // earlier interrupt input; the watchdog covers runs that ignore a stop.
        if orphaned {
            record.status = SubagentStatus::Queued;
            return DeliveryStep::Restart(SendInputDelivery::Started);
        }
        return DeliveryStep::Done(SendInputDelivery::Queued);
    }

    if record.live.try_send(prompt) {
        return DeliveryStep::Done(SendInputDelivery::Live);
    }
    record.queued_prompts.push_back(prompt.to_owned());
    if orphaned {
        record.status = SubagentStatus::Queued;
        return DeliveryStep::Restart(SendInputDelivery::Started);
    }
    DeliveryStep::Done(SendInputDelivery::Queued)
}
