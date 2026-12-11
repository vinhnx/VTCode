//! Canonical durable contract for thread goal snapshots.
//!
//! Every goal mutation publishes a [`GoalUpdatedEvent`] through
//! [`ThreadEvent::GoalUpdated`](crate::ThreadEvent::GoalUpdated) so timeline
//! consumers (CLI status, desktop goal bar, session archives) replay typed
//! goal state instead of re-parsing rendered output. `goal: None` signals a
//! cleared goal; `Some` carries the user-facing surface only — identity,
//! state, objective, and progress counters. This module is also the canonical
//! home of the shared two-tier elapsed label ([`format_elapsed_secs`]) every
//! live counter renders through, so tier boundaries change in exactly one
//! place.
use serde::{Deserialize, Serialize};

/// Coarse goal lifecycle state for timeline consumers.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema-export", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GoalState {
    /// Goal is actively driving turns.
    Active,
    /// Goal is paused for any reason (user, stop, no progress, spent allowance).
    Paused,
    /// Goal completed successfully.
    Complete,
    /// Goal is blocked on a human, an external system, or a user decision.
    Blocked,
    /// Goal hit its token budget.
    BudgetLimited,
    /// Catch-all for states added in newer schema versions.
    #[serde(other)]
    Unknown,
}

impl GoalState {
    /// Canonical wire string for this state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Complete => "complete",
            Self::Blocked => "blocked",
            Self::BudgetLimited => "budget_limited",
            Self::Unknown => "unknown",
        }
    }
}

/// Display unit of one elapsed-time tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElapsedUnit {
    /// Seconds, used below the one-minute boundary.
    Seconds,
    /// Minutes, used below the one-hour boundary.
    Minutes,
    /// Hours, used below the one-day boundary.
    Hours,
    /// Days, used at and above the one-day boundary.
    Days,
}

impl ElapsedUnit {
    /// Locale-neutral symbol used by surfaces without an i18n layer.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Seconds => "s",
            Self::Minutes => "m",
            Self::Hours => "h",
            Self::Days => "d",
        }
    }
}

/// Decompose an elapsed second count into at most two display tiers
/// (`(primary, unit, optional remainder)`).
///
/// The remainder is always present at and above one minute — including when
/// it is zero (`3600 → (1, Hours, Some((0, Minutes)))`) — so every live
/// counter shows the same two-tier shape (`42s`, `16m 38s`, `1h 5m`,
/// `1d 1h`) and a tier change is made here once instead of being mirrored in
/// every renderer.
#[must_use]
pub fn elapsed_tiers(seconds: u64) -> (u64, ElapsedUnit, Option<(u64, ElapsedUnit)>) {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 3600;
    const DAY: u64 = 86_400;
    if seconds < MINUTE {
        return (seconds, ElapsedUnit::Seconds, None);
    }
    if seconds < HOUR {
        return (seconds / MINUTE, ElapsedUnit::Minutes, Some((seconds % MINUTE, ElapsedUnit::Seconds)));
    }
    if seconds < DAY {
        let minutes = seconds / MINUTE;
        return (minutes / 60, ElapsedUnit::Hours, Some((minutes % 60, ElapsedUnit::Minutes)));
    }
    let hours = seconds / HOUR;
    (hours / 24, ElapsedUnit::Days, Some((hours % 24, ElapsedUnit::Hours)))
}

/// Compact two-tier elapsed label for a whole-second count (`42s`,
/// `16m 38s`, `1h 5m`, `1d 1h`). This is the single plain-symbol shape every
/// live counter (progress row, goal bar, turn footer, session stats) renders
/// through; localized surfaces map [`elapsed_tiers`] units to their own
/// catalogs instead of re-deriving the boundaries.
#[must_use]
pub fn format_elapsed_secs(seconds: u64) -> String {
    let (value, unit, remainder) = elapsed_tiers(seconds);
    match remainder {
        None => format!("{value}{}", unit.as_str()),
        Some((value2, unit2)) => format!("{value}{} {value2}{}", unit.as_str(), unit2.as_str()),
    }
}

/// Compact two-tier elapsed label for a millisecond count; sub-second
/// remainders truncate toward zero, matching [`GoalSnapshot::elapsed_label`].
#[must_use]
pub fn format_elapsed_ms(elapsed_ms: u64) -> String {
    format_elapsed_secs(elapsed_ms / 1000)
}

