//! Parent-to-child messaging for delegated subagents (`agent action=send_input`).
//!
//! Delivery contract (mirrors the Codex multi-agent model):
//! - a child with a live run receives the message at its next turn or tool
//!   boundary through the runtime steering channel (`live`);
//! - a child that is not running yet keeps it in its input queue (`queued`);
//! - a finished child is relaunched with it (`started`);
//! - `interrupt` stops the live run gracefully and runs the message next
//!   (`interrupted`).
//!
//! The result reports how each message was handed over, never whether the
//! child model has read it.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::constants::MAX_SEND_INPUT_TARGETS;
use super::types::{SubagentInputItem, SubagentStatus};
use crate::core::agent::steering::{FollowUpSteer, SteeringMessage};

/// Request for `agent action=send_input`: one `id`, an `ids` broadcast, or both.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SendInputRequest {
    #[serde(rename = "id", default, skip_serializing_if = "Option::is_none")]
    pub(crate) target: Option<String>,
    #[serde(rename = "ids", default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) message: Option<String>,
    #[serde(default)]
    pub(crate) items: Vec<SubagentInputItem>,
    #[serde(default)]
    pub(crate) interrupt: bool,
}

impl SendInputRequest {
    /// A plain message to one child.
    #[cfg(test)]
    pub(super) fn to(target: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            target: Some(target.into()),
            message: Some(message.into()),
            ..Self::default()
        }
    }

    /// Ordered, de-duplicated, non-empty target list within the broadcast cap.
    pub(crate) fn normalized_targets(&self) -> Result<Vec<String>> {
        let mut targets: Vec<String> = Vec::new();
        for raw in self.target.iter().chain(self.targets.iter()) {
            let id = raw.trim();
            if id.is_empty() {
                bail!("send_input target ids must not be empty");
            }
            if !targets.iter().any(|existing| existing == id) {
                targets.push(id.to_owned());
            }
        }
        if targets.is_empty() {
            bail!("send_input requires `id` or a non-empty `ids` array");
        }
        if targets.len() > MAX_SEND_INPUT_TARGETS {
            bail!("send_input accepts at most {MAX_SEND_INPUT_TARGETS} targets per call (got {})", targets.len());
        }
        Ok(targets)
    }
}

/// How a message was handed to one child.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SendInputDelivery {
    /// Steered into the live run; applied at the next turn or tool boundary.
    Live,
    /// Held in the child's input queue until its current run ends.
    Queued,
    /// The finished child was relaunched with this input.
    Started,
    /// The live run was asked to stop; this input runs next.
    Interrupted,
}

impl SendInputDelivery {
    #[must_use]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Queued => "queued",
            Self::Started => "started",
            Self::Interrupted => "interrupted",
        }
    }
}

/// Outcome for one target of a `send_input` call.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SendInputTargetResult {
    pub(crate) id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) display_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) delivery: Option<SendInputDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) status: Option<SubagentStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

impl SendInputTargetResult {
    pub(crate) fn failed(id: &str, error: &anyhow::Error) -> Self {
        Self {
            id: id.to_owned(),
            session_id: None,
            display_label: None,
            delivery: None,
            status: None,
            error: Some(format!("{error:#}")),
        }
    }
}

/// Aggregate result of a `send_input` call; one entry per target, in order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SendInputResult {
    pub(crate) delivered: usize,
    pub(crate) failed: usize,
    pub(crate) results: Vec<SendInputTargetResult>,
}

impl SendInputResult {
    pub(crate) fn from_results(results: Vec<SendInputTargetResult>) -> Self {
        let failed = results.iter().filter(|result| result.error.is_some()).count();
        Self { delivered: results.len() - failed, failed, results }
    }
}

/// Live steering state for a child's current run.
///
/// The sender exists only while a run is active. Every message steered into
/// the run is also remembered here until the run ends, so the controller can
/// redeliver whatever the run did not durably apply: on success only the
/// runner's leftovers, on failure or abort everything (the run's history is
/// discarded in those cases, so applied input would otherwise be lost).
///
/// It also orders the child's input queue. The queue starts with a priority
/// prefix of `priority_len` entries that run before plain queued input, oldest
/// first: interrupt input, and steered input redelivered after its run ended.
/// `run_floor` is the part of that prefix already waiting when the current run
/// started; it is older than anything steered into the run, so redelivered
/// input goes right after it and ahead of interrupts sent during the run.
#[derive(Debug, Default)]
pub(crate) struct LiveInbox {
    steer_tx: Option<UnboundedSender<SteeringMessage>>,
    unconfirmed: VecDeque<String>,
    run_generation: u64,
    /// A graceful stop was requested for the current run.
    stopping: bool,
    priority_len: usize,
    run_floor: usize,
}

