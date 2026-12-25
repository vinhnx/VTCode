//! Coalescing live-event channel from the service to desktop clients.
use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;
use vtcode_exec_events::{ThreadEvent, VersionedThreadEvent};

use super::text_delta::streamed_text_mut;

/// Shortest time between two released text deltas. Deltas that arrive sooner
/// merge, so a fast provider costs one small frame per interval instead of one
/// per token, and text is never held longer than this.
const TEXT_DELTA_INTERVAL: Duration = Duration::from_millis(40);

/// One entry of the live stream.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    /// A canonical runtime event.
    Thread(VersionedThreadEvent),
    /// Text that extends a message an earlier event started. Live only: the
    /// canonical event log keeps the snapshots.
    TextDelta {
        /// Item whose text grows.
        item_id: String,
        /// UTF-8 byte length of the text this delta extends.
        offset: usize,
        /// Text to append at `offset`.
        delta: String,
    },
}

/// Create the bounded live event channel that streams runtime events from the
/// agent runloop to the desktop service pump.
///
/// Unlike a plain bounded channel, a full queue never fails the producer:
/// `item.updated` snapshots replace the pending snapshot for the same item,
/// consecutive `plan.delta` events for one item merge into one entry, and
/// consecutive tool-output deltas for one item concatenate into one entry, so
/// a slow consumer degrades the stream instead of failing a healthy turn.
/// Text deltas for one item join, or extend that item's pending snapshot.
/// Ordered events are only dropped when the queue holds no coalescable entry,
/// and every such drop is counted for consumer-side degradation reporting.
pub fn live_event_channel(capacity: usize) -> (LiveEventSender, LiveEventReceiver) {
    assert!(capacity > 0, "live event capacity must be positive");
    let inner = std::sync::Arc::new(LiveEventQueueInner {
        capacity,
        queue: std::sync::Mutex::new(VecDeque::new()),
        senders: std::sync::atomic::AtomicUsize::new(1),
        receiver_alive: std::sync::atomic::AtomicBool::new(true),
        dropped_ordered: std::sync::atomic::AtomicU64::new(0),
        dropped_stale: std::sync::atomic::AtomicU64::new(0),
        last_text_delta: std::sync::Mutex::new(None),
        notify: tokio::sync::Notify::new(),
    });
    (LiveEventSender { inner: inner.clone() }, LiveEventReceiver { inner })
}

/// How a streaming event combines with the pending entry for the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoalesceOp {
    /// The new event is a full snapshot that supersedes the pending one.
    Replace,
    /// The new event carries incremental text appended to the pending one.
    Merge,
    /// The new event carries an output chunk appended to the pending one.
    MergeOutput,
}

/// One queue entry: a coalescable streaming event keyed by item, or an
/// ordered event that must keep its relative position.
struct LiveEventSlot {
    key: Option<String>,
    op: CoalesceOp,
    event: LiveEvent,
}

struct LiveEventQueueInner {
    capacity: usize,
    queue: std::sync::Mutex<VecDeque<LiveEventSlot>>,
    senders: std::sync::atomic::AtomicUsize,
    receiver_alive: std::sync::atomic::AtomicBool,
    dropped_ordered: std::sync::atomic::AtomicU64,
    dropped_stale: std::sync::atomic::AtomicU64,
    /// When a text delta last left the queue.
    last_text_delta: std::sync::Mutex<Option<Instant>>,
    notify: tokio::sync::Notify,
}

impl LiveEventQueueInner {
    fn classify(event: &VersionedThreadEvent) -> Option<(String, CoalesceOp)> {
        match event.event() {
            ThreadEvent::ItemUpdated(update) => {
                let op = match &update.item.details {
                    vtcode_exec_events::ThreadItemDetails::ToolOutput(output) if output.is_delta == Some(true) => {
                        CoalesceOp::MergeOutput
                    }
                    _ => CoalesceOp::Replace,
                };
                Some((update.item.id.clone(), op))
            }
            ThreadEvent::PlanDelta(delta) => Some((delta.item_id.clone(), CoalesceOp::Merge)),
            _ => None,
        }
    }

