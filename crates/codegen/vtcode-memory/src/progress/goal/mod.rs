//! Goal tracker state machine.
//!
//! [`GoalTracker`] owns the persisted [`GoalOrchestration`] for one session
//! goal: lifecycle status, elapsed time, token charge, the automatic
//! continuation allowance, and the stall streak that stops a goal loop that
//! keeps ending on the same remaining work. Runtime accessors and
//! persistence live in [`api`]; the residual fingerprint lives in [`stall`].

use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Instant;

mod api;
mod stall;
pub use stall::goal_residual_fingerprint;

/// Phase of goal execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalPhase {
    /// Goal is idle; no active planning or execution.
    Idle,
    /// Planning phase is in progress.
    Planning,
    /// Execution phase is in progress.
    Executing,
}

/// Lifecycle status of a goal.
///
/// The paused variants encode the reason the goal was paused:
/// - `UserPaused` for explicit pause requests, a stopped turn, a session end,
///   or a spent automatic-continuation allowance
/// - `NoProgressPaused` when consecutive automatic turns end on the same
///   remaining work
/// - `Blocked` when the model reported a blocker it cannot resolve
///
/// **Backwards-compat serde aliases:** older shells serialized this
/// enum with the default PascalCase form (`"Active"`, `"Paused"`,
/// `"BudgetLimited"`, `"Complete"`). The `#[serde(alias = ...)]`
/// attributes preserve in-flight goal snapshots written by older shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    /// Goal is actively running.
    #[serde(alias = "Active")]
    Active,
    /// Paused by the user or by a bounded-loop guard that needs a resume.
    #[serde(alias = "Paused")]
    UserPaused,
    /// Paused because automatic turns stopped making progress.
    NoProgressPaused,
    /// Blocked; the model reported a blocker it cannot resolve.
    Blocked,
    /// Hit the token budget limit.
    #[serde(alias = "BudgetLimited")]
    BudgetLimited,
    /// Goal completed successfully.
    #[serde(alias = "Complete")]
    Complete,
}

impl<'de> Deserialize<'de> for GoalStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(Self::from_wire_str(&s))
    }
}

impl GoalStatus {
    /// Parse a persisted/wire status string. Unknown values map to
    /// `UserPaused`: a status this shell cannot interpret must restore as
    /// a resumable paused goal, never an Active self-driving one. Retired
    /// pause variants (`back_off_paused`, `infra_paused`, `doom_loop_paused`)
    /// take that path too.
    fn from_wire_str(s: &str) -> Self {
        match s {
            "active" | "Active" => Self::Active,
            "no_progress_paused" => Self::NoProgressPaused,
            "blocked" => Self::Blocked,
            "budget_limited" | "BudgetLimited" => Self::BudgetLimited,
            "complete" | "Complete" => Self::Complete,
            _ => Self::UserPaused,
        }
    }

    /// `true` for any paused variant.
    pub fn is_paused(&self) -> bool {
        matches!(self, Self::UserPaused | Self::NoProgressPaused | Self::Blocked)
    }
}

/// Reason for pausing a goal. Maps 1:1 to one of the paused variants on
/// [`GoalStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalPauseReason {
    /// Paused by explicit user request.
    User,
    /// Paused because consecutive automatic turns ended on the same remaining
    /// work. Resume clears the streak.
    NoProgress,
    /// Paused because the automatic-continuation allowance is spent. Resume
    /// grants a fresh allowance.
    ContinuationLimit,
    /// Paused because the model reported an external blocker it cannot resolve.
    ModelBlocked,
    /// Paused because the driving session ended. Resume clears it.
    SessionEnd,
    /// Paused because the user stopped or interrupted the driving turn.
    /// Resume clears it and restarts a fresh turn.
    TurnStopped,
}

impl GoalPauseReason {
    fn to_status(self) -> GoalStatus {
        match self {
            Self::User | Self::ContinuationLimit | Self::SessionEnd | Self::TurnStopped => GoalStatus::UserPaused,
            Self::NoProgress => GoalStatus::NoProgressPaused,
            Self::ModelBlocked => GoalStatus::Blocked,
        }
    }

    fn history_detail(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::NoProgress => "no_progress",
            Self::ContinuationLimit => "continuation_limit",
            Self::ModelBlocked => "model_blocked",
            Self::SessionEnd => "session_end",
            Self::TurnStopped => "turn_stopped",
        }
    }
}

/// Lifecycle event recorded in the goal history.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalEvent {
    /// Goal was created.
    GoalCreated,
    /// Goal was paused.
    GoalPaused,
    /// Goal was resumed.
    GoalResumed,
    /// Goal completed successfully.
    GoalCompleted,
    /// Budget was exceeded.
    BudgetExceeded,
    /// Unknown or retired event read from an older snapshot.
    #[serde(other)]
    Unknown,
}

/// A single history entry for a goal lifecycle event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalHistoryEntry {
    /// ISO-8601 timestamp of the event.
    timestamp: String,
    /// Lifecycle event type.
    event: GoalEvent,
    /// Optional human-readable detail string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

