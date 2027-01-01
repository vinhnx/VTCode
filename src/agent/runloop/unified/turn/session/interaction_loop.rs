use vtcode_core::hooks::SessionEndReason;

use crate::agent::runloop::ResumeSession;
use crate::agent::runloop::unified::planning_workflow::PlanExecutionTarget;

pub(crate) use super::interaction_loop_runner::run_interaction_loop;

#[derive(Debug)]
pub(crate) enum InteractionOutcome {
    Continue {
        input: String,
        prompt_message_index: Option<usize>,
        turn_id: String,
    },
    /// A direct tool command (e.g. `!cmd` / `run ...`) was executed and rendered;
    /// no LLM turn should be started for this loop iteration.
    DirectToolHandled,
    /// A direct user command launched background work. Its matching terminal
    /// notice updates state and transcript but does not create a model turn.
    DirectBackgroundToolHandled {
        completion_identity: String,
    },
    /// The idle boundary consumed one or more background completion events.
    /// The outer loop decides whether to schedule the bounded continuation.
    BackgroundCompletionReady,
    Exit {
        reason: SessionEndReason,
    },
    Resume {
        resume_session: Box<ResumeSession>,
    },
    /// Plan approved by user (Claude Code style HITL) - continue with implementation
    PlanApproved {
        target: PlanExecutionTarget,
    },
}