/// User-facing goal snapshot: identity, state, objective, and progress.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema-export", derive(schemars::JsonSchema))]
pub struct GoalSnapshot {
    /// Stable goal id.
    pub goal_id: String,
    /// Coarse lifecycle state.
    pub state: GoalState,
    /// Human-readable objective.
    pub objective: String,
    /// Elapsed wall-clock time in milliseconds while active.
    pub elapsed_ms: u64,
    /// High-water mark of tokens spent on the goal.
    pub tokens_used: i64,
    /// Optional token budget cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget: Option<i64>,
    /// User-facing pause message, if the goal paused with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_message: Option<String>,
    /// Automatic continuation turns used by the current activation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_turns: Option<u32>,
    /// Automatic continuation turns allowed per activation, when the host
    /// enforces a limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_limit: Option<u32>,
}

/// Goal mutation payload. `goal: None` signals a cleared goal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema-export", derive(schemars::JsonSchema))]
pub struct GoalUpdatedEvent {
    /// Current goal snapshot, or `None` when the goal was cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<GoalSnapshot>,
}

impl GoalSnapshot {
    /// Compact elapsed label (`17m 11s`) shared by the CLI and desktop bar.
    #[must_use]
    pub fn elapsed_label(&self) -> String {
        Self::elapsed_label_for(self.elapsed_ms)
    }

    /// Label for an explicit millisecond count, so live-ticking surfaces can
    /// render wall-clock time past the last snapshot without cloning one.
    #[must_use]
    pub fn elapsed_label_for(elapsed_ms: u64) -> String {
        format_elapsed_ms(elapsed_ms)
    }

    /// Objective truncated to `max_chars` on a char boundary with a `…`
    /// suffix when shortened.
    #[must_use]
    pub fn short_objective(&self, max_chars: usize) -> String {
        if self.objective.chars().count() <= max_chars {
            return self.objective.clone();
        }
        let head: String = self.objective.chars().take(max_chars).collect();
        format!("{}…", head.trim_end())
    }

    /// Automatic-turn label (`turn 3/12`, or `turn 3` without a limit);
    /// `None` before the first automatic turn of an unlimited goal.
    #[must_use]
    pub fn continuation_label(&self) -> Option<String> {
        let used = self.continuation_turns.unwrap_or(0);
        match self.continuation_limit {
            Some(limit) => Some(format!("turn {used}/{limit}")),
            None => (used > 0).then(|| format!("turn {used}")),
        }
    }

    /// Token usage label (`250 tokens`, or `250/100000 tokens` with a budget).
    #[must_use]
    pub fn tokens_label(&self) -> String {
        match self.token_budget {
            Some(limit) => format!("{}/{} tokens", self.tokens_used, limit),
            None => format!("{} tokens", self.tokens_used),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ThreadEvent;

    fn snapshot() -> GoalSnapshot {
        GoalSnapshot {
            goal_id: "goal-1".to_string(),
            state: GoalState::Active,
            objective: "Ship it".to_string(),
            elapsed_ms: 11_000,
            tokens_used: 250,
            token_budget: Some(100_000),
            pause_message: None,
            continuation_turns: None,
            continuation_limit: None,
        }
    }

    #[test]
    fn continuation_label_shows_used_against_limit() {
        assert_eq!(snapshot().continuation_label(), None);
        let unlimited = GoalSnapshot { continuation_turns: Some(4), ..snapshot() };
        assert_eq!(unlimited.continuation_label().as_deref(), Some("turn 4"));
        let limited = GoalSnapshot {
            continuation_turns: Some(3),
            continuation_limit: Some(12),
            ..snapshot()
        };
        assert_eq!(limited.continuation_label().as_deref(), Some("turn 3/12"));
        let fresh = GoalSnapshot { continuation_limit: Some(12), ..snapshot() };
        assert_eq!(fresh.continuation_label().as_deref(), Some("turn 0/12"));
    }

    #[test]
    fn continuation_fields_are_optional_on_the_wire() {
        let legacy = r#"{"goal_id":"g","state":"active","objective":"o","elapsed_ms":1,"tokens_used":2}"#;
        let parsed: GoalSnapshot = serde_json::from_str(legacy).unwrap();
        assert_eq!((parsed.continuation_turns, parsed.continuation_limit), (None, None));
        let json = serde_json::to_string(&snapshot()).unwrap();
        assert!(!json.contains("continuation"), "unset fields stay omitted: {json}");
        let limited = GoalSnapshot {
            continuation_turns: Some(3),
            continuation_limit: Some(12),
            ..snapshot()
        };
        let back: GoalSnapshot = serde_json::from_str(&serde_json::to_string(&limited).unwrap()).unwrap();
        assert_eq!(back, limited);
    }

    #[test]
    fn goal_updated_event_round_trips_some_and_none() {
        let event = ThreadEvent::GoalUpdated(Box::new(GoalUpdatedEvent { goal: Some(snapshot()) }));
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"type\":\"goal.updated\""), "unexpected tag: {json}");
        let restored: ThreadEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, event);