    /// Append an event, coalescing streaming updates and keeping the queue
    /// bounded. Returns `Err(())` only when the consumer half was dropped.
    fn publish(&self, event: VersionedThreadEvent) -> Result<(), ()> {
        if !self.receiver_alive.load(std::sync::atomic::Ordering::Acquire) {
            return Err(());
        }
        let mut queue = self.queue.lock().map_err(|_poisoned| ())?;
        let classified = Self::classify(&event);
        let slot_key = classified.as_ref().map(|(key, _)| key.clone());
        let slot_op = classified.as_ref().map_or(CoalesceOp::Replace, |(_, op)| *op);
        if let Some((key, op)) = classified {
            // One slot per item, regardless of coalesce op. A delta and the
            // terminal snapshot for the same long-running command must share
            // a slot: with separate slots, saturation could evict the slot
            // holding the accumulated output and the command's inline preview
            // vanished until it settled.
            let pending_slot = queue
                .iter()
                .position(|slot| slot.key.as_deref() == Some(key.as_str()))
                .and_then(|index| queue.remove(index).map(|removed| (index, removed)));
            if let Some((_index, pending)) = pending_slot {
                // A thread event for the item carries its whole text, so it
                // supersedes a pending text delta.
                let LiveEvent::Thread(pending_event) = pending.event else {
                    queue.push_back(LiveEventSlot {
                        key: Some(key),
                        op,
                        event: LiveEvent::Thread(event),
                    });
                    drop(queue);
                    self.notify.notify_waiters();
                    return Ok(());
                };
                let (merged, merged_op) = match (pending.op, op) {
                    // A full snapshot supersedes the pending delta; once a
                    // snapshot is queued a later delta is already included.
                    (_, CoalesceOp::Replace) => (event, CoalesceOp::Replace),
                    (CoalesceOp::Replace, _) => (pending_event, CoalesceOp::Replace),
                    (_, CoalesceOp::Merge) => (Self::merge_plan_deltas(pending_event, event), pending.op),
                    (_, CoalesceOp::MergeOutput) => (Self::merge_tool_output_deltas(pending_event, event), pending.op),
                };
                // Move an actively streaming item to the back so front_eviction
                // prefers quiet items; its accumulated text survives bursts.
                queue.push_back(LiveEventSlot {
                    key: Some(key),
                    op: merged_op,
                    event: LiveEvent::Thread(merged),
                });
                drop(queue);
                self.notify.notify_waiters();
                return Ok(());
            }
        }
        self.make_room(&mut queue);
        queue.push_back(LiveEventSlot {
            key: slot_key,
            op: slot_op,
            event: LiveEvent::Thread(event),
        });
        drop(queue);
        self.notify.notify_waiters();
        Ok(())
    }

    fn publish_text_delta(&self, item_id: &str, offset: usize, delta: &str) -> Result<(), ()> {
        if !self.receiver_alive.load(std::sync::atomic::Ordering::Acquire) {
            return Err(());
        }
        let mut queue = self.queue.lock().map_err(|_poisoned| ())?;
        if let Some(slot) = queue.iter_mut().find(|slot| slot.key.as_deref() == Some(item_id)) {
            let pending = match &mut slot.event {
                LiveEvent::TextDelta { offset, delta, .. } => Some((*offset, delta)),
                LiveEvent::Thread(event) => match event.event_mut() {
                    ThreadEvent::ItemUpdated(update) => streamed_text_mut(&mut update.item).map(|text| (0, text)),
                    _ => None,
                },
            };
            // Text that does not continue the pending text follows a lost
            // delta. The item's next snapshot restores it.
            if let Some((start, text)) = pending
                && start + text.len() == offset
            {
                text.push_str(delta);
            }
            return Ok(());
        }
        self.make_room(&mut queue);
        queue.push_back(LiveEventSlot {
            key: Some(item_id.to_owned()),
            op: CoalesceOp::Replace,
            event: LiveEvent::TextDelta {
                item_id: item_id.to_owned(),
                offset,
                delta: delta.to_owned(),
            },
        });
        drop(queue);
        self.notify.notify_waiters();
        Ok(())
    }

