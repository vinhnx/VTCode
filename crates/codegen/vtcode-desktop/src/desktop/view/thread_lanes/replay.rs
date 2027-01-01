//! The events of a parked thread, kept small while it works unseen.

use super::super::backend_events::{can_coalesce_item_updates, fold_plan_delta, item_update_identity};
use super::super::runtime_items::LIVE_OUTPUT_LIMIT;
use super::*;
use vtcode_desktop_protocol::live_events::append_tool_output_delta;
use vtcode_exec_events::{ThreadItemDetails, ToolOutputItem};

/// How far back an update looks for the previous event of its item. Tools that
/// run at the same time take turns, so that event is seldom the newest one.
const FOLD_WINDOW: usize = 32;

/// Keep `next` for the replay. It joins an earlier event when nothing is lost by
/// it, so a long turn does not pile up every snapshot and output chunk.
pub(super) fn remember(replay: &mut VecDeque<ReceivedEvent>, next: ReceivedEvent) {
    let ReceivedEvent { at, event } = next;
    let earlier = match item_id(&event) {
        Some(id) => replay
            .iter_mut()
            .rev()
            .take(FOLD_WINDOW)
            .find(|earlier| item_id(&earlier.event) == Some(id)),
        None => replay.back_mut(),
    };
    let rest = match earlier {
        Some(earlier) => fold(&mut earlier.event, event),
        None => Some(event),
    };
    if let Some(event) = rest {
        replay.push_back(ReceivedEvent { at, event });
    }
}

/// The item whose content the event changes.
fn item_id(event: &BackendEvent) -> Option<&str> {
    match event {
        BackendEvent::TextDelta(delta) => Some(&delta.item_id),
        BackendEvent::ThreadEvent(notification) => match notification.event.event() {
            ThreadEvent::ItemStarted(event) => Some(&event.item.id),
            ThreadEvent::ItemUpdated(event) => Some(&event.item.id),
            ThreadEvent::ItemCompleted(event) => Some(&event.item.id),
            ThreadEvent::PlanDelta(delta) => Some(&delta.item_id),
            _ => None,
        },
        _ => None,
    }
}

/// Merge `next` into `previous`, or give it back.
fn fold(previous: &mut BackendEvent, next: BackendEvent) -> Option<BackendEvent> {
    if fold_plan_delta(previous, &next) {
        return None;
    }
    if can_coalesce_item_updates(previous, &next) {
        *previous = next;
        return None;
    }
    let next = fold_output_chunk(previous, next)?;
    match (previous, next) {
        (BackendEvent::TextDelta(previous), BackendEvent::TextDelta(next))
            if previous.session_id == next.session_id
                && previous.turn_id == next.turn_id
                && previous.item_id == next.item_id
                && previous.offset.saturating_add(previous.delta.len()) == next.offset =>
        {
            previous.delta.push_str(&next.delta);
            None
        }
        (previous @ BackendEvent::Subagents(_), next @ BackendEvent::Subagents(_))
        | (previous @ BackendEvent::ContextUsage(_), next @ BackendEvent::ContextUsage(_))
        | (previous @ BackendEvent::ModelsChanged, next @ BackendEvent::ModelsChanged) => {
            *previous = next;
            None
        }
        (_, next) => Some(next),
    }
}

fn output_chunk(event: &mut BackendEvent) -> Option<&mut ToolOutputItem> {
    let BackendEvent::ThreadEvent(notification) = event else {
        return None;
    };
    let ThreadEvent::ItemUpdated(update) = notification.event.event_mut() else {
        return None;
    };
    match &mut update.item.details {
        ThreadItemDetails::ToolOutput(output) if output.is_delta == Some(true) => Some(output),
        _ => None,
    }
}

/// Append a chunk of tool output to the chunk before it. The transcript shows no
/// more than the last [`LIVE_OUTPUT_LIMIT`] bytes, so older ones are dropped.
fn fold_output_chunk(previous: &mut BackendEvent, mut next: BackendEvent) -> Option<BackendEvent> {
    if item_update_identity(previous) != item_update_identity(&next) {
        return Some(next);
    }
    let (Some(kept), Some(chunk)) = (output_chunk(previous), output_chunk(&mut next)) else {
        return Some(next);
    };
    append_tool_output_delta(kept, chunk.clone());
    if kept.output.len() > 2 * LIVE_OUTPUT_LIMIT {
        // One byte above the limit tells the transcript that text is missing.
        let start = kept.output.floor_char_boundary(kept.output.len() - LIVE_OUTPUT_LIMIT - 1);
        kept.output = kept.output.split_off(start);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_exec_events::{ItemCompletedEvent, ItemUpdatedEvent, ThreadItem, ToolCallStatus, VersionedThreadEvent};

    fn item(id: &str, output: &str, delta: bool) -> ThreadItem {
        ThreadItem {
            id: id.into(),
            context: None,
            details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
                call_id: "call".into(),
                tool_call_id: None,
                spool_path: None,
                output: output.into(),
                is_delta: delta.then_some(true),
                exit_code: None,
                status: ToolCallStatus::InProgress,
                app_previews: Vec::new(),
                subagent_ids: Vec::new(),
            })),
        }
    }

    fn received(event: ThreadEvent) -> ReceivedEvent {
        ReceivedEvent {
            at: Instant::now(),
            event: BackendEvent::ThreadEvent(ThreadEventNotification {
                session_id: "thread".into(),
                turn_id: Some("turn".into()),
                event: VersionedThreadEvent::new(event),
            }),
        }
    }

    fn chunk(id: &str, output: &str) -> ReceivedEvent {
        received(ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: item(id, output, true) }))
    }

    fn outputs(replay: &mut VecDeque<ReceivedEvent>) -> Vec<String> {
        replay
            .iter_mut()
            .filter_map(|kept| output_chunk(&mut kept.event).map(|output| output.output.clone()))
            .collect()
    }

    #[test]
    fn chunks_of_commands_that_take_turns_join_their_own_command() {
        let mut replay = VecDeque::new();
        for (id, output) in [("a", "1"), ("b", "x"), ("a", "2"), ("b", "y")] {
            remember(&mut replay, chunk(id, output));
        }
        assert_eq!(outputs(&mut replay), ["12", "xy"]);
    }

    #[test]
    fn a_chunk_never_joins_a_snapshot_or_passes_the_end_of_its_item() {
        let mut replay = VecDeque::new();
        remember(&mut replay, received(ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: item("a", "all", false) })));
        remember(&mut replay, chunk("a", "1"));
        remember(
            &mut replay,
            received(ThreadEvent::ItemCompleted(ItemCompletedEvent { item: item("a", "end", false) })),
        );
        remember(&mut replay, chunk("a", "2"));
        assert_eq!(replay.len(), 4);
        assert_eq!(outputs(&mut replay), ["1", "2"]);
    }

    #[test]
    fn endless_output_keeps_a_bounded_tail() {
        let mut replay = VecDeque::new();
        let block = "é".repeat(4096);
        for _ in 0..200 {
            remember(&mut replay, chunk("a", &block));
        }
        remember(&mut replay, chunk("a", "last"));
        let kept = outputs(&mut replay);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].ends_with("last"));
        assert!((LIVE_OUTPUT_LIMIT + 1..=2 * LIVE_OUTPUT_LIMIT).contains(&kept[0].len()), "{}", kept[0].len());
    }
}
