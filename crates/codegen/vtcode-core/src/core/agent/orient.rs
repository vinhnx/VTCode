//! Orient phase for agent sessions.
//!
//! Following the long-running harness pattern: "the agent must orient itself
//! before it can act." The orient phase reads external artifacts (progress
//! ledger, harness artifacts, loop memory, git log) so the agent has an
//! accurate picture of the current state without re-exploring from scratch.
//!
//! This is the just-in-time context injection: references and summaries rather
//! than full content, keeping the context lean while providing grounding.

use super::handoff::HandoffRequest;

/// Structured orientation context gathered at session start.
#[derive(Debug, Clone)]
pub struct OrientationContext {
    /// Summary of the progress ledger (completion ratio, stalled status, milestones).
    pub progress_summary: Option<String>,
    /// Summary of the current spec artifact.
    pub spec_summary: Option<String>,
    /// Summary of the current contract artifact.
    pub contract_summary: Option<String>,
    /// Summary of the sprint contract (pre-sprint negotiation).
    pub sprint_contract_summary: Option<String>,
    /// Summary of the last evaluation.
    pub evaluation_summary: Option<String>,
    /// Summary of the last outcome verification.
    pub outcome_verification_summary: Option<String>,
    /// Recent git log (last N commits).
    pub recent_git_log: Option<String>,
    /// Loop memory notes from previous iterations.
    pub loop_notes: Option<String>,
    /// Loop decisions from previous iterations.
    pub loop_decisions: Option<String>,
    /// Compaction summary from previous sessions.
    pub compaction_summary: Option<String>,
    /// Feature list summary — the persistent artifact the planner creates and
    /// the evaluator modifies during feedback-driven replanning.
    pub feature_list_summary: Option<String>,
    /// Context reset manifest — present when the previous session triggered a
    /// context reset (stall or compaction). Signals that this session starts
    /// from a clean context and should reorient from artifacts only.
    pub context_reset_manifest: Option<String>,
    /// Handoff from a previous agent, if any.
    pub handoff: Option<HandoffRequest>,
}

impl OrientationContext {
    /// Render the orientation context as a section for the system prompt.
    ///
    /// Returns `None` if there is no meaningful context to inject (fresh session).
    pub fn to_prompt_section(&self) -> Option<String> {
        let mut parts = Vec::new();

        if let Some(progress) = &self.progress_summary {
            parts.push(format!("### Progress\n{progress}"));
        }
        if let Some(spec) = &self.spec_summary {
            parts.push(format!("### Spec\n{spec}"));
        }
        if let Some(contract) = &self.contract_summary {
            parts.push(format!("### Contract\n{contract}"));
        }
        if let Some(sprint) = &self.sprint_contract_summary {
            parts.push(format!("### Sprint Contract\n{sprint}"));
        }
        if let Some(eval) = &self.evaluation_summary {
            parts.push(format!("### Last Evaluation\n{eval}"));
        }
        if let Some(outcome) = &self.outcome_verification_summary {
            parts.push(format!("### Outcome Verification\n{outcome}"));
        }
        if let Some(git) = &self.recent_git_log {
            parts.push(format!("### Recent Git Log\n{git}"));
        }
        if let Some(notes) = &self.loop_notes {
            parts.push(format!("### Loop Notes\n{notes}"));
        }
        if let Some(decisions) = &self.loop_decisions {
            parts.push(format!("### Loop Decisions\n{decisions}"));
        }
        if let Some(compaction) = &self.compaction_summary {
            parts.push(format!("### Previous Session Summary\n{compaction}"));
        }
        if let Some(feature_list) = &self.feature_list_summary {
            parts.push(format!("### Feature List\n{feature_list}"));
        }
        if let Some(reset) = &self.context_reset_manifest {
            parts.push(format!(
                "### Context Reset\n\
                 This session starts from a clean context. Previous conversation \
                 history was deliberately discarded to clear noise and bad \
                 assumptions. Reorient from the artifacts below.\n\n{reset}"
            ));
        }
        if let Some(handoff) = &self.handoff {
            parts.push(handoff.to_handoff_prompt());
        }

        if parts.is_empty() {
            return None;
        }

        Some(format!("[Orientation Context]\n\n{}", parts.join("\n\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_context_returns_none() {
        let ctx = OrientationContext {
            progress_summary: None,
            spec_summary: None,
            contract_summary: None,
            sprint_contract_summary: None,
            evaluation_summary: None,
            outcome_verification_summary: None,
            recent_git_log: None,
            loop_notes: None,
            loop_decisions: None,
            compaction_summary: None,
            feature_list_summary: None,
            context_reset_manifest: None,
            handoff: None,
        };
        assert!(ctx.to_prompt_section().is_none());
    }

    #[test]
    fn single_field_produces_section() {
        let ctx = OrientationContext {
            progress_summary: Some("Goal: test | Completion: 50%".to_string()),
            spec_summary: None,
            contract_summary: None,
            sprint_contract_summary: None,
            evaluation_summary: None,
            outcome_verification_summary: None,
            recent_git_log: None,
            loop_notes: None,
            loop_decisions: None,
            compaction_summary: None,
            feature_list_summary: None,
            context_reset_manifest: None,
            handoff: None,
        };
        let section = ctx.to_prompt_section().expect("should have section");
        assert!(section.contains("[Orientation Context]"));
        assert!(section.contains("### Progress"));
        assert!(section.contains("Goal: test"));
    }

    #[test]
    fn multiple_fields_rendered() {
        let ctx = OrientationContext {
            progress_summary: Some("progress".to_string()),
            spec_summary: Some("spec".to_string()),
            contract_summary: None,
            sprint_contract_summary: None,
            evaluation_summary: None,
            outcome_verification_summary: None,
            recent_git_log: Some("abc123 commit".to_string()),
            loop_notes: None,
            loop_decisions: None,
            compaction_summary: None,
            feature_list_summary: Some("auth, api".to_string()),
            context_reset_manifest: None,
            handoff: None,
        };
        let section = ctx.to_prompt_section().expect("should have section");
        assert!(section.contains("### Progress"));
        assert!(section.contains("### Spec"));
        assert!(section.contains("### Recent Git Log"));
        assert!(section.contains("### Feature List"));
        // contract should be absent
        assert!(!section.contains("### Contract"));
    }

    #[test]
    fn context_reset_manifest_rendered() {
        let ctx = OrientationContext {
            progress_summary: Some("Goal: test | Completion: 50%".to_string()),
            spec_summary: None,
            contract_summary: None,
            sprint_contract_summary: None,
            evaluation_summary: None,
            outcome_verification_summary: None,
            recent_git_log: None,
            loop_notes: None,
            loop_decisions: None,
            compaction_summary: None,
            feature_list_summary: None,
            context_reset_manifest: Some("# Context Reset Manifest\n\n**Trigger:** stall".to_string()),
            handoff: None,
        };
        let section = ctx.to_prompt_section().expect("should have section");
        assert!(section.contains("### Context Reset"));
        assert!(section.contains("clean context"));
        assert!(section.contains("**Trigger:** stall"));
    }
}