impl GoalHistoryEntry {
    fn now(event: GoalEvent, detail: Option<String>) -> Self {
        Self { timestamp: Utc::now().to_rfc3339(), event, detail }
    }
}

/// Full persisted state for a goal orchestration.
///
/// Fields written by retired designs (classifier, verifier, strategist) are
/// ignored on read, so older `goal.json` snapshots still restore.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalOrchestration {
    /// Unique identifier for the goal.
    goal_id: String,
    /// Human-readable objective description.
    objective: String,
    /// Current lifecycle status.
    status: GoalStatus,
    /// Current execution phase.
    phase: GoalPhase,
    /// Optional token budget cap.
    token_budget: Option<i64>,
    /// Elapsed wall-clock time in milliseconds.
    elapsed_ms: u64,
    /// ISO-8601 creation timestamp.
    created_at: String,
    /// Tokens charged across active intervals, including across process restarts.
    #[serde(default)]
    tokens_used_high_water: i64,
    /// Ordered history of lifecycle events.
    history: Vec<GoalHistoryEntry>,
    /// User-facing pause message, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pause_message: Option<String>,
    /// Consumed automatic continuation turns this activation. Reset by
    /// [`GoalTracker::create_goal`] and [`GoalTracker::resume`] so every
    /// fresh or resumed goal gets a full allowance on every frontend.
    #[serde(default)]
    auto_continue_turns: u8,
    /// Consecutive automatic turns that ended on [`Self::stall_fingerprint`].
    #[serde(default, alias = "classifier_stall_count")]
    stall_turns: u32,
    /// Normalized remaining-work fingerprint of the last automatic turn.
    #[serde(default, alias = "last_gap_fingerprint", skip_serializing_if = "Option::is_none")]
    stall_fingerprint: Option<String>,
}

impl GoalOrchestration {
    fn reset_stall(&mut self) {
        self.stall_turns = 0;
        self.stall_fingerprint = None;
    }

    /// Flush the live interval into `elapsed_ms` and leave the active state.
    fn stop_clock(&mut self, active_since: &mut Option<Instant>) {
        if let Some(since) = active_since.take() {
            self.elapsed_ms = self.elapsed_ms.saturating_add(since.elapsed().as_millis() as u64);
        }
    }
}

/// Pure state machine for goal tracking.
#[derive(Debug, Clone)]
pub struct GoalTracker {
    /// Current goal orchestration state, if a goal is active.
    orchestration: Option<GoalOrchestration>,
    /// Directory where progress snapshots are persisted.
    session_dir: PathBuf,
    /// Instant when the goal became active.
    active_since: Option<Instant>,
    /// Observation cursor for this runloop only. Its token total resets on reopen.
    last_session_tokens_seen: Option<i64>,
    /// Changes whenever work is explicitly started or resumed.
    activation_id: Option<uuid::Uuid>,
    /// Automatic-turn allowance the host enforces, for snapshots only.
    continuation_limit: Option<u8>,
}

impl GoalTracker {
    /// Create a new tracker with no active goal.
    pub fn new(session_dir: PathBuf) -> Self {
        Self {
            orchestration: None,
            session_dir,
            active_since: None,
            last_session_tokens_seen: None,
            activation_id: None,
            continuation_limit: None,
        }
    }

    /// Restore tracker state from a persisted snapshot.
    fn from_snapshot(session_dir: PathBuf, mut snapshot: GoalOrchestration) -> Self {
        if snapshot.status == GoalStatus::Active {
            snapshot.status = GoalStatus::UserPaused;
        }
        snapshot.phase = GoalPhase::Idle;
        Self {
            orchestration: Some(snapshot),
            session_dir,
            active_since: None,
            last_session_tokens_seen: None,
            activation_id: None,
            continuation_limit: None,
        }
    }

    /// Return an immutable reference to the current orchestration snapshot.
    #[cfg(test)]
    fn snapshot(&self) -> Option<&GoalOrchestration> {
        self.orchestration.as_ref()
    }

    /// `true` if a goal is currently active.
    pub fn is_active(&self) -> bool {
        self.orchestration.as_ref().is_some_and(|o| o.status == GoalStatus::Active)
    }

    /// Current execution phase, if a goal exists.
    #[cfg(test)]
    fn phase(&self) -> Option<GoalPhase> {
        self.orchestration.as_ref().map(|o| o.phase)
    }

    /// Current lifecycle status, if a goal exists.
    pub fn status(&self) -> Option<GoalStatus> {
        self.orchestration.as_ref().map(|o| o.status)
    }

    /// Human-readable objective, if a goal exists.
    pub fn objective(&self) -> Option<&str> {
        self.orchestration.as_ref().map(|o| o.objective.as_str())
    }

    /// Publish the automatic-turn allowance the host enforces, so snapshots
    /// can show progress against it. Not persisted: config owns the value.
    pub fn set_continuation_limit(&mut self, limit: u8) {
        self.continuation_limit = Some(limit);
    }

    /// Token budget cap, if set.
    pub fn token_budget(&self) -> Option<i64> {
        self.orchestration.as_ref().and_then(|o| o.token_budget)
    }

