//! Bounded update throttle shared by the streaming lifecycle paths.
//!
//! Streaming UI protocols carry the accumulated text as a full snapshot, so a
//! fixed byte threshold alone is not enough: a long response would spend
//! quadratic wire bytes, while a fixed event budget would freeze the UI partway
//! through the response. Output snapshots therefore advance only after both an
//! absolute minimum and a proportional amount of new content has accumulated.
//! Proportional growth keeps snapshot amplification bounded between heartbeats.
//!
//! A time-based heartbeat keeps a slow provider visibly moving even when its
//! new content has not reached the proportional threshold. The heartbeat has a
//! hard per-turn event budget and always requires at least `min_bytes` of new
//! content, so it cannot recreate quadratic snapshot amplification. Large
//! responses therefore bound un-emitted content backlog rather than wall-clock
//! refresh: a strict time bound would require delta events instead of full
//! snapshots. Streams that must stay terse (reasoning snapshots) can
//! additionally pass a hard `max_events` budget.
//!
//! The throttle owns only the accounting; the authoritative accumulated text
//! lives on the lifecycle emitter, which always emits a final lossless
//! snapshot on completion. This keeps live and replay streams consistent.
use std::time::{Duration, Instant};

/// Maximum visible pause while a slow provider continues adding content.
/// The heartbeat is evaluated on the next delta; completion always flushes the
/// authoritative final snapshot.
const MAX_UPDATE_INTERVAL: Duration = Duration::from_millis(500);
/// Hard per-turn heartbeat budget. Once exhausted, only proportional-growth
/// snapshots emit, bounding aggregate full-snapshot bytes on very slow streams.
const MAX_HEARTBEAT_EVENTS: usize = 16;
/// Require at least one eighth of the last snapshot's size before advancing
/// again, in addition to the stream-specific absolute byte threshold.
const GROWTH_DIVISOR: usize = 8;

#[derive(Debug, Clone, Default)]
pub(super) struct UpdateThrottle {
    events: usize,
    heartbeats: usize,
    last_emit_len: usize,
    last_emit_at: Option<Instant>,
}

impl UpdateThrottle {
    pub(super) const fn new() -> Self {
        Self {
            events: 0,
            heartbeats: 0,
            last_emit_len: 0,
            last_emit_at: None,
        }
    }

    /// Whether an intermediate snapshot should be emitted now.
    ///
    /// `max_events` is a hard budget for streams that must stay terse. Output
    /// streams pass `None`: proportional growth bounds their aggregate wire
    /// cost without ever stopping mid-response. A budgeted heartbeat preserves
    /// liveness for slow providers without reopening quadratic snapshot growth.
    pub(super) fn should_emit(
        &self,
        current_len: usize,
        eager: bool,
        min_bytes: usize,
        max_events: Option<usize>,
        now: Instant,
    ) -> bool {
        if max_events.is_some_and(|max_events| self.events >= max_events) {
            return false;
        }
        if eager {
            return true;
        }
        let growth = current_len.saturating_sub(self.last_emit_len);
        if growth == 0 {
            return false;
        }
        let growth_threshold = min_bytes.max(self.last_emit_len / GROWTH_DIVISOR);
        if growth >= growth_threshold {
            return true;
        }
        self.heartbeats < MAX_HEARTBEAT_EVENTS
            && growth >= min_bytes
            && self
                .last_emit_at
                .is_some_and(|last_emit_at| now.saturating_duration_since(last_emit_at) >= MAX_UPDATE_INTERVAL)
    }

    /// Record an emission against the instant it was decided, so callers can
    /// keep the decision and its accounting on the same clock. `eager` marks
    /// first snapshots and reasoning stage updates, which are never heartbeats.
    pub(super) fn record_at(&mut self, current_len: usize, now: Instant, eager: bool) {
        let growth = current_len.saturating_sub(self.last_emit_len);
        let growth_threshold = self.last_emit_len / GROWTH_DIVISOR;
        if !eager && growth < growth_threshold {
            self.heartbeats += 1;
        }
        self.events += 1;
        self.last_emit_len = current_len;
        self.last_emit_at = Some(now);
    }

    /// Advance the last-emitted length marker without counting an event.
    /// Used when a snapshot is emitted outside the throttle's accounting
    /// (e.g. the first reasoning snapshot before reasoning has "started").
    pub(super) fn advance_to(&mut self, current_len: usize) {
        self.last_emit_len = current_len;
    }

    /// Whether no snapshot has been emitted yet — the first-update eager signal.
    pub(super) fn is_first(&self) -> bool {
        self.events == 0
    }

    /// Reset the throttle for a new turn.
    pub(super) fn reset(&mut self) {
        self.events = 0;
        self.heartbeats = 0;
        self.last_emit_len = 0;
        self.last_emit_at = None;
    }
}
