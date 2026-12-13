use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EvalCategory {
    #[default]
    Capability,
    Regression,
}

impl EvalCategory {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Capability => "Capability",
            Self::Regression => "Regression",
        }
    }
    pub fn as_str(&self) -> &'static str {
        self.label()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    #[default]
    Pass,
    Fail,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalTask {
    pub id: String,
    pub name: String,
    pub category: EvalCategory,
    pub prompt: String,
    pub verify_commands: Vec<String>,
    pub timeout_secs: Option<u64>,
    /// Tools that must appear in the attempt trace (tool-selection checks,
    /// e.g. `load_skill` for skill-trigger evals). Names use the trace
    /// vocabulary recorded in `HarnessTraceSummary::tool_counts`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_tools: Vec<String>,
    /// Tools that must not appear in the attempt trace (negative controls,
    /// e.g. `load_skill` must stay unused on plain tasks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_tools: Vec<String>,
    /// Maximum model turns allowed for the attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u64>,
    /// Maximum tool calls allowed for the attempt (thrash guard).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tool_calls: Option<u64>,
    /// Maximum gross tokens (input + output) allowed for the attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// Maximum priced cost in USD allowed for the attempt. An unpriced
    /// attempt cannot prove it is under budget and fails closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
}

impl EvalTask {
    /// Whether the task declares any process/efficiency expectation that
    /// [`crate::grade_attempt`] can check against the attempt trace/cost.
    pub(crate) fn has_process_expectations(&self) -> bool {
        !self.expected_tools.is_empty()
            || !self.forbidden_tools.is_empty()
            || self.max_turns.is_some()
            || self.max_tool_calls.is_some()
            || self.max_tokens.is_some()
            || self.max_cost_usd.is_some()
    }

    /// Whether positive evidence other than the agent's own claim can pass
    /// this task: a non-blank verify command, or an expected tool that must
    /// have run successfully. Budgets and forbidden tools are constraints
    /// only — they can fail an attempt, never prove one happened — so they
    /// do not count as a signal on their own.
    pub(crate) fn has_verification_signal(&self) -> bool {
        self.verify_commands.iter().any(|command| !command.trim().is_empty()) || !self.expected_tools.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task() -> EvalTask {
        EvalTask {
            id: "t".into(),
            name: "t".into(),
            category: EvalCategory::Capability,
            prompt: "p".into(),
            verify_commands: vec![],
            timeout_secs: None,
            expected_tools: vec![],
            forbidden_tools: vec![],
            max_turns: None,
            max_tool_calls: None,
            max_tokens: None,
            max_cost_usd: None,
        }
    }

    #[test]
    fn verification_signal_requires_commands_or_expectations() {
        assert!(!task().has_verification_signal());
        let mut blank = task();
        blank.verify_commands = vec!["  ".into()];
        assert!(!blank.has_verification_signal());
        let mut commanded = task();
        commanded.verify_commands = vec!["true".into()];
        assert!(commanded.has_verification_signal());
        let mut expected = task();
        expected.expected_tools = vec!["load_skill".into()];
        assert!(expected.has_verification_signal());
        // Constraints alone are not evidence: the agent could do nothing
        // and still satisfy them.
        let mut budget_only = task();
        budget_only.max_turns = Some(8);
        assert!(!budget_only.has_verification_signal());
        let mut forbidden_only = task();
        forbidden_only.forbidden_tools = vec!["load_skill".into()];
        assert!(!forbidden_only.has_verification_signal());
    }

    #[test]
    fn process_expectations_round_trip_through_json() {
        let mut task = task();
        task.expected_tools = vec!["load_skill".into()];
        task.forbidden_tools = vec!["web_fetch".into()];
        task.max_turns = Some(8);
        task.max_tool_calls = Some(20);
        task.max_tokens = Some(50_000);
        task.max_cost_usd = Some(0.25);
        let json = serde_json::to_string(&task).unwrap();
        let back: EvalTask = serde_json::from_str(&json).unwrap();
        assert_eq!(back.expected_tools, vec!["load_skill"]);
        assert_eq!(back.forbidden_tools, vec!["web_fetch"]);
        assert_eq!(back.max_turns, Some(8));
        assert_eq!(back.max_tool_calls, Some(20));
        assert_eq!(back.max_tokens, Some(50_000));
        assert_eq!(back.max_cost_usd, Some(0.25));
        // Legacy suites without the new fields still deserialize.
        let legacy: EvalTask = serde_json::from_str(
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":[],"timeout_secs":null}"#,
        )
        .unwrap();
        assert!(!legacy.has_process_expectations());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalRunResult {
    pub task_id: String,
    pub outcome: RunOutcome,
    pub error_message: Option<String>,
    pub duration_secs: f64,
    pub attempt: u32,
    pub cost_usd: Option<f64>,
    pub transcript_path: Option<String>,
    /// Privacy-preserving summary of the attempt trace, when it was persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_summary: Option<crate::trace_analyzer::HarnessTraceSummary>,
}
