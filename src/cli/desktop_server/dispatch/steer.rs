//! Acknowledged live steering: handoff, receipts, and queue ownership.
//!
//! A `turn/steer` request only hands the prompt to the live steering channel.
//! The addressed queue row stays owned by the client until the runtime reports
//! its terminal outcome in a `turn/steer/result` notification. No state lock
//! is held while awaiting the receipt, so requests and notifications keep
//! flowing while delivery is pending.

use super::*;
use crate::agent::runloop::unified::stop_requests;
use anyhow::{Result, bail};
use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteerRejection, SteeringMessage};

/// Maximum time a steer may hold the FIFO drain hostage while waiting for the
/// runtime to admit or refuse it. Normal tool/provider waits admit receipts
/// promptly; this remains a safety net for a wedged runtime so one hung tool
/// cannot block every queued prompt. Matches the cancel watchdog's escalation
/// window.
#[cfg(not(test))]
const STEER_RECEIPT_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(test)]
const STEER_RECEIPT_TIMEOUT: Duration = Duration::from_millis(50);

fn map_steer_rejection(reason: SteerRejection) -> protocol::TurnSteerRejection {
    match reason {
        SteerRejection::TurnClosing => protocol::TurnSteerRejection::TurnClosing,
        SteerRejection::CancellationPrecedence => protocol::TurnSteerRejection::CancellationPrecedence,
        SteerRejection::QueueFull => protocol::TurnSteerRejection::QueueFull,
        SteerRejection::NoLiveTurn => protocol::TurnSteerRejection::NoLiveTurn,
        SteerRejection::Superseded => protocol::TurnSteerRejection::Superseded,
    }
}

/// Identifies the submitted steer across turn completion and session replacement.
#[derive(Clone)]
struct PendingSteer {
    session_id: String,
    turn_id: String,
    receipt_id: String,
    entry_id: String,
    /// Text of the steered prompt. An entry-id-less steer is paired with a
    /// concurrent `turn/submit` (the desktop composer promotes a fresh draft
    /// optimistically), so on acceptance the server must drop that queued row
    /// itself — the client only mirrors it and cannot address the server row.
    text: String,
}

/// Resolve the receipt before any queued turn can take the reserved prompt.
async fn resolve_steer_receipt(
    state: std::sync::Arc<Mutex<ServerState>>,
    notifications: mpsc::Sender<OutboundNotification>,
    turn_finished: std::sync::Arc<Notify>,
    PendingSteer { session_id, turn_id, receipt_id, entry_id, text }: PendingSteer,
    outcome: SteerOutcome,
) {
    let (accepted, reason, intent_id) = match outcome {
        SteerOutcome::Accepted { intent_id } => (true, None, intent_id),
        SteerOutcome::Rejected { reason } => (false, Some(map_steer_rejection(reason)), String::new()),
    };
    // Reserve notification capacity before taking the state lock. Applying
    // the result and publishing it together keeps later queue snapshots from
    // exposing the removal before the client learns which entry it was.
    let permit = notifications.reserve().await.ok();
    let drained = {
        let mut state = state.lock().await;
        let same_session = state.session_id.as_deref() == Some(session_id.as_str());
        let reserved = same_session && state.queued_steer_entry_id.as_deref() == Some(entry_id.as_str());
        let current = same_session
            && (state.active_turn_id.as_deref() == Some(turn_id.as_str())
                || (reserved && state.active_turn_id.is_none()));
        let accepted = current && accepted;
        let mut removed_row = false;
        if accepted
            && reserved
            && let Some(position) = state.queue.iter().position(|queued| queued.entry_id() == entry_id)
        {
            state.queue.remove(position);
            removed_row = true;
        } else if accepted && entry_id.is_empty() {
            // No reservation exists because the steer carried no entry id.
            // The client submitted the same draft to the queue first; drop the
            // newest matching row so the prompt is not executed twice (once as
            // the admitted follow-up, once as the queued turn).
            if let Some(position) = state.queue.iter().rposition(|queued| queued.input.text == text) {
                state.queue.remove(position);
                removed_row = true;
            }
        }
        let notification = protocol::TurnSteerResultNotification {
            session_id: session_id.clone(),
            turn_id,
            receipt_id,
            entry_id,
            accepted,
            reason: if current {
                reason
            } else {
                Some(protocol::TurnSteerRejection::Superseded)
            },
            intent_id,
            queue_depth: state.queue.len(),
        };
        if let Some(permit) = permit {
            permit.send(OutboundNotification::Value(protocol::Notification {
                jsonrpc: "2.0".into(),
                method: protocol::method::TURN_STEER_RESULT.into(),
                params: serde_json::to_value(notification).unwrap_or(Value::Null),
            }));
        }
        if removed_row {
            publish_queue_status_sync(&notifications, &state.queue_status(&session_id));
        }
        if reserved {
            state.queued_steer_entry_id = None;
            // Wake the persistent FIFO driver: the reservation was the only
            // thing blocking a drain, and its release may race a terminal
            // event that already passed the driver's state check.
            turn_finished.notify_waiters();
            state.pop_next_queued_turn()
        } else {
            None
        }
    };
    if let Some(drained) = drained
        && let Err(error) = dispatch_drained_turn(&state, &notifications, &turn_finished, &session_id, drained).await
    {
        tracing::warn!(target: "vtcode.desktop", %error, "could not resume queue after steering");
    }
}