impl LiveInbox {
    /// Open the channel for a new run and return its receiver.
    pub(crate) fn open_run(&mut self) -> UnboundedReceiver<SteeringMessage> {
        let (sender, receiver) = unbounded_channel();
        self.steer_tx = Some(sender);
        self.stopping = false;
        self.run_generation = self.run_generation.wrapping_add(1);
        receiver
    }

    /// Stop admitting live input. Callers hold the controller state lock, so
    /// no send can race the subsequent drain of the receiver.
    pub(crate) fn close_run(&mut self) {
        self.steer_tx = None;
    }

    #[must_use]
    pub(crate) const fn is_open(&self) -> bool {
        self.steer_tx.is_some()
    }

    #[must_use]
    pub(crate) const fn run_generation(&self) -> u64 {
        self.run_generation
    }

    #[must_use]
    pub(crate) fn unconfirmed_len(&self) -> usize {
        self.unconfirmed.len()
    }

    /// Steer `text` into the live run. Returns `false` when no run is
    /// listening or the run is stopping; the caller must then queue the input
    /// itself. A stopping run would only hand the input back at its end, ahead
    /// of the interrupt input that was sent before it.
    pub(crate) fn try_send(&mut self, text: &str) -> bool {
        if self.stopping {
            return false;
        }
        let Some(sender) = self.steer_tx.as_ref() else {
            return false;
        };
        if sender
            .send(SteeringMessage::FollowUpInput(FollowUpSteer::new(text.to_owned())))
            .is_err()
        {
            // The run already dropped its receiver (finished or aborted).
            self.steer_tx = None;
            return false;
        }
        self.unconfirmed.push_back(text.to_owned());
        true
    }

    /// Whether a graceful stop was already requested for the live run.
    #[must_use]
    pub(crate) const fn is_stopping(&self) -> bool {
        self.stopping && self.steer_tx.is_some()
    }

    /// Ask the live run to stop at its next turn or tool boundary.
    pub(crate) fn request_stop(&mut self) -> bool {
        let Some(sender) = self.steer_tx.as_ref() else {
            return false;
        };
        if sender.send(SteeringMessage::SteerStop).is_err() {
            self.steer_tx = None;
            return false;
        }
        self.stopping = true;
        true
    }

    /// Queue interrupt input after any earlier priority input and ahead of
    /// plain queued input.
    pub(crate) fn queue_priority(&mut self, queue: &mut VecDeque<String>, text: String) {
        let at = self.priority_len.min(queue.len());
        queue.insert(at, text);
        self.priority_len = at + 1;
    }

    /// Redeliver input the current run did not durably apply, oldest first,
    /// right after the priority input that was already waiting when the run
    /// started.
    pub(crate) fn requeue(&mut self, queue: &mut VecDeque<String>, inputs: impl IntoIterator<Item = String>) {
        self.priority_len = self.priority_len.min(queue.len());
        let mut at = self.run_floor.min(self.priority_len);
        for input in inputs {
            queue.insert(at, input);
            at += 1;
            self.priority_len += 1;
        }
        self.run_floor = at;
    }

    /// Take the next run's input from the queue front.
    pub(crate) fn dequeue(&mut self, queue: &mut VecDeque<String>) -> Option<String> {
        let prompt = queue.pop_front()?;
        self.priority_len = self.priority_len.min(queue.len() + 1).saturating_sub(1);
        self.run_floor = self.priority_len;
        Some(prompt)
    }

    /// Forget the run's steered input and return it, oldest first.
    pub(crate) fn take_unconfirmed(&mut self) -> VecDeque<String> {
        std::mem::take(&mut self.unconfirmed)
    }
}

/// Drain steers left in a closed run's channel, oldest first.
pub(crate) fn drain_closed_receiver(receiver: Option<UnboundedReceiver<SteeringMessage>>) -> Vec<String> {
    let Some(mut receiver) = receiver else {
        return Vec::new();
    };
    let mut texts = Vec::new();
    while let Ok(message) = receiver.try_recv() {
        if let SteeringMessage::FollowUpInput(steer) = message {
            texts.push(steer.text.clone());
            steer.reject(crate::core::agent::steering::SteerRejection::TurnClosing);
        }
    }
    texts
}
