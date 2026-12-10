//! Turn and thread lifecycle events the host adds around the agent's own
//! events, so a desktop host sees every submission end.

use agent_client_protocol::v1::schema::StopReason;
use vtcode_core::exec::events::{
    ThreadCompletedEvent, ThreadCompletionSubtype, ThreadEvent, TurnCompletedEvent, TurnFailedEvent,
};

pub(super) fn turn_completed() -> ThreadEvent {
    ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: None,
        completed_at: Some(Box::new(chrono::Utc::now().to_rfc3339())),
        usage: Default::default(),
        in_progress_exec_sessions: Vec::new(),
    })
}

pub(super) fn turn_failed(message: String) -> ThreadEvent {
    ThreadEvent::TurnFailed(TurnFailedEvent {
        completed_at: Some(Box::new(chrono::Utc::now().to_rfc3339())),
        message,
        usage: None,
    })
}

/// The terminal event for a finished turn: a cancelled turn failed, every
/// other stop reason completed it (with the notice the user saw).
#[must_use]
pub(super) fn turn_end_event(stop_reason: StopReason, notice: Option<String>) -> ThreadEvent {
    match (stop_reason, notice) {
        (StopReason::Cancelled, notice) => turn_failed(notice.unwrap_or_else(|| "Turn cancelled.".to_string())),
        _ => turn_completed(),
    }
}

const fn thread_outcome_code(subtype: ThreadCompletionSubtype) -> &'static str {
    match subtype {
        ThreadCompletionSubtype::Cancelled => "cancelled",
        ThreadCompletionSubtype::ErrorDuringExecution => "error",
        _ => "success",
    }
}

#[must_use]
pub(super) fn thread_completed(session_id: String, subtype: ThreadCompletionSubtype, num_turns: usize) -> ThreadEvent {
    ThreadEvent::ThreadCompleted(Box::new(ThreadCompletedEvent {
        completed_at: Some(chrono::Utc::now().to_rfc3339()),
        thread_id: session_id.clone(),
        session_id,
        subtype,
        outcome_code: thread_outcome_code(subtype).to_string(),
        result: None,
        stop_reason: None,
        usage: Default::default(),
        total_cost_usd: None,
        num_turns,
    }))
}