/// A steer admitted after its lease expired still applied to model-facing
/// history, so its paired queued row must be consumed or the prompt runs twice.
/// This publishes the removal as an awaited dispatch snapshot so a full client
/// notification queue cannot strand the mirror on a row that already ran.
async fn consume_late_steer_row(
    state: &std::sync::Arc<Mutex<ServerState>>,
    notifications: &mpsc::Sender<OutboundNotification>,
    turn_finished: &Notify,
    pending: &PendingSteer,
) {
    let status = {
        let mut state = state.lock().await;
        if state.session_id.as_deref() != Some(pending.session_id.as_str()) {
            return;
        }
        let position = if pending.entry_id.is_empty() {
            state.queue.iter().rposition(|queued| queued.input.text == pending.text)
        } else {
            state.queue.iter().position(|queued| queued.entry_id() == pending.entry_id)
        };
        let Some(position) = position else {
            return;
        };
        let entry_id = state.queue[position].entry_id();
        state.queue.remove(position);
        let mut status = state.queue_status(&pending.session_id);
        status.dispatched_entry_ids = Some(vec![entry_id]);
        Some(status)
    };
    if let Some(status) = status {
        // Queue advancement must not wait for a slow or stalled client.
        turn_finished.notify_waiters();
        match serde_json::to_value(status) {
            Ok(params) => {
                if let Err(error) = send_notification(notifications, protocol::method::TURN_QUEUE_STATUS, params).await
                {
                    tracing::warn!(target: "vtcode.desktop", %error, "late steer admission could not publish its queue removal");
                }
            }
            Err(error) => {
                tracing::warn!(target: "vtcode.desktop", %error, "late steer admission queue snapshot could not be serialized");
            }
        }
    }
}