        let cleared = ThreadEvent::GoalUpdated(Box::new(GoalUpdatedEvent { goal: None }));
        let json = serde_json::to_string(&cleared).unwrap();
        assert!(!json.contains("pause_message"), "cleared payload must stay minimal: {json}");
        let restored: ThreadEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, cleared);
    }

    #[test]
    fn unknown_goal_state_decodes_to_unknown() {
        let state: GoalState = serde_json::from_str("\"quarantined\"").unwrap();
        assert_eq!(state, GoalState::Unknown);
        assert_eq!(GoalState::Paused.as_str(), "paused");
    }

    #[test]
    fn elapsed_label_for_matches_the_method() {
        for ms in [0, 999, 1000, 59_000, 60_000, 1_031_000, 3_600_000, 90_000_000] {
            let snapshot = GoalSnapshot { elapsed_ms: ms, ..snapshot() };
            assert_eq!(GoalSnapshot::elapsed_label_for(ms), snapshot.elapsed_label(), "{ms}ms");
        }
    }

    #[test]
    fn elapsed_label_matches_both_sides_of_each_boundary() {
        for (ms, expected) in [
            (0, "0s"),
            (59_000, "59s"),
            (60_000, "1m 0s"),
            (1_031_000, "17m 11s"),
            (3_599_000, "59m 59s"),
            (3_600_000, "1h 0m"),
            (86_399_000, "23h 59m"),
            (86_400_000, "1d 0h"),
            (90_000_000, "1d 1h"),
        ] {
            let snapshot = GoalSnapshot { elapsed_ms: ms, ..snapshot() };
            assert_eq!(snapshot.elapsed_label(), expected, "{ms}ms");
        }
    }

    #[test]
    fn format_elapsed_secs_matches_both_sides_of_each_boundary() {
        for (secs, expected) in [
            (0, "0s"),
            (42, "42s"),
            (59, "59s"),
            (60, "1m 0s"),
            (61, "1m 1s"),
            (998, "16m 38s"),
            (3_599, "59m 59s"),
            (3_600, "1h 0m"),
            (3_723, "1h 2m"),
            (86_399, "23h 59m"),
            (86_400, "1d 0h"),
            (90_061, "1d 1h"),
        ] {
            assert_eq!(format_elapsed_secs(secs), expected, "{secs}s");
            assert_eq!(format_elapsed_ms(secs * 1000), expected, "{secs}s via ms");
        }
        // Sub-second ms truncate toward zero rather than rounding up a tier.
        assert_eq!(format_elapsed_ms(59_999), "59s");
        assert_eq!(format_elapsed_ms(60_999), "1m 0s");
    }

    #[test]
    fn elapsed_tiers_always_carry_a_remainder_above_one_minute() {
        use ElapsedUnit as U;

        for (seconds, expected) in [
            (0, (0, U::Seconds, None)),
            (59, (59, U::Seconds, None)),
            (60, (1, U::Minutes, Some((0, U::Seconds)))),
            (90, (1, U::Minutes, Some((30, U::Seconds)))),
            (3_600, (1, U::Hours, Some((0, U::Minutes)))),
            (3_900, (1, U::Hours, Some((5, U::Minutes)))),
            (86_400, (1, U::Days, Some((0, U::Hours)))),
            (90_000, (1, U::Days, Some((1, U::Hours)))),
        ] {
            assert_eq!(elapsed_tiers(seconds), expected, "{seconds}s");
        }
    }

    #[test]
    fn short_objective_truncates_on_char_boundaries() {
        let short = GoalSnapshot { objective: "Ship it".into(), ..snapshot() };
        assert_eq!(short.short_objective(60), "Ship it");
        assert_eq!(short.short_objective(7), "Ship it");

        let accented = GoalSnapshot { objective: "héllo wörld".into(), ..snapshot() };
        assert_eq!(accented.short_objective(5), "héllo…");

        let emoji = GoalSnapshot { objective: "a😀b".into(), ..snapshot() };
        assert_eq!(emoji.short_objective(2), "a😀…");
        assert_eq!(emoji.short_objective(3), "a😀b");
    }

    #[test]
    fn tokens_label_shows_budget_only_when_set() {
        let unbounded = GoalSnapshot { tokens_used: 250, token_budget: None, ..snapshot() };
        assert_eq!(unbounded.tokens_label(), "250 tokens");
        let bounded = GoalSnapshot {
            tokens_used: 250,
            token_budget: Some(100_000),
            ..snapshot()
        };
        assert_eq!(bounded.tokens_label(), "250/100000 tokens");
    }
}
