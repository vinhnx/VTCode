//! Derived signals computed from backend events without view state.

use super::*;

/// CLI-equivalent background count: matrix tasks whose projected delegated
/// status is still loading. Mirrors the `matrix_projection_entries` statuses
/// (`Queued`/`Running`/`Waiting`) through `LocalAgentEntry::is_loading`
/// (`queued`/`running`/`waiting`), so both surfaces feed the shared loading
/// model from the same signal.
pub(super) fn matrix_loading_count(snapshot: &vtcode_exec_events::matrix::MatrixSnapshot) -> usize {
    use vtcode_exec_events::matrix::{MatrixLifecycle, MatrixTaskStatus};
    if snapshot.lifecycle == MatrixLifecycle::Cancelled {
        return 0;
    }
    snapshot
        .tasks
        .iter()
        .filter(|task| match task.status {
            MatrixTaskStatus::Queued | MatrixTaskStatus::Assigned | MatrixTaskStatus::Executed => true,
            MatrixTaskStatus::Verified => snapshot.lifecycle != MatrixLifecycle::Succeeded,
            MatrixTaskStatus::Failed
            | MatrixTaskStatus::Interrupted
            | MatrixTaskStatus::TimedOut
            | MatrixTaskStatus::CleanupUncertain => false,
        })
        .count()
}

pub(in super::super) fn item_update_identity(event: &BackendEvent) -> Option<(&str, Option<&str>, &str)> {
    let BackendEvent::ThreadEvent(notification) = event else {
        return None;
    };
    let vtcode_exec_events::ThreadEvent::ItemUpdated(update) = notification.event.event() else {
        return None;
    };
    Some((&notification.session_id, notification.turn_id.as_deref(), &update.item.id))
}

pub(super) fn is_item_update_event(event: &BackendEvent) -> bool {
    item_update_identity(event).is_some()
}

/// Identity of a plan-text delta event: `(session, turn, item)`.
pub(super) fn plan_delta_identity(event: &BackendEvent) -> Option<(&str, Option<&str>, &str)> {
    let BackendEvent::ThreadEvent(notification) = event else {
        return None;
    };
    let vtcode_exec_events::ThreadEvent::PlanDelta(delta) = notification.event.event() else {
        return None;
    };
    // A recovery snapshot is checkpoint state, not display text: never
    // merge across it, so the handler still observes it in order.
    if delta.recovery.is_some() {
        return None;
    }
    Some((&notification.session_id, notification.turn_id.as_deref(), &delta.item_id))
}

pub(super) fn is_plan_delta_event(event: &BackendEvent) -> bool {
    plan_delta_identity(event).is_some()
}

/// Whether `next` is a consecutive plan delta for the same row as
/// `previous`, so the drain may fold its text into `previous` instead of
/// processing it separately. Folding is safe because plan deltas are
/// append-only text chunks for one row: concatenation is associative, and
/// the handler's per-delta side effects (turn stamps) are idempotent for a
/// fixed identity.
pub(in super::super) fn can_batch_plan_deltas(previous: &BackendEvent, next: &BackendEvent) -> bool {
    matches!(
        (plan_delta_identity(previous), plan_delta_identity(next)),
        (Some((previous_session, previous_turn, previous_item)), Some((next_session, next_turn, next_item)))
            if previous_session == next_session && previous_turn == next_turn && previous_item == next_item
    )
}

/// Fold `next`'s plan text into `previous`. Returns `false` (leaving
/// `previous` untouched) unless `can_batch_plan_deltas` holds.
pub(in super::super) fn fold_plan_delta(previous: &mut BackendEvent, next: &BackendEvent) -> bool {
    if !can_batch_plan_deltas(previous, next) {
        return false;
    }
    let BackendEvent::ThreadEvent(previous_notification) = previous else {
        return false;
    };
    let BackendEvent::ThreadEvent(next_notification) = next else {
        return false;
    };
    let vtcode_exec_events::ThreadEvent::PlanDelta(previous_delta) = previous_notification.event.event_mut() else {
        return false;
    };
    let vtcode_exec_events::ThreadEvent::PlanDelta(next_delta) = next_notification.event.event() else {
        return false;
    };
    previous_delta.delta.push_str(&next_delta.delta);
    true
}

pub(in super::super) fn can_coalesce_item_updates(previous: &BackendEvent, next: &BackendEvent) -> bool {
    // Tool output updates may carry deltas, unlike the other item snapshots:
    // the handler merges each chunk against current row state, so dropping
    // an intermediate delta would lose its chunk. Only cumulative snapshot
    // updates (text and other items) may be coalesced to the newest.
    if matches!(next, BackendEvent::ThreadEvent(notification)
        if matches!(notification.event.event(), vtcode_exec_events::ThreadEvent::ItemUpdated(update)
            if matches!(update.item.details, vtcode_exec_events::ThreadItemDetails::ToolOutput(_))))
    {
        return false;
    }
    matches!(
        (item_update_identity(previous), item_update_identity(next)),
        (Some((previous_session, previous_turn, previous_item)), Some((next_session, next_turn, next_item)))
            if previous_session == next_session && previous_turn == next_turn && previous_item == next_item
    )
}
