//! Shared tracker for detecting idle gaps between dispatched LLM requests.
//!
//! Both the interactive session state (`SessionStats` in
//! `src/agent/runloop/unified/state.rs`, in the `vtcode` binary crate) and
//! the headless session state (`AgentSessionState` in
//! [`crate::core::agent::session`]) need to answer the same two questions:
//! "has a request been dispatched yet this session" and "how long has it
//! been since the last one". Both use that signal to warn when the
//! provider's server-side prompt cache has likely expired, so the next
//! request may unexpectedly re-pay full input cost. This tracker holds the
//! single piece of state (`last_request_at`) and the logic derived from it,
//! so each embedding site only has to delegate its existing public methods
//! rather than reimplement the same `Option<Instant>` bookkeeping.

use std::time::{Duration, Instant};

/// Tracks the wall-clock time of the most recently dispatched LLM request.
#[derive(Debug, Default, Clone, Copy)]
pub struct RequestGapTracker {
    last_request_at: Option<Instant>,
}

impl RequestGapTracker {
    /// Records that an LLM request was just dispatched, so the next call to
    /// [`Self::cache_gap_exceeds`] can measure the idle gap since this request.
    pub fn note_request_sent(&mut self) {
        self.last_request_at = Some(Instant::now());
    }

    /// Returns the elapsed time since the last dispatched request when it
    /// exceeds `threshold`, or `None` if there was no prior request or the gap
    /// is still within the threshold. Used to warn that the provider prompt
    /// cache has likely expired before the next request re-pays full input
    /// cost.
    pub fn cache_gap_exceeds(&self, threshold: Duration) -> Option<Duration> {
        let last_request_at = self.last_request_at?;
        let elapsed = last_request_at.elapsed();
        (elapsed > threshold).then_some(elapsed)
    }

    /// Returns whether an LLM request has been dispatched at any point this
    /// session. More precise than inferring from accumulated token usage
    /// (which can be zero even after a request, e.g. an error response).
    pub fn has_sent_request(&self) -> bool {
        self.last_request_at.is_some()
    }
}

/// Formats an elapsed cache gap for the advisory message through the
/// canonical two-tier label (`45s`, `5m 0s`, `1h 30m`) so sub-minute gaps
/// keep their seconds and multi-hour gaps stay readable instead of rounding
/// down to whole minutes.
pub fn format_gap(elapsed: Duration) -> String {
    vtcode_commons::message_timestamp::format_turn_elapsed(elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_gap_advisories_follow_both_requested_lifetime_boundaries() {
        use vtcode_config::core::{PromptCacheTtl, PromptCachingConfig};
        let config = PromptCachingConfig::default();
        for (ttl, expected_seconds) in [(PromptCacheTtl::M30, 1_800), (PromptCacheTtl::H12, 43_200)] {
            let threshold =
                Duration::from_secs(config.gap_threshold_secs_for_route("openai", "gpt-6-luna", Some(ttl)).unwrap());
            assert_eq!(threshold.as_secs(), expected_seconds);
            let before = RequestGapTracker {
                last_request_at: Some(Instant::now().checked_sub(Duration::from_secs(expected_seconds - 1)).unwrap()),
            };
            assert_eq!(before.cache_gap_exceeds(threshold), None);
            let after = RequestGapTracker {
                last_request_at: Some(Instant::now().checked_sub(Duration::from_secs(expected_seconds + 1)).unwrap()),
            };
            assert!(after.cache_gap_exceeds(threshold).is_some());
        }
    }

    #[test]
    fn cache_gap_exceeds_is_none_without_a_prior_request() {
        let tracker = RequestGapTracker::default();
        assert_eq!(tracker.cache_gap_exceeds(Duration::from_millis(1)), None);
    }

    #[test]
    fn cache_gap_exceeds_is_none_below_threshold() {
        let mut tracker = RequestGapTracker::default();
        tracker.note_request_sent();
        assert_eq!(tracker.cache_gap_exceeds(Duration::from_secs(60)), None);
    }

    #[test]
    fn cache_gap_exceeds_is_some_above_threshold() {
        let mut tracker = RequestGapTracker::default();
        tracker.note_request_sent();
        std::thread::sleep(Duration::from_millis(10));
        let gap = tracker.cache_gap_exceeds(Duration::from_millis(5));
        assert!(gap.is_some());
    }

    #[test]
    fn format_gap_uses_two_tier_elapsed() {
        assert_eq!(format_gap(Duration::from_secs(45)), "45s");
        assert_eq!(format_gap(Duration::from_secs(125)), "2m 5s");
        assert_eq!(format_gap(Duration::from_secs(5_400)), "1h 30m");
        assert_eq!(format_gap(Duration::from_secs(90_061)), "1d 1h");
    }

    #[test]
    fn has_sent_request_is_false_until_note_request_sent() {
        let mut tracker = RequestGapTracker::default();
        assert!(!tracker.has_sent_request());
        tracker.note_request_sent();
        assert!(tracker.has_sent_request());
    }
}
