use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static NEXT_OPERATION: AtomicU64 = AtomicU64::new(1);

/// UI-only identity and monotonic origin. Never persisted or sent to a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgressOperation {
    id: u64,
    started_at: Instant,
}

impl ProgressOperation {
    pub fn start() -> Self {
        Self {
            id: NEXT_OPERATION.fetch_add(1, Ordering::Relaxed),
            started_at: Instant::now(),
        }
    }

    pub fn id(self) -> u64 {
        self.id
    }

    pub fn started_at(self) -> Instant {
        self.started_at
    }
}

/// Actual work phases; these labels never grant admission or change input ownership.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressPhase {
    Initializing,
    PreparingContext,
    SavingCheckpoint,
    WaitingForModel,
    Processing,
    ReceivingResponse,
    Retrying,
    CheckingPermissions,
    WaitingForApproval,
    RunningTools,
    CheckingToolOutput,
    Compacting {
        estimated_input_tokens: Option<usize>,
        started_at: Instant,
    },
}

impl ProgressPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Initializing => "Initializing session",
            Self::PreparingContext => "Preparing context",
            Self::SavingCheckpoint => "Saving checkpoint",
            Self::WaitingForModel => "Waiting for model",
            Self::Processing => "Processing",
            Self::ReceivingResponse => "Receiving response",
            Self::Retrying => "Retrying request",
            Self::CheckingPermissions => "Checking permissions",
            Self::WaitingForApproval => "Waiting for approval",
            Self::RunningTools => "Running tools",
            Self::CheckingToolOutput => "Checking tool output...",
            Self::Compacting { .. } => "Compacting context",
        }
    }

    pub fn is_animated(self) -> bool {
        self != Self::WaitingForApproval
    }

    /// Elapsed whole seconds for this phase, using a phase-local clock only
    /// when the operation is being shown as compaction progress.
    pub fn elapsed_secs(self, operation: ProgressOperation, now: Instant) -> u64 {
        let started_at = match self {
            Self::Compacting { started_at, .. } => started_at,
            _ => operation.started_at(),
        };
        now.saturating_duration_since(started_at).as_secs()
    }

    pub fn format(self, elapsed_secs: u64) -> String {
        // Two-tier elapsed (`42s`, `16m 38s`, `1h 5m`) via the canonical
        // commons label — never a raw second count (`998s`).
        let elapsed = (elapsed_secs != 0)
            .then(|| crate::message_timestamp::format_turn_elapsed(Duration::from_secs(elapsed_secs)));
        if let Self::Compacting { estimated_input_tokens, .. } = self {
            let estimate = estimated_input_tokens
                .map(|tokens| format!(" · ~{} input tokens", crate::format_token_count(tokens)))
                .unwrap_or_default();
            return match elapsed {
                None => format!("{}{}", self.label(), estimate),
                Some(elapsed) => format!("{}{} · {elapsed}", self.label(), estimate),
            };
        }
        match elapsed {
            None => self.label().to_string(),
            Some(elapsed) => format!("{} · {elapsed}", self.label()),
        }
    }

    /// Format a phase for a bounded transcript row, preserving the most useful
    /// compaction details when the full label would be truncated.
    pub fn format_for_width(self, elapsed_secs: u64, width: usize) -> String {
        let formatted = self.format(elapsed_secs);
        if formatted.chars().count() <= width {
            return formatted;
        }

        let Self::Compacting { estimated_input_tokens, .. } = self else {
            return formatted;
        };
        let elapsed = crate::message_timestamp::format_turn_elapsed(Duration::from_secs(elapsed_secs));
        let compact = match estimated_input_tokens {
            Some(tokens) => format!("Compact ~{} · {elapsed}", crate::format_token_count(tokens)),
            None => format!("Compact · {elapsed}"),
        };
        if compact.chars().count() <= width {
            return compact;
        }
        // A longer timer must not switch back to the detailed label and hide
        // both metrics on the same narrow row.
        match estimated_input_tokens {
            Some(tokens) => format!("Compact ~{} {elapsed}", crate::format_token_count(tokens)),
            None => compact,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressUpdate {
    Begin {
        operation: ProgressOperation,
        phase: ProgressPhase,
    },
    Phase {
        operation: ProgressOperation,
        phase: ProgressPhase,
    },
    Finish {
        operation: ProgressOperation,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn compaction_phase_uses_its_own_elapsed_clock() {
        let operation = ProgressOperation::start();
        let started_at = operation.started_at() + Duration::from_secs(10);
        let phase = ProgressPhase::Compacting { estimated_input_tokens: Some(12_000), started_at };
        let now = started_at + Duration::from_secs(74);

        assert_eq!(phase.elapsed_secs(operation, now), 74);
        assert_eq!(ProgressPhase::WaitingForModel.elapsed_secs(operation, now), 84);
    }

    #[test]
    fn format_renders_two_tier_elapsed_like_the_goal_counter() {
        // Screenshot regression: 998 raw seconds must read as `16m 38s`.
        for (secs, expected) in [
            (0, "Running tools"),
            (42, "Running tools · 42s"),
            (59, "Running tools · 59s"),
            (60, "Running tools · 1m 0s"),
            (998, "Running tools · 16m 38s"),
            (3_599, "Running tools · 59m 59s"),
            (3_600, "Running tools · 1h 0m"),
            (86_400, "Running tools · 1d 0h"),
        ] {
            assert_eq!(ProgressPhase::RunningTools.format(secs), expected, "{secs}s");
        }
        // Compaction keeps its estimate and uses the same elapsed shape.
        let compacting = ProgressPhase::Compacting {
            estimated_input_tokens: Some(12_000),
            started_at: Instant::now(),
        };
        assert_eq!(compacting.format(0), "Compacting context · ~12k input tokens");
        assert_eq!(compacting.format(74), "Compacting context · ~12k input tokens · 1m 14s");
        assert_eq!(compacting.format(3_600), "Compacting context · ~12k input tokens · 1h 0m");
        // Narrow-width fallback must carry the same label, never raw seconds:
        // middot form when it fits, squeezed separator form as last resort.
        assert_eq!(compacting.format_for_width(1_000, 24), "Compact ~12k · 16m 40s");
        assert_eq!(compacting.format_for_width(1_000, 20), "Compact ~12k 16m 40s");
        assert_eq!(compacting.format_for_width(3_600, 24), "Compact ~12k · 1h 0m");
    }
}

/// Tracks the current UI progress operation, ignoring stale updates.
#[derive(Debug, Default)]
pub struct ProgressTracker {
    latest_id: u64,
    active: Option<(ProgressOperation, ProgressPhase)>,
}

impl ProgressTracker {
    /// Apply an update only when it belongs to the current operation.
    pub fn apply(&mut self, update: ProgressUpdate) -> bool {
        match update {
            ProgressUpdate::Begin { operation, phase } if operation.id() > self.latest_id => {
                self.latest_id = operation.id();
                self.active = Some((operation, phase));
                true
            }
            ProgressUpdate::Phase { operation, phase }
                if self.active.is_some_and(|(current, old)| current == operation && old != phase) =>
            {
                self.active = Some((operation, phase));
                true
            }
            ProgressUpdate::Finish { operation } if self.active.is_some_and(|(current, _)| current == operation) => {
                self.active = None;
                true
            }
            _ => false,
        }
    }

    #[must_use]
    pub fn phase(&self) -> Option<ProgressPhase> {
        self.active.map(|(_, phase)| phase)
    }
}

#[cfg(test)]
mod tracker_tests {
    use super::*;

    #[test]
    fn stale_updates_cannot_replace_or_finish_newer_progress() {
        let old = ProgressOperation::start();
        let new = ProgressOperation::start();
        let mut tracker = ProgressTracker::default();
        assert!(tracker.apply(ProgressUpdate::Begin { operation: old, phase: ProgressPhase::Processing }));
        assert!(tracker.apply(ProgressUpdate::Begin {
            operation: new,
            phase: ProgressPhase::WaitingForModel
        }));
        assert!(!tracker.apply(ProgressUpdate::Finish { operation: old }));
        assert!(!tracker.apply(ProgressUpdate::Phase { operation: old, phase: ProgressPhase::RunningTools }));
        assert_eq!(tracker.phase(), Some(ProgressPhase::WaitingForModel));
        assert!(tracker.apply(ProgressUpdate::Finish { operation: new }));
        assert!(!tracker.apply(ProgressUpdate::Begin { operation: old, phase: ProgressPhase::Processing }));
        assert_eq!(tracker.phase(), None);
    }
}
