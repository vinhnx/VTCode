//! Continuation decision for a text response: interim-progress evaluation,
//! tracker-aware override, and navigation-resume side effects.

use super::prep::PreparedTextResponse;
use super::*;
use crate::agent::runloop::unified::goal_claim::{ClaimEvidence, GoalClaim};
use crate::agent::runloop::unified::turn::turn_loop::MAX_ASSISTANT_TEXT_RESPONSES_PER_TURN;

const NAVIGATION_RESUME_NOTE: &str = "Navigation synthesis is complete. Tools are available under current policy for one bounded execution attempt. Reuse retained evidence; take the next concrete action and verify it. No tool, loop, approval, or verification limit is increased.";

/// The continuation decision plus the navigation-resume allowance that
/// gates the recording stage.
pub(super) struct ContinuationComputation {
    pub(super) decision: InterimTextContinuationDecision,
    pub(super) navigation_resume_allowed: bool,
    /// Tells the model its tools are back, once its reply is recorded.
    pub(super) resume_note: Option<&'static str>,
    /// Sent with the next request when the turn continues.
    pub(super) directive: &'static str,
}

impl TurnContext<'_> {
    /// Compute whether this text response continues the turn, applying the
    /// tracker override and the navigation/relaxed-counter side effects.
    pub(super) async fn compute_text_continuation(
        &mut self,
        prepared: &PreparedTextResponse,
    ) -> ContinuationComputation {
        let consecutive_relaxed = self.harness_state.consecutive_relaxed_continuations;
        let navigation_resume_allowed = prepared.tool_free_recovery_pass
            && prepared.navigation_summary_valid
            && self.session_stats.navigation_recovery
                == crate::agent::runloop::unified::state::NavigationRecovery::Synthesizing
            && !self.is_planning_active()
            && prepared.proposed_plan.is_none()
            && !self.harness_state.wall_clock_exhausted()
            && !self.harness_state.wall_clock_exhausted_emitted
            && !self.harness_state.turn_refused()
            && self.session_stats.preflight_recovery.is_clear()
            && crate::agent::runloop::unified::stop_requests::stop_outcome(self.ctrl_c_state).is_none()
            && crate::agent::runloop::unified::turn::tool_outcomes::helpers::tracker_auto_continue_enabled(
                self.vt_cfg.as_ref(),
            );
        let continuation_decision = if prepared.tool_free_recovery_pass && !navigation_resume_allowed {
            // Non-navigation recovery remains terminal. Only typed navigation
            // synthesis can spend the request's single execution allowance.
            let decision = evaluate_interim_text_continuation(
                self.full_auto,
                self.is_planning_active(),
                self.working_history,
                &prepared.text,
                consecutive_relaxed,
            );
            InterimTextContinuationDecision {
                should_continue: false,
                reason: "tool_free_recovery_terminal",
                is_interim_progress: decision.is_interim_progress,
                last_user_follow_up: decision.last_user_follow_up,
                recent_tool_activity: decision.recent_tool_activity,
                last_user_requested_progressive_work: decision.last_user_requested_progressive_work,
                is_relaxed_continuation: false,
            }
        } else if prepared.proposed_plan.is_some() {
            // A completed plan is terminal in every mode: it must reach the
            // persist/approval handoff below instead of being continued away
            // as interim progress. Evaluate continuation intent solely to
            // populate diagnostic fields for the tracing log.
            let decision = evaluate_interim_text_continuation(
                self.full_auto,
                self.is_planning_active(),
                self.working_history,
                &prepared.text,
                consecutive_relaxed,
            );
            InterimTextContinuationDecision {
                should_continue: false,
                reason: "completed_plan_terminal",
                is_interim_progress: decision.is_interim_progress,
                last_user_follow_up: decision.last_user_follow_up,
                recent_tool_activity: decision.recent_tool_activity,
                last_user_requested_progressive_work: decision.last_user_requested_progressive_work,
                is_relaxed_continuation: false,
            }
        } else {
            evaluate_interim_text_continuation(
                self.full_auto,
                self.is_planning_active(),
                self.working_history,
                &prepared.text,
                consecutive_relaxed,
            )
        };

        // Tracker-aware override (shipped runloop surface): when task_tracker
        // still has incomplete steps, status recaps must continue instead of
        // ending the turn and nudging the user.
        //
        // Adoption gate: a fresh informational request must not be redirected
        // into unrelated workspace tracker work. Require successful tracker
        // adoption or an explicit follow-up in this session before
        // the workspace tracker can force continuation. Restoration uses the
        // same adoption boundary.
        //
        // Only navigation synthesis may use this override to resume in-turn.
        // Completed plans and all other tool-free recoveries stay terminal.
        // In-turn override is gated on `auto_continue_tracker` only —
        // `cross_turn_turns == 0` disables only the outer auto-queue.
        // Complete probes clear the cache so auto-continue stops when the
        // tracker finishes; Unavailable keeps the last known incomplete set.
        let tracker_adoption_allowed = self.tool_registry.tracker_adopted_for_request();
        let live_probe = if !continuation_decision.should_continue
            && (!prepared.tool_free_recovery_pass || navigation_resume_allowed)
            && prepared.proposed_plan.is_none()
            && !self.is_planning_active()
            && tracker_adoption_allowed
            && crate::agent::runloop::unified::turn::tool_outcomes::helpers::tracker_auto_continue_enabled(
                self.vt_cfg.as_ref(),
            ) {
            crate::agent::runloop::unified::turn::tool_outcomes::helpers::probe_tracker_incomplete(self.tool_registry)
                .await
        } else {
            crate::agent::runloop::unified::turn::tool_outcomes::helpers::TrackerProbeOutcome::Unavailable
        };
        let effective_incomplete = self.harness_state.apply_tracker_probe(live_probe);
        let tracker_incomplete = effective_incomplete.is_some_and(|items| !items.is_empty());
        let continuation_decision = if !continuation_decision.should_continue
            && (!prepared.tool_free_recovery_pass || navigation_resume_allowed)
            && prepared.proposed_plan.is_none()
            && !self.is_planning_active()
            && tracker_adoption_allowed
            && crate::agent::runloop::unified::turn::tool_outcomes::helpers::tracker_auto_continue_enabled(
                self.vt_cfg.as_ref(),
            )
            && tracker_incomplete
        {
            apply_tracker_continuation_override(
                continuation_decision,
                true,
                self.is_planning_active(),
                &prepared.text,
                self.harness_state.ended_on_safety_block(),
            )
        } else {
            continuation_decision
        };
        // The outer tracker/goal auto-queue reads this after the turn ends.
        self.session_stats
            .set_last_turn_ended_on_safety_block(self.harness_state.ended_on_safety_block());

        let resuming_navigation = navigation_resume_allowed && continuation_decision.should_continue;
        self.harness_state
            .goal
            .note_reply(prepared.tool_free_recovery_pass || self.harness_state.wall_clock_exhausted());
        let (continuation_decision, directive) = if resuming_navigation || prepared.proposed_plan.is_some() {
            (continuation_decision, AUTONOMOUS_CONTINUE_DIRECTIVE)
        } else {
            self.answer_goal_claim(continuation_decision, &prepared.text).await
        };

        if resuming_navigation {
            self.session_stats.navigation_recovery.consume();
            self.harness_state.resume_after_navigation_synthesis();
        }

        // Track consecutive relaxed continuations to prevent infinite loops.
        if continuation_decision.should_continue && continuation_decision.is_relaxed_continuation {
            self.harness_state.consecutive_relaxed_continuations += 1;
        } else if continuation_decision.should_continue {
            // Non-relaxed continuation resets the counter
            self.harness_state.consecutive_relaxed_continuations = 0;
        } else {
            // Turn is ending, reset the counter
            self.harness_state.consecutive_relaxed_continuations = 0;
        }
        ContinuationComputation {
            decision: continuation_decision,
            navigation_resume_allowed,
            resume_note: resuming_navigation.then_some(NAVIGATION_RESUME_NOTE),
            directive,
        }
    }

    /// Let a stopped goal or a goal stop claim override every continuation
    /// heuristic. A claim ends the turn so the goal can settle, unless the
    /// harness questions it. A goal that `update_goal` or the user already
    /// stopped leaves nothing to continue.
    async fn answer_goal_claim(
        &mut self,
        mut decision: InterimTextContinuationDecision,
        reply: &str,
    ) -> (InterimTextContinuationDecision, &'static str) {
        let bound = self.harness_state.goal.activation();
        if bound.is_none() || self.is_planning_active() {
            return (decision, AUTONOMOUS_CONTINUE_DIRECTIVE);
        }
        let (active, stopped) = {
            let tracker = self.goal_tracker.lock().await;
            (tracker.active_activation_id(), tracker.has_goal() && !tracker.is_active())
        };
        if stopped {
            decision.should_continue = false;
            decision.reason = "goal_stopped";
            decision.is_relaxed_continuation = false;
            return (decision, AUTONOMOUS_CONTINUE_DIRECTIVE);
        }
        let Some(claim) = GoalClaim::parse(reply).filter(|_| active == bound) else {
            return (decision, AUTONOMOUS_CONTINUE_DIRECTIVE);
        };
        let evidence = ClaimEvidence {
            tools_were_paused: self.harness_state.recovered_this_turn(),
            work_looks_open: decision.should_continue,
            // This reply is counted after the decision, so leave room for it.
            may_ask_again: !self.harness_state.ended_on_safety_block()
                && self.harness_state.consecutive_assistant_text_responses + 1 < MAX_ASSISTANT_TEXT_RESPONSES_PER_TURN,
        };
        let question = self.harness_state.goal.question(claim, evidence);
        decision.should_continue = question.is_some();
        decision.reason = if question.is_some() {
            "goal_claim_questioned"
        } else {
            "goal_claim_accepted"
        };
        decision.is_relaxed_continuation = false;
        (decision, question.unwrap_or(AUTONOMOUS_CONTINUE_DIRECTIVE))
    }
}
