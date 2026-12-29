//! Goal stop claims: the `GOAL ACHIEVED:` / `GOAL BLOCKED:` first line of a
//! reply, and how one turn answers them.
//!
//! A claim ends the turn, so the goal settles and automatic work stops. The
//! harness may question a claim once per turn, when its own records contradict
//! it. Repeating the claim settles it: re-prompting a model that has already
//! answered twice only regenerates the answer.

use uuid::Uuid;

use crate::agent::runloop::unified::turn::session::slash_commands::{GOAL_ACHIEVED_MARKER, GOAL_BLOCKED_MARKER};

/// Sent once when a goal is reported blocked after the harness had paused
/// tools earlier in the same turn.
const QUESTION_BLOCKED_DIRECTIVE: &str = "Tools are available now. An earlier pause or limit in this turn does not block the goal. Take the next concrete step. If the goal still needs a person, an external system, or a user decision, reply with \"GOAL BLOCKED:\" followed by the exact action or question.";
/// Sent once when a goal is reported achieved while work still looks open.
const QUESTION_ACHIEVED_DIRECTIVE: &str = "The goal was reported as achieved, but work in this turn still looks open. Finish any remaining step and update the task tracker to match. If nothing remains, reply again with \"GOAL ACHIEVED:\" followed by a one-line summary.";

/// A stop claim on the first non-empty line of a reply. Same trust class as
/// the sibling final-text classifiers; a spurious claim changes the goal
/// visibly and the user can resume or re-set it in one command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoalClaim<'t> {
    Achieved,
    /// Carries what the goal needs.
    Blocked(&'t str),
}

impl<'t> GoalClaim<'t> {
    /// The claim must start the line and carry same-line text.
    pub(crate) fn parse(reply: &'t str) -> Option<Self> {
        let line = reply.lines().map(str::trim).find(|line| !line.is_empty())?;
        let stated = |marker| line.strip_prefix(marker).map(str::trim).filter(|rest| !rest.is_empty());
        if stated(GOAL_ACHIEVED_MARKER).is_some() {
            return Some(Self::Achieved);
        }
        stated(GOAL_BLOCKED_MARKER).map(Self::Blocked)
    }
}

/// What the harness knows about the reply that carries a claim.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ClaimEvidence {
    /// Tools were paused earlier in this turn, so "blocked" may be stale.
    pub(crate) tools_were_paused: bool,
    /// The harness would otherwise continue this turn.
    pub(crate) work_looks_open: bool,
    /// Another request fits: no safety block and room under the text cap.
    pub(crate) may_ask_again: bool,
}

/// The goal as one turn sees it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TurnGoal {
    /// Activation whose prompt this turn's model has seen, if any.
    activation: Option<Uuid>,
    /// The latest reply was written while tools were withheld.
    tools_withheld: bool,
    /// The one question per turn has been spent.
    questioned: bool,
}

impl TurnGoal {
    /// Bind the turn to the goal its model was just told about.
    pub(crate) fn bind(&mut self, activation: Option<Uuid>) {
        *self = Self { activation, ..Self::default() };
    }

    pub(crate) fn activation(&self) -> Option<Uuid> {
        self.activation
    }

    pub(crate) fn tools_withheld(&self) -> bool {
        self.tools_withheld
    }

    pub(crate) fn note_reply(&mut self, tools_withheld: bool) {
        self.tools_withheld = tools_withheld;
    }

    /// Question `claim` once if `evidence` contradicts it. `None` ends the turn.
    pub(crate) fn question(&mut self, claim: GoalClaim<'_>, evidence: ClaimEvidence) -> Option<&'static str> {
        if self.tools_withheld || self.questioned || !evidence.may_ask_again {
            return None;
        }
        let directive = match claim {
            GoalClaim::Blocked(_) if evidence.tools_were_paused => QUESTION_BLOCKED_DIRECTIVE,
            GoalClaim::Achieved if evidence.work_looks_open => QUESTION_ACHIEVED_DIRECTIVE,
            GoalClaim::Blocked(_) | GoalClaim::Achieved => return None,
        };
        self.questioned = true;
        Some(directive)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_are_read_from_the_exact_first_line_only() {
        assert_eq!(GoalClaim::parse("GOAL ACHIEVED: all widgets shipped"), Some(GoalClaim::Achieved));
        assert_eq!(GoalClaim::parse("\n\n  GOAL ACHIEVED: done\nmore detail"), Some(GoalClaim::Achieved));
        assert_eq!(
            GoalClaim::parse("GOAL BLOCKED: a human must run the visual pass\n\nDetails."),
            Some(GoalClaim::Blocked("a human must run the visual pass"))
        );
        for text in [
            "",
            "goal achieved: done",
            "Done.\nGOAL ACHIEVED: x",
            "GOAL ACHIEVED",
            "GOAL ACHIEVED:\nMore text",
            "I will write GOAL ACHIEVED: later",
            "Remaining: GOAL BLOCKED: later",
        ] {
            assert_eq!(GoalClaim::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn only_contradicted_claims_are_questioned_and_only_once() {
        let paused = ClaimEvidence {
            tools_were_paused: true,
            work_looks_open: false,
            may_ask_again: true,
        };
        let open = ClaimEvidence {
            tools_were_paused: false,
            work_looks_open: true,
            may_ask_again: true,
        };
        let blocked = GoalClaim::Blocked("tools are off");

        let mut goal = TurnGoal::default();
        assert_eq!(goal.question(blocked, open), None, "open work alone never contradicts a blocker");
        assert_eq!(goal.question(GoalClaim::Achieved, paused), None);
        assert_eq!(goal.question(blocked, paused), Some(QUESTION_BLOCKED_DIRECTIVE));
        assert_eq!(goal.question(blocked, paused), None, "a repeated claim settles");
        assert_eq!(goal.question(GoalClaim::Achieved, open), None, "one question covers both claims");

        let mut goal = TurnGoal::default();
        assert_eq!(goal.question(blocked, ClaimEvidence { may_ask_again: false, ..paused }), None);
        goal.note_reply(true);
        assert_eq!(goal.question(blocked, paused), None, "a tool-free reply cannot act on a question");
        goal.note_reply(false);
        assert_eq!(goal.question(GoalClaim::Achieved, open), Some(QUESTION_ACHIEVED_DIRECTIVE));

        goal.bind(Some(Uuid::nil()));
        assert_eq!(goal.question(blocked, paused), Some(QUESTION_BLOCKED_DIRECTIVE), "a new goal starts over");
    }
}