    /// Displace one entry when the queue is full.
    fn make_room(&self, queue: &mut VecDeque<LiveEventSlot>) {
        if queue.len() >= self.capacity {
            // Prefer displacing a stale streaming entry over dropping an
            // ordered event. Active streams are at the back (see above), so a
            // quiet item is the victim rather than a running command's tail.
            let victim = queue.iter().position(|slot| slot.key.is_some());
            match victim {
                Some(index) => {
                    drop(queue.remove(index));
                    let _ = self.dropped_stale.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                None => {
                    drop(queue.pop_front());
                    let _ = self.dropped_ordered.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    }

    /// Concatenate two tool-output deltas for the same item, keeping the
    /// newest metadata and the freshest non-empty optional fields.
    fn merge_tool_output_deltas(pending: VersionedThreadEvent, next: VersionedThreadEvent) -> VersionedThreadEvent {
        let (pending, next) = (pending.into_event(), next.into_event());
        match (pending, next) {
            (ThreadEvent::ItemUpdated(older), ThreadEvent::ItemUpdated(newer)) => {
                let (
                    vtcode_exec_events::ThreadItemDetails::ToolOutput(older_output),
                    vtcode_exec_events::ThreadItemDetails::ToolOutput(newer_output),
                ) = (&older.item.details, &newer.item.details)
                else {
                    return VersionedThreadEvent::new(ThreadEvent::ItemUpdated(newer));
                };
                let mut merged = newer.clone();
                let mut output = older_output.output.clone();
                output.push_str(&newer_output.output);
                merged.item.details =
                    vtcode_exec_events::ThreadItemDetails::ToolOutput(Box::new(vtcode_exec_events::ToolOutputItem {
                        subagent_ids: if newer_output.subagent_ids.is_empty() {
                            older_output.subagent_ids.clone()
                        } else {
                            newer_output.subagent_ids.clone()
                        },
                        call_id: newer_output.call_id.clone(),
                        tool_call_id: newer_output.tool_call_id.clone().or_else(|| older_output.tool_call_id.clone()),
                        spool_path: newer_output.spool_path.clone().or_else(|| older_output.spool_path.clone()),
                        output,
                        is_delta: Some(true),
                        exit_code: newer_output.exit_code.or(older_output.exit_code),
                        status: newer_output.status.clone(),
                        app_previews: if newer_output.app_previews.is_empty() {
                            older_output.app_previews.clone()
                        } else {
                            newer_output.app_previews.clone()
                        },
                    }));
                VersionedThreadEvent::new(ThreadEvent::ItemUpdated(merged))
            }
            (_, fallback) => VersionedThreadEvent::new(fallback),
        }
    }

    /// Concatenate two `plan.delta` events for the same item, keeping the
    /// newest metadata and the freshest non-empty recovery snapshot.
    fn merge_plan_deltas(pending: VersionedThreadEvent, next: VersionedThreadEvent) -> VersionedThreadEvent {
        let (pending, next) = (pending.into_event(), next.into_event());
        match (pending, next) {
            (ThreadEvent::PlanDelta(older), ThreadEvent::PlanDelta(newer)) => {
                let mut merged = newer.clone();
                let mut text = older.delta;
                text.push_str(&newer.delta);
                merged.delta = text;
                if merged.recovery.is_none() {
                    merged.recovery = older.recovery;
                }
                VersionedThreadEvent::new(ThreadEvent::PlanDelta(merged))
            }
            (_, fallback) => VersionedThreadEvent::new(fallback),
        }
    }
}

/// Producer half of the live event channel.
pub struct LiveEventSender {
    inner: std::sync::Arc<LiveEventQueueInner>,
}

impl Clone for LiveEventSender {
    fn clone(&self) -> Self {
        let _ = self.inner.senders.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self { inner: std::sync::Arc::clone(&self.inner) }
    }
}

impl LiveEventSender {
    /// Publish one event. Coalesces streaming updates when the queue is
    /// saturated; fails only when the consumer half is gone.
    pub fn publish(&self, event: VersionedThreadEvent) -> Result<(), LiveEventSendError> {
        self.inner.publish(event).map_err(|()| LiveEventSendError(()))
    }

    /// Publish text that extends item `item_id` at byte `offset`. The item must
    /// already have been announced by a published event.
    pub fn publish_text_delta(&self, item_id: &str, offset: usize, delta: &str) -> Result<(), LiveEventSendError> {
        self.inner
            .publish_text_delta(item_id, offset, delta)
            .map_err(|()| LiveEventSendError(()))
    }
}

impl Drop for LiveEventSender {
    fn drop(&mut self) {
        let _ = self.inner.senders.fetch_sub(1, std::sync::atomic::Ordering::Release);
        self.inner.notify.notify_waiters();
    }
}

/// Consumer half of the live event channel.
pub struct LiveEventReceiver {
    inner: std::sync::Arc<LiveEventQueueInner>,
}

impl LiveEventReceiver {
    /// Receive the next runtime event, discarding text deltas.
    ///
    /// Returns `None` once every sender was dropped and the queue drained.
    pub async fn recv(&self) -> Option<VersionedThreadEvent> {
        loop {
            if let LiveEvent::Thread(event) = self.recv_live().await? {
                return Some(event);
            }
        }
    }

    /// Receive the next entry, waiting while the queue is empty. Cancel safe.
    ///
    /// A text delta that directly follows another waits for
    /// [`TEXT_DELTA_INTERVAL`] unless a later event is already queued.
    /// Returns `None` once every sender was dropped and the queue drained.
    pub async fn recv_live(&self) -> Option<LiveEvent> {
        loop {
            let notified = self.inner.notify.notified();
            let release_at = {
                let mut queue = self.inner.queue.lock().ok()?;
                let closed = self.inner.senders.load(std::sync::atomic::Ordering::Acquire) == 0;
                let release_at = self.text_delta_release(&queue, closed)?;
                if release_at.is_none() {
                    if let Some(slot) = queue.pop_front() {
                        if matches!(slot.event, LiveEvent::TextDelta { .. }) {
                            *self.inner.last_text_delta.lock().ok()? = Some(Instant::now());
                        }
                        return Some(slot.event);
                    }
                    if closed {
                        return None;
                    }
                }
                release_at
            };
            match release_at {
                Some(release_at) => {
                    let _woken = tokio::time::timeout_at(release_at, notified).await;
                }
                None => notified.await,
            }
        }
    }

    /// When the only queued entry is a text delta that must still wait, the
    /// instant it may leave. The outer `None` is a poisoned lock.
    fn text_delta_release(&self, queue: &VecDeque<LiveEventSlot>, closed: bool) -> Option<Option<Instant>> {
        let paced = !closed && queue.len() == 1 && matches!(queue.front()?.event, LiveEvent::TextDelta { .. });
        if !paced {
            return Some(None);
        }
        let last = *self.inner.last_text_delta.lock().ok()?;
        Some(last.map(|at| at + TEXT_DELTA_INTERVAL).filter(|at| *at > Instant::now()))
    }

    /// Take and reset the count of ordered events dropped under saturation.
    pub fn take_dropped_ordered(&self) -> u64 {
        self.inner.dropped_ordered.swap(0, std::sync::atomic::Ordering::Relaxed)
    }

    /// Take and reset the count of superseded streaming snapshots displaced
    /// under saturation. These are best-effort previews, not stream gaps.
    pub fn take_dropped_stale(&self) -> u64 {
        self.inner.dropped_stale.swap(0, std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for LiveEventReceiver {
    fn drop(&mut self) {
        self.inner.receiver_alive.store(false, std::sync::atomic::Ordering::Release);
        self.inner.notify.notify_waiters();
    }
}

/// The consumer half of the live event channel is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("live event consumer disconnected")]
pub struct LiveEventSendError(());
