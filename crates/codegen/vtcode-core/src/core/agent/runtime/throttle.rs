//! Bounded update throttle shared by the streaming lifecycle paths.
//!
//! Streaming UI protocols carry the accumulated text as a full snapshot, so a
//! fixed byte threshold alone is not enough: a long response would spend
//! quadratic wire bytes, while a fixed event budget would freeze the UI partway
//! through the response. Output snapshots therefore advance only after both an
//! absolute minimum and a proportional amount of new content has accumulated.
//! Proportional growth keeps snapshot amplification bounded between heartbeats.
//!
//! A time-based heartbeat keeps the small-snapshot portion of a slow provider
//! visibly moving even when its new content has not reached the proportional
//! threshold. The heartbeat is disabled once the last snapshot reaches 64 KiB
//! and always requires at least `min_bytes` of new content, so a large slow
//! response cannot recreate quadratic snapshot amplification. Large responses
//! therefore bound un-emitted content backlog rather than wall-clock refresh:
//! a strict time bound would require delta events instead of full snapshots.
//! Streams that must stay terse (reasoning snapshots) can additionally pass a
//! hard `max_events` budget.
//!
//! The throttle owns only the accounting; the authoritative accumulated text
//! lives on the lifecycle emitter, which always emits a final lossless
//! snapshot on completion. This keeps live and replay streams consistent.
use std::time::{Duration, Instant};

/// Maximum visible pause for small snapshots while a slow provider continues
/// adding content. The heartbeat is evaluated on the next delta; completion
/// always flushes the authoritative final snapshot.
const MAX_UPDATE_INTERVAL: Duration = Duration::from_secs(2);
/// Heartbeats stop at this snapshot size so large slow responses rely on
/// proportional growth instead of repeatedly sending nearly complete bodies.
const HEARTBEAT_MAX_BYTES: usize = 64 * 1024;
/// Require at least one eighth of the last snapshot's size before advancing
/// again, in addition to the stream-specific absolute byte threshold.
const GROWTH_DIVISOR: usize = 8;

#[derive(Debug, Clone, Default)]
pub(super) struct UpdateThrottle {
    events: usize,
    last_emit_len: usize,
    last_emit_at: Option<Instant>,
}

impl UpdateThrottle {
    pub(super) const fn new() -> Self {
        Self { events: 0, last_emit_len: 0, last_emit_at: None }
    }

    /// Whether an intermediate snapshot should be emitted now.
    ///
    /// `max_events` is a hard budget for streams that must stay terse. Output
    /// streams pass `None`: proportional growth bounds their aggregate wire
    /// cost without ever stopping mid-response. A bounded small-snapshot
    /// heartbeat preserves early liveness for slow providers.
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
        self.last_emit_len < HEARTBEAT_MAX_BYTES
            && growth >= min_bytes
            && self
                .last_emit_at
                .is_some_and(|last_emit_at| now.saturating_duration_since(last_emit_at) >= MAX_UPDATE_INTERVAL)
    }

    /// Record an emission against the instant it was decided, so callers can
    /// keep the decision and its accounting on the same clock.
    pub(super) fn record_at(&mut self, current_len: usize, now: Instant) {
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
        self.last_emit_len = 0;
        self.last_emit_at = None;
    }
}
