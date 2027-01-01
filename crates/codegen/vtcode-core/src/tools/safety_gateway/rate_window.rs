use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

use crate::config::constants::tools;
use crate::tools::rate_limit_config::{tool_calls_per_minute_from_env, tool_calls_per_second_from_env};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateWindow {
    Second,
    Minute,
}

impl RateWindow {
    const fn duration(self) -> Duration {
        match self {
            Self::Second => Duration::from_secs(1),
            Self::Minute => Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimitExceeded {
    pub(crate) current: usize,
    pub(crate) max: usize,
    pub(crate) window: RateWindow,
    /// Time until the window has a free slot.
    pub(crate) retry_after: Duration,
}

impl RateLimitExceeded {
    /// How long to wait for a free slot when only the one-second window is
    /// full, or `None` for the per-minute quota. Never zero, so a caller that
    /// waits and checks again always makes progress.
    pub(crate) fn pacing_delay(&self) -> Option<Duration> {
        (self.window == RateWindow::Second).then(|| self.retry_after.max(Duration::from_millis(1)))
    }
}

impl fmt::Display for RateLimitExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.window.duration().as_secs();
        write!(f, "Rate limit exceeded: {} calls in {seconds}s (max: {})", self.current, self.max)
    }
}

pub(super) struct RateWindows {
    per_second: usize,
    per_minute: Option<usize>,
    pub(super) enforced: bool,
    /// Whether local reads take slots in the one-second window. They always
    /// count toward the per-minute limit.
    pub(super) pace_local_reads: bool,
    last_second: VecDeque<Instant>,
    last_minute: VecDeque<Instant>,
}

impl Default for RateWindows {
    fn default() -> Self {
        Self {
            per_second: tool_calls_per_second_from_env().unwrap_or(5),
            per_minute: tool_calls_per_minute_from_env(),
            enforced: true,
            pace_local_reads: true,
            last_second: VecDeque::new(),
            last_minute: VecDeque::new(),
        }
    }
}

impl RateWindows {
    pub(super) fn set_limits(&mut self, per_second: usize, per_minute: Option<usize>) {
        if per_second > 0 {
            self.per_second = per_second;
        }
        self.per_minute = per_minute.filter(|limit| *limit > 0);
    }

    pub(super) fn clear(&mut self) {
        self.last_second.clear();
        self.last_minute.clear();
    }

    /// Reserve a slot for one call, or report the window that is full.
    pub(super) fn admit(&mut self, tool_name: &str, now: Instant) -> Result<(), RateLimitExceeded> {
        // Only the named built-in reads can be exempt: commands, network reads,
        // MCP tools, and anything unknown stay paced.
        let takes_burst_slot =
            self.pace_local_reads || !matches!(tool_name, tools::READ_FILE | tools::LIST_FILES | tools::CODE_SEARCH);
        prune(&mut self.last_second, RateWindow::Second, now);
        prune(&mut self.last_minute, RateWindow::Minute, now);

        if self.enforced {
            if takes_burst_slot {
                ensure_slot(&self.last_second, RateWindow::Second, self.per_second, now)?;
            }
            if let Some(max) = self.per_minute {
                ensure_slot(&self.last_minute, RateWindow::Minute, max, now)?;
            }
        }
        if takes_burst_slot {
            self.last_second.push_back(now);
        }
        self.last_minute.push_back(now);
        Ok(())
    }
}

fn prune(calls: &mut VecDeque<Instant>, window: RateWindow, now: Instant) {
    while calls
        .front()
        .is_some_and(|first| now.duration_since(*first) > window.duration())
    {
        calls.pop_front();
    }
}

fn ensure_slot(
    calls: &VecDeque<Instant>,
    window: RateWindow,
    max: usize,
    now: Instant,
) -> Result<(), RateLimitExceeded> {
    match calls.front() {
        Some(first) if calls.len() >= max => Err(RateLimitExceeded {
            current: calls.len(),
            max,
            window,
            retry_after: window.duration().saturating_sub(now.duration_since(*first)),
        }),
        _ => Ok(()),
    }
}
