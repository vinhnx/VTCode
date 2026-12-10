//! One prompt turn: stream the agent's events, honour Ctrl+C, and close the
//! turn's items once every update the agent sent has been mapped.

use agent_client_protocol::v1::schema::{ContentBlock, StopReason, TextContent};
use anyhow::Result;
use tokio::sync::mpsc;
use vtcode_core::exec::events::{ThreadEvent, ThreadItemDetails};

use super::session::{AgentSession, explain_agent_error};

/// What a finished turn produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TurnOutput {
    /// The agent's messages, in order, separated by blank lines.
    pub(super) text: String,
    pub(super) stop_reason: StopReason,
}

/// The agent kept working after a cancel and the user interrupted again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{agent} did not stop after the cancel request; ending the session")]
pub(super) struct TurnAbandoned {
    pub(super) agent: &'static str,
}

/// Where a turn reports what happens. The runtime never writes to the
/// terminal itself: line mode prints, and the TUI host paints, so a stray
/// write cannot corrupt a full-screen session.
pub(super) trait TurnObserver: Send {
    /// One mapped event, in order.
    fn event(&mut self, event: &ThreadEvent);
    /// A status line for the user (for example that a cancel was sent).
    fn notice(&mut self, notice: &str);
}

/// Run one turn. The first interrupt sends `session/cancel` (which also
/// answers pending permission requests `cancelled`); a second one abandons a
/// turn the agent does not wind down, and the caller ends the session.
pub(super) async fn run_turn(
    session: &mut AgentSession,
    prompt: String,
    observer: &mut dyn TurnObserver,
    interrupts: &mut mpsc::UnboundedReceiver<()>,
) -> Result<TurnOutput> {
    while interrupts.try_recv().is_ok() {}
    let AgentSession { client, handler, events, session_id, .. } = session;
    let mut collected = Vec::new();
    let mut cancel_sent = false;
    let response = {
        let prompt_call = client.prompt(session_id, vec![ContentBlock::Text(TextContent::new(prompt))]);
        tokio::pin!(prompt_call);
        loop {
            tokio::select! {
                biased;
                Some(event) = events.recv() => observe(&event, observer, &mut collected),
                Some(()) = interrupts.recv() => {
                    if cancel_sent {
                        // Close what the turn opened so every started item
                        // and permission request is paired for observers.
                        handler.finish_turn(false);
                        while let Ok(event) = events.try_recv() {
                            observe(&event, observer, &mut collected);
                        }
                        return Err(TurnAbandoned { agent: client.preset().display_name }.into());
                    }
                    cancel_sent = true;
                    observer.notice("Cancelling the turn (press Ctrl+C again to end the session)...");
                    if let Err(error) = client.cancel(session_id) {
                        tracing::warn!(error = %format!("{error:#}"), "failed to send session/cancel");
                    }
                }
                response = &mut prompt_call => break response,
            }
        }
    };
    let succeeded = matches!(&response, Ok(response) if response.stop_reason == StopReason::EndTurn);
    handler.finish_turn(succeeded);
    while let Ok(event) = events.try_recv() {
        observe(&event, observer, &mut collected);
    }
    let response =
        response.map_err(|error| explain_agent_error(client.preset(), &client.agent().auth_methods, error))?;
    Ok(TurnOutput {
        text: collected.join("\n\n"),
        stop_reason: response.stop_reason,
    })
}

fn observe(event: &ThreadEvent, observer: &mut dyn TurnObserver, collected: &mut Vec<String>) {
    if let ThreadEvent::ItemCompleted(completed) = event
        && let ThreadItemDetails::AgentMessage(message) = &completed.item.details
        && !message.text.trim().is_empty()
    {
        collected.push(message.text.clone());
    }
    observer.event(event);
}

/// A one-line notice for a stop reason other than a normal end of turn.
#[must_use]
pub(super) fn stop_reason_notice(agent_label: &str, stop_reason: StopReason) -> Option<String> {
    match stop_reason {
        StopReason::EndTurn => None,
        StopReason::Cancelled => Some("Turn cancelled.".to_string()),
        StopReason::MaxTokens => Some(format!("{agent_label} stopped: it reached its token limit.")),
        StopReason::MaxTurnRequests => {
            Some(format!("{agent_label} stopped: it reached its request limit for one turn."))
        }
        StopReason::Refusal => Some(format!("{agent_label} declined to continue this turn.")),
        // `StopReason` is non-exhaustive; name any future reason as-is.
        other => Some(format!("{agent_label} stopped ({other:?}).")),
    }
}