    /// Create a new goal. Replaces any existing orchestration.
    pub fn create_goal(
        &mut self,
        goal_id: String,
        objective: String,
        token_budget: Option<i64>,
        token_baseline: i64,
        created_at: String,
    ) {
        self.orchestration = Some(GoalOrchestration {
            goal_id,
            objective,
            status: GoalStatus::Active,
            phase: GoalPhase::Executing,
            token_budget,
            elapsed_ms: 0,
            created_at,
            tokens_used_high_water: 0,
            history: Vec::new(),
            pause_message: None,
            auto_continue_turns: 0,
            stall_turns: 0,
            stall_fingerprint: None,
        });
        self.active_since = Some(Instant::now());
        self.activation_id = Some(uuid::Uuid::new_v4());
        self.last_session_tokens_seen = Some(token_baseline.max(0));
        self.record_event(GoalEvent::GoalCreated, None);
    }

    /// Pause the goal with a specific reason. Only transitions from `Active`.
    pub fn pause(&mut self, reason: GoalPauseReason) -> bool {
        self.pause_inner(reason, None)
    }

    /// Like [`Self::pause`] but also stores a human-readable `message`.
    pub fn pause_with_message(&mut self, reason: GoalPauseReason, message: String) -> bool {
        self.pause_inner(reason, Some(message))
    }

    fn pause_inner(&mut self, reason: GoalPauseReason, message: Option<String>) -> bool {
        let applied = if let Some(o) = &mut self.orchestration
            && o.status == GoalStatus::Active
        {
            o.stop_clock(&mut self.active_since);
            o.status = reason.to_status();
            if message.is_some() {
                o.pause_message = message;
            }
            true
        } else {
            false
        };
        if applied {
            self.record_event(GoalEvent::GoalPaused, Some(reason.history_detail().to_owned()));
        }
        applied
    }

    /// Resume a paused goal (any paused variant) with a fresh automatic
    /// allowance and stall streak. Returns `true` if applied.
    pub fn resume(&mut self) -> bool {
        if let Some(o) = &mut self.orchestration
            && o.status.is_paused()
        {
            o.status = GoalStatus::Active;
            o.phase = GoalPhase::Executing;
            o.pause_message = None;
            o.auto_continue_turns = 0;
            o.reset_stall();
            self.active_since = Some(Instant::now());
            self.activation_id = Some(uuid::Uuid::new_v4());
            self.record_event(GoalEvent::GoalResumed, None);
            return true;
        }
        false
    }

    /// Mark the goal as complete. Accepts `Active` or any paused variant.
    pub fn complete(&mut self) -> bool {
        self.finish(GoalStatus::Complete, GoalEvent::GoalCompleted)
    }

    /// Mark the goal as budget-limited. Accepts `Active` or any paused variant.
    pub fn budget_limit(&mut self) -> bool {
        self.finish(GoalStatus::BudgetLimited, GoalEvent::BudgetExceeded)
    }

    fn finish(&mut self, status: GoalStatus, event: GoalEvent) -> bool {
        if let Some(o) = &mut self.orchestration
            && (o.status == GoalStatus::Active || o.status.is_paused())
        {
            o.stop_clock(&mut self.active_since);
            o.status = status;
            o.phase = GoalPhase::Idle;
            o.pause_message = None;
            o.reset_stall();
            self.record_event(event, None);
            return true;
        }
        false
    }

    /// Clear the goal entirely.
    pub fn clear(&mut self) {
        self.orchestration = None;
        self.active_since = None;
    }

    /// Flush elapsed wall-clock time into `elapsed_ms`.
    pub fn account_elapsed(&mut self) {
        if let Some(o) = &mut self.orchestration
            && let Some(since) = self.active_since
        {
            o.elapsed_ms = o.elapsed_ms.saturating_add(since.elapsed().as_millis() as u64);
            self.active_since = Some(Instant::now());
        }
    }

    /// Record the remaining-work `fingerprint` (see
    /// [`goal_residual_fingerprint`]) of a settled automatic turn and return
    /// how many consecutive automatic turns ended on it. A new fingerprint
    /// restarts the streak at 1; `None` (no residual to compare) clears it.
    pub fn record_turn_residual(&mut self, fingerprint: Option<String>) -> u32 {
        let Some(o) = self.orchestration.as_mut() else {
            return 0;
        };
        match fingerprint {
            Some(fingerprint) if o.stall_fingerprint.as_deref() == Some(fingerprint.as_str()) => {
                o.stall_turns = o.stall_turns.saturating_add(1);
            }
            Some(fingerprint) => {
                o.stall_fingerprint = Some(fingerprint);
                o.stall_turns = 1;
            }
            None => o.reset_stall(),
        }
        o.stall_turns
    }

    /// Consecutive automatic turns that made no progress on the remaining work.
    #[must_use]
    pub fn stall_turns(&self) -> u32 {
        self.orchestration.as_ref().map_or(0, |o| o.stall_turns)
    }

    fn record_event(&mut self, event: GoalEvent, detail: Option<String>) {
        if let Some(o) = &mut self.orchestration {
            o.history.push(GoalHistoryEntry::now(event, detail));
        }
    }
}

#[cfg(test)]
mod tests;
