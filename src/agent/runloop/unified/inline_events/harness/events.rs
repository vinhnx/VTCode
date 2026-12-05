//! Constructors for the `ThreadEvent`s the harness emitter records.

use serde_json::Value;
use uuid::Uuid;
use vtcode_core::core::agent::events::{
    tool_invocation_completed_event as shared_tool_invocation_completed_event,
    tool_output_completed_event as shared_tool_output_completed_event,
    tool_output_delta_event as shared_tool_output_delta_event,
    tool_output_started_event as shared_tool_output_started_event,
    tool_output_updated_event as shared_tool_output_updated_event, tool_started_event as shared_tool_started_event,
};
use vtcode_core::exec::events::{
    AppPreviewItem, CompactionMode, CompactionTrigger, HarnessEventItem, HarnessEventKind, ItemCompletedEvent,
    ThreadCompactBoundaryEvent, ThreadCompletedEvent, ThreadCompletionSubtype, ThreadEvent, ThreadItem,
    ThreadItemDetails, ToolCallStatus, ToolOutcome, TurnBlockedEvent, TurnCompletedEvent, TurnFailedEvent,
    TurnStartedEvent, Usage,
};

pub(crate) fn tool_started_event(
    item_id: String,
    tool_name: &str,
    args: Option<&Value>,
    tool_call_id: Option<&str>,
) -> ThreadEvent {
    shared_tool_started_event(item_id, tool_name, args, tool_call_id)
}

pub(crate) fn tool_invocation_completed_event(
    item_id: String,
    tool_name: &str,
    args: Option<&Value>,
    tool_call_id: Option<&str>,
    status: ToolCallStatus,
) -> ThreadEvent {
    shared_tool_invocation_completed_event(item_id, tool_name, args, tool_call_id, status, ToolOutcome::Success)
}

pub(crate) fn tool_output_started_event(call_item_id: String, tool_call_id: Option<&str>) -> ThreadEvent {
    shared_tool_output_started_event(call_item_id, tool_call_id)
}

pub(crate) fn tool_output_completed_event(
    call_item_id: String,
    tool_call_id: Option<&str>,
    status: ToolCallStatus,
    exit_code: Option<i32>,
    spool_path: Option<&str>,
    output: impl Into<String>,
    app_previews: Vec<AppPreviewItem>,
) -> ThreadEvent {
    shared_tool_output_completed_event(call_item_id, tool_call_id, status, exit_code, spool_path, output, app_previews)
}

pub(crate) fn tool_updated_event(
    call_item_id: String,
    tool_call_id: Option<&str>,
    output: impl Into<String>,
) -> ThreadEvent {
    shared_tool_output_updated_event(call_item_id, tool_call_id, output)
}

pub(crate) fn tool_delta_event(
    call_item_id: String,
    tool_call_id: Option<&str>,
    output: impl Into<String>,
) -> ThreadEvent {
    shared_tool_output_delta_event(call_item_id, tool_call_id, output)
}

pub(crate) fn turn_started_event() -> ThreadEvent {
    ThreadEvent::TurnStarted(TurnStartedEvent::default())
}

pub(crate) fn turn_completed_event(usage: Usage) -> ThreadEvent {
    turn_completed_event_with_sessions(usage, Vec::new())
}

pub(crate) fn turn_completed_event_with_sessions(usage: Usage, sessions: Vec<String>) -> ThreadEvent {
    ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: None,
        completed_at: Some(Box::new(chrono::Utc::now().to_rfc3339())),
        usage,
        in_progress_exec_sessions: sessions
            .into_iter()
            .take(vtcode_core::exec::events::MAX_IN_PROGRESS_EXEC_SESSIONS)
            .collect(),
    })
}

pub(crate) fn turn_failed_event(message: impl Into<String>, usage: Option<Usage>) -> ThreadEvent {
    ThreadEvent::TurnFailed(TurnFailedEvent { completed_at: None, message: message.into(), usage })
}

pub(crate) fn turn_blocked_event(event: TurnBlockedEvent) -> ThreadEvent {
    ThreadEvent::TurnBlocked(Box::new(event))
}