pub(super) async fn handle_turn_steer(context: &ServiceContext, params: protocol::TurnSteerParams) -> Result<Value> {
    if params.text.is_empty() {
        bail!("steered prompt is empty");
    }
    // Registration and channel handoff share one lock acquisition. The
    // addressed row stays owned by the client until the runtime's terminal
    // acknowledgment arrives; no lock is held while awaiting it.
    let (steered, receipt_id, queue_depth) = {
        let mut state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("session is not selected");
        }
        let queue_position = params
            .entry_id
            .as_deref()
            .and_then(|entry_id| state.queue.iter().position(|queued| queued.entry_id() == entry_id));
        let queued_input_matches = match params.entry_id.as_deref() {
            Some(_) => {
                state.queued_steer_entry_id.is_none()
                    && queue_position.is_some_and(|position| {
                        state
                            .queue
                            .get(position)
                            .is_some_and(|queued| queued.input.text == params.text && !queued.input.has_attachments())
                    })
            }
            None => true,
        };
        let turn_id = state.active_turn_id.clone();
        let steering = state
            .runtime
            .as_ref()
            .and_then(|runtime| stop_requests::host_steering_sender(&runtime.stop));
        let receipt_id = format!("sr-{}", uuid::Uuid::new_v4());
        let steered = if queued_input_matches && turn_id.is_some() {
            match steering {
                Some(sender) => {
                    let (steer, receipt) = FollowUpSteer::channel(params.text.clone());
                    if sender.send(SteeringMessage::FollowUpInput(steer)).is_ok() {
                        if params.entry_id.is_some() {
                            state.queued_steer_entry_id.clone_from(&params.entry_id);
                        }
                        let pending = PendingSteer {
                            session_id: params.session_id.clone(),
                            turn_id: turn_id.clone().unwrap_or_default(),
                            receipt_id: receipt_id.clone(),
                            entry_id: params.entry_id.clone().unwrap_or_default(),
                            text: params.text.clone(),
                        };
                        let state = context.state.clone();
                        let notifications = context.notifications.clone();
                        let turn_finished = context.turn_finished.clone();
                        let receipt_started = Instant::now();
                        tokio::spawn(async move {
                            tracing::debug!(
                                target: "vtcode.desktop",
                                session_id = %pending.session_id,
                                turn_id = %pending.turn_id,
                                receipt_id = %pending.receipt_id,
                                entry_id = %pending.entry_id,
                                text_bytes = pending.text.len(),
                                "steer handed to runtime"
                            );
                            // A wedged runtime may never reach a steering
                            // boundary. Pin the receipt so a timeout does not
                            // consume it: release the reservation at 5 s to
                            // unblock the FIFO, then keep waiting for the real
                            // outcome. A late admission still changed model
                            // history, so its paired queued row must be consumed.
                            let mut receipt = std::pin::pin!(receipt);
                            match timeout(STEER_RECEIPT_TIMEOUT, &mut receipt).await {
                                Ok(outcome) => {
                                    let outcome = outcome
                                        .unwrap_or(SteerOutcome::Rejected { reason: SteerRejection::Superseded });
                                    tracing::debug!(
                                        target: "vtcode.desktop",
                                        session_id = %pending.session_id,
                                        turn_id = %pending.turn_id,
                                        receipt_id = %pending.receipt_id,
                                        elapsed_ms = receipt_started.elapsed().as_millis() as u64,
                                        outcome = ?outcome,
                                        "steer receipt resolved"
                                    );
                                    resolve_steer_receipt(state, notifications, turn_finished, pending, outcome).await;
                                }
                                Err(_) => {
                                    tracing::warn!(
                                        target: "vtcode.desktop",
                                        session_id = %pending.session_id,
                                        turn_id = %pending.turn_id,
                                        receipt_id = %pending.receipt_id,
                                        elapsed_ms = receipt_started.elapsed().as_millis() as u64,
                                        "steer receipt lease expired; releasing queue reservation"
                                    );
                                    let late = pending.clone();
                                    resolve_steer_receipt(
                                        state.clone(),
                                        notifications.clone(),
                                        turn_finished.clone(),
                                        pending,
                                        SteerOutcome::Rejected { reason: SteerRejection::Superseded },
                                    )
                                    .await;
                                    if matches!(receipt.await, Ok(SteerOutcome::Accepted { .. })) {
                                        tracing::warn!(
                                            target: "vtcode.desktop",
                                            session_id = %late.session_id,
                                            turn_id = %late.turn_id,
                                            receipt_id = %late.receipt_id,
                                            "steer admitted after receipt lease expiry; consuming queued row"
                                        );
                                        consume_late_steer_row(&state, &notifications, &turn_finished, &late).await;
                                    }
                                }
                            }
                        });
                        true
                    } else {
                        false
                    }
                }
                None => false,
            }
        } else {
            false
        };
        (steered, receipt_id, state.queue.len())
    };
    let result = protocol::TurnSteerResult {
        session_id: params.session_id,
        steered,
        queue_depth,
        pending: steered,
        receipt_id,
    };
    Ok(serde_json::to_value(result)?)
}
