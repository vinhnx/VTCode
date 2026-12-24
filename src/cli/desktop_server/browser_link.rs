//! Carries the agent's page operations to the app and its answers back.
//!
//! An answer counts once, and only while the turn that asked is active. Page
//! pixels and typed text pass through here, so nothing is logged but outcomes.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use anyhow::ensure;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use protocol::browser::{
    BrowserOperation, BrowserOutcome, BrowserReply, BrowserRequest, MAX_BROWSER_PART_BYTES, MAX_BROWSER_PARTS,
};

use super::pump::send_runtime_notification;
use super::*;
use crate::agent::runloop::unified::turn::tool_outcomes::handlers::computer_use::pane::link::{PaneAnswer, PaneCall};

/// Operations that may wait for the app at once. The loop sends one at a time
/// and an `End` that waits for nothing.
const CALL_QUEUE: usize = 4;

/// Operations the app has not answered yet.
#[derive(Default)]
pub(super) struct BrowserCalls {
    waiting: HashMap<String, Waiting>,
}

struct Waiting {
    session_id: String,
    turn_id: String,
    answer: oneshot::Sender<PaneAnswer>,
    parts: Parts,
}

/// A screenshot on its way in. Parts must arrive in order.
#[derive(Default)]
struct Parts {
    total: Option<u32>,
    next: u32,
    png: Vec<u8>,
}

impl Parts {
    /// Add one part. Returns whether the screenshot is whole.
    fn add(&mut self, index: u32, total: u32, data: &str) -> Result<bool> {
        ensure!((1..=MAX_BROWSER_PARTS).contains(&total), "invalid screenshot part count");
        ensure!(*self.total.get_or_insert(total) == total, "screenshot part count changed");
        ensure!(index == self.next && index < total, "screenshot part out of order");
        ensure!(data.len() <= MAX_BROWSER_PART_BYTES.div_ceil(3) * 4, "screenshot part is too large");
        let part = STANDARD
            .decode(data)
            .map_err(|_payload| anyhow!("screenshot part is not base64"))?;
        ensure!(!part.is_empty() && part.len() <= MAX_BROWSER_PART_BYTES, "invalid screenshot part size");
        self.png.extend_from_slice(&part);
        self.next += 1;
        Ok(self.next == total)
    }
}

impl BrowserCalls {
    /// Forget every operation. Whoever waits learns that the answer is lost.
    pub(super) fn clear(&mut self) {
        self.waiting.clear();
    }

    /// Accept one answer from the app.
    fn accept(&mut self, active_turn: Option<&str>, reply: BrowserReply) -> Result<()> {
        // A bad answer loses its operation: there is no second try to wait for.
        let mut waiting = self
            .waiting
            .remove(&reply.request_id)
            .ok_or_else(|| anyhow!("no browser request is waiting for this answer"))?;
        ensure!(
            waiting.session_id == reply.session_id
                && waiting.turn_id == reply.turn_id
                && active_turn == Some(waiting.turn_id.as_str()),
            "browser answer does not belong to the active turn"
        );
        let answer = match reply.outcome {
            BrowserOutcome::Part { index, total, data } => {
                if !waiting.parts.add(index, total, &data)? {
                    self.waiting.insert(reply.request_id, waiting);
                    return Ok(());
                }
                PaneAnswer::Screenshot(waiting.parts.png)
            }
            outcome => {
                ensure!(waiting.parts.next == 0, "browser answer is incomplete");
                PaneAnswer::Outcome(outcome)
            }
        };
        // The asking side may have given up. That is its business.
        let _delivered = waiting.answer.send(answer);
        Ok(())
    }
}

/// Start carrying operations. The way ends when the sender is dropped, the
/// service stops, or the app disconnects.
pub(super) fn spawn_browser_link(
    state: &Arc<Mutex<ServerState>>,
    notifications: mpsc::Sender<OutboundNotification>,
) -> mpsc::Sender<PaneCall> {
    let (sender, mut calls) = mpsc::channel(CALL_QUEUE);
    let state = Arc::downgrade(state);
    tokio::spawn(async move {
        while let Some(call) = calls.recv().await {
            if forward(&state, &notifications, call).await.is_err() {
                return;
            }
        }
    });
    sender
}

/// Send one operation. An error means the app is gone.
async fn forward(
    state: &Weak<Mutex<ServerState>>,
    notifications: &mpsc::Sender<OutboundNotification>,
    call: PaneCall,
) -> Result<()> {
    let state = state.upgrade().ok_or_else(|| anyhow!("desktop service stopped"))?;
    let (request, generation) = {
        let mut state = state.lock().await;
        // Dropping the call tells the loop that there is no answer.
        let (Some(session_id), Some(turn_id)) = (state.session_id.clone(), state.active_turn_id.clone()) else {
            return Ok(());
        };
        let request_id = uuid::Uuid::new_v4().to_string();
        let waiting = &mut state.browser_calls.waiting;
        waiting.retain(|_, waiting| !waiting.answer.is_closed());
        if call.operation != BrowserOperation::End {
            waiting.insert(
                request_id.clone(),
                Waiting {
                    session_id: session_id.clone(),
                    turn_id: turn_id.clone(),
                    answer: call.answer,
                    parts: Parts::default(),
                },
            );
        }
        let request = BrowserRequest {
            session_id,
            turn_id,
            request_id,
            control_id: call.control_id,
            operation: call.operation,
        };
        (request, state.runtime_generation)
    };
    send_runtime_notification(
        notifications,
        protocol::method::BROWSER_REQUEST,
        serde_json::to_value(request)?,
        generation,
    )
    .await
}

pub(super) async fn accept_reply(context: &ServiceContext, reply: BrowserReply) -> Result<()> {
    let mut state = context.state.lock().await;
    let active_turn = state.active_turn_id.clone();
    state.browser_calls.accept(active_turn.as_deref(), reply)
}

#[cfg(test)]
mod tests;