pub(crate) fn thread_completed_event(
    thread_id: impl Into<String>,
    session_id: impl Into<String>,
    subtype: ThreadCompletionSubtype,
    outcome_code: impl Into<String>,
    result: Option<String>,
    stop_reason: Option<String>,
    usage: Usage,
    total_cost_usd: Option<serde_json::Number>,
    num_turns: usize,
) -> ThreadEvent {
    ThreadEvent::ThreadCompleted(Box::new(ThreadCompletedEvent {
        completed_at: None,
        thread_id: thread_id.into(),
        session_id: session_id.into(),
        subtype,
        outcome_code: outcome_code.into(),
        result,
        stop_reason,
        usage,
        total_cost_usd,
        num_turns,
    }))
}

pub(crate) fn compact_boundary_event(
    thread_id: impl Into<String>,
    trigger: CompactionTrigger,
    mode: CompactionMode,
    original_message_count: usize,
    compacted_message_count: usize,
    history_artifact_path: Option<String>,
    segment_transition: Option<&crate::agent::runloop::unified::state::RequestSegmentTransition>,
) -> ThreadEvent {
    ThreadEvent::ThreadCompactBoundary(Box::new(ThreadCompactBoundaryEvent {
        thread_id: thread_id.into(),
        trigger,
        mode,
        original_message_count,
        compacted_message_count,
        history_artifact_path,
        previous_segment_id: segment_transition.and_then(|transition| transition.previous_segment_id.clone()),
        new_segment_id: segment_transition.map(|transition| transition.new_segment_id.clone()),
        previous_prefix_hash: segment_transition.and_then(|transition| transition.previous_prefix_hash.clone()),
        new_prefix_hash: segment_transition.and_then(|transition| transition.previous_prefix_hash.clone()),
        previous_catalog_hash: segment_transition.and_then(|transition| transition.previous_catalog_hash.clone()),
        new_catalog_hash: segment_transition.and_then(|transition| transition.previous_catalog_hash.clone()),
    }))
}

pub(crate) fn harness_event(
    event: HarnessEventKind,
    message: Option<String>,
    path: Option<String>,
    attempt: Option<u32>,
    error_category: Option<String>,
) -> ThreadEvent {
    harness_event_with_duration(event, message, path, attempt, error_category, None)
}

/// Harness event for peer-session messaging, carrying the peer session and
/// the mailbox message id as `correlation_id` so a received answer links
/// back to the `SessionMessageSent` event from `ask_session`.
pub(crate) fn harness_session_message_event(
    event: HarnessEventKind,
    message: Option<String>,
    peer_session: Option<String>,
    correlation_id: Option<String>,
) -> ThreadEvent {
    let mut item = HarnessEventItem::new(event);
    item.message = message;
    item.session_id = peer_session;
    item.correlation_id = correlation_id;
    ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: format!("harness-{}", Uuid::new_v4()),
            details: ThreadItemDetails::Harness(Box::new(item)),
        },
    })
}

pub(crate) fn tool_outcome_observation_event(
    tool_name: &str,
    attempts: u32,
    duration_ms: u64,
    error_category: Option<String>,
) -> ThreadEvent {
    harness_event_with_duration(
        HarnessEventKind::ToolLatencyRecorded,
        Some(format!("{tool_name} completed in {duration_ms}ms")),
        None,
        Some(attempts.max(1)),
        error_category,
        Some(duration_ms),
    )
}

pub(super) fn harness_event_with_duration(
    event: HarnessEventKind,
    message: Option<String>,
    path: Option<String>,
    attempt: Option<u32>,
    error_category: Option<String>,
    duration_ms: Option<u64>,
) -> ThreadEvent {
    ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: format!("harness-{}", Uuid::new_v4()),
            details: ThreadItemDetails::Harness(Box::new(HarnessEventItem {
                event,
                message,
                command: None,
                path,
                exit_code: None,
                attempt,
                error_category,
                duration_ms,
                task_id: None,
                session_id: None,
                correlation_id: None,
                exec_session_id: None,
                status: None,
                transcript_path: None,
                archive_path: None,
            })),
        },
    })
}
