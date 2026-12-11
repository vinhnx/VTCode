//! Timeout progress reporting for the Gemini streaming processor.

use super::*;

impl StreamingProcessor {
    /// Report progress towards the timeout threshold
    pub(super) fn report_progress_with_timeout(&self, elapsed: Duration) {
        if self.config.total_timeout.is_zero() {
            return;
        }

        let progress = elapsed.as_secs_f32() / self.config.total_timeout.as_secs_f32();
        let progress_clamped = progress.min(0.99); // Cap at 99% to avoid premature completion

        if let Some(ref callback) = self.progress_callback {
            callback(progress_clamped);
        }

        // Warn if approaching warning threshold
        if progress >= self.warning_threshold {
            tracing::warn!(
                "Streaming operation at {:.0}% of timeout limit ({}/{:?} elapsed). Approaching timeout.",
                progress_clamped * 100.0,
                elapsed.as_secs(),
                self.config.total_timeout
            );
        }
    }

    /// Report progress when timeout/error occurs
    pub(super) fn report_progress_at_timeout(&self, _elapsed: Duration) {
        if let Some(ref callback) = self.progress_callback {
            callback(1.0); // Report as complete/failed
        }
    }

    /// Report immediate progress (e.g., after first chunk)
    pub(super) fn report_progress(&self, _event_time: Instant, _start_time: Instant) {
        if let Some(ref callback) = self.progress_callback {
            callback(0.1); // Report early progress
        }
    }
}
