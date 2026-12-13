use crate::task::EvalTask;
use crate::trace_analyzer::{OTHER_TOOL_LABEL, safe_tool_name};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalSuite {
    pub(crate) id: String,
    pub name: String,
    pub tasks: Vec<EvalTask>,
    pub attempts: u32,
}

impl EvalSuite {
    /// Validate suite invariants shared by CLI and programmatic callers.
    ///
    /// Serde intentionally still accepts `attempts: 0` so persisted fixtures
    /// fail with this explicit error instead of a schema break.
    /// Structural invariants only. Whether a task needs positive verification
    /// evidence is caller policy (see `validate_verification_signals`): the
    /// `EvalExecutor` trait contract leaves outcome verification to the
    /// executor, so `run_suite` must not impose the CLI's signal policy on
    /// executors that verify internally.
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.attempts >= 1, "evaluation suite attempts must be at least one");
        anyhow::ensure!(!self.id.trim().is_empty(), "evaluation suite id must not be empty");
        anyhow::ensure!(!self.name.trim().is_empty(), "evaluation suite name must not be empty");
        anyhow::ensure!(!self.tasks.is_empty(), "evaluation suite must contain at least one task");

        let mut ids = HashSet::with_capacity(self.tasks.len());
        for task in &self.tasks {
            anyhow::ensure!(
                !task.id.trim().is_empty()
                    && task.id.trim() == task.id
                    && !task.id.chars().any(|c| c.is_whitespace() || c.is_control() || c == '|'),
                "evaluation task id must be non-empty without whitespace, control characters, or '|'"
            );
            anyhow::ensure!(ids.insert(task.id.as_str()), "duplicate evaluation task id '{}'", task.id);
            anyhow::ensure!(!task.name.trim().is_empty(), "evaluation task '{}' name must not be empty", task.id);
            anyhow::ensure!(!task.prompt.trim().is_empty(), "evaluation task '{}' prompt must not be empty", task.id);
            if let Some(timeout_secs) = task.timeout_secs {
                anyhow::ensure!(timeout_secs >= 1, "evaluation task '{}' timeout_secs must be at least one", task.id);
            }
            validate_tool_names(&task.expected_tools, task, "expected_tools")?;
            validate_tool_names(&task.forbidden_tools, task, "forbidden_tools")?;
            if let Some(conflict) = task
                .expected_tools
                .iter()
                .find(|tool| task.forbidden_tools.iter().any(|forbidden| forbidden == *tool))
            {
                anyhow::bail!("evaluation task '{}' lists tool '{conflict}' as both expected and forbidden", task.id);
            }
            for (field, value) in [
                ("max_turns", task.max_turns),
                ("max_tool_calls", task.max_tool_calls),
                ("max_tokens", task.max_tokens),
            ] {
                if let Some(value) = value {
                    anyhow::ensure!(value >= 1, "evaluation task '{}' {field} must be at least one", task.id);
                }
            }
            // Zero is valid here, unlike the count budgets: a priced-free
            // attempt (local model, cost 0.0) legitimately satisfies it.
            if let Some(max_cost_usd) = task.max_cost_usd {
                anyhow::ensure!(
                    max_cost_usd.is_finite() && max_cost_usd >= 0.0,
                    "evaluation task '{}' max_cost_usd must be finite and non-negative",
                    task.id
                );
            }
        }
        Ok(())
    }

    /// Positive-evidence policy for callers (such as the `vtcode eval` CLI)
    /// whose executor credits passes from agent claims plus probes: every
    /// task needs a verify command or an expected tool, so the agent's own
    /// report is never the only thing that can pass it. Deliberately not
    /// part of `validate()` — see its doc comment.
    pub fn validate_verification_signals(&self) -> anyhow::Result<()> {
        for task in &self.tasks {
            anyhow::ensure!(
                task.has_verification_signal(),
                "evaluation task '{}' needs a verify command or an expected tool; \
                 budgets and forbidden tools alone cannot prove the attempt happened",
                task.id
            );
        }
        Ok(())
    }
}

fn validate_tool_names(tools: &[String], task: &EvalTask, field: &str) -> anyhow::Result<()> {
    let mut seen = HashSet::with_capacity(tools.len());
    for tool in tools {
        anyhow::ensure!(
            !tool.trim().is_empty(),
            "evaluation task '{}' {field} must not contain empty tool names",
            task.id
        );
        // Tool names are compared in trace vocabulary. A name that is not
        // already canonical (padded, wrong case, or unknown and therefore
        // bucketed to other_tool) could never match as intended — for a
        // forbidden tool that silently fails open — so reject it loudly.
        // The other_tool bucket itself is also rejected: it is a fixed
        // point of the canonicalizer but proves no specific tool ran.
        anyhow::ensure!(
            safe_tool_name(tool) == tool.as_str() && tool.as_str() != OTHER_TOOL_LABEL,
            "evaluation task '{}' {field} tool '{tool}' is not a canonical trace tool name",
            task.id
        );
        anyhow::ensure!(seen.insert(tool.as_str()), "evaluation task '{}' {field} repeats tool '{tool}'", task.id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::EvalCategory;

    #[test]
    fn suite_round_trips_through_json() {
        let suite = EvalSuite {
            id: "s1".into(),
            name: "demo".into(),
            tasks: vec![crate::task::EvalTask {
                id: "t1".into(),
                name: "t1".into(),
                category: EvalCategory::Capability,
                prompt: "do it".into(),
                verify_commands: vec!["cargo test".into()],
                timeout_secs: Some(30),
                expected_tools: vec![],
                forbidden_tools: vec![],
                max_turns: None,
                max_tool_calls: None,
                max_tokens: None,
                max_cost_usd: None,
            }],
            attempts: 3,
        };
        let json = serde_json::to_string(&suite).unwrap();
        let back: EvalSuite = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, "s1");
        assert_eq!(back.attempts, 3);
        assert_eq!(back.tasks.len(), 1);
        assert_eq!(back.tasks[0].timeout_secs, Some(30));
    }

    #[test]
    fn suite_rejects_zero_attempts_via_validation() {
        // Serde itself allows 0; `validate()` is the shared guardrail called
        // by both the CLI entrypoint and `run_suite_with_options`.
        let suite: EvalSuite = serde_json::from_str(r#"{"id":"s","name":"n","tasks":[],"attempts":0}"#).unwrap();
        assert_eq!(suite.attempts, 0);
        assert!(suite.validate().is_err());
        let valid: EvalSuite = serde_json::from_str(
            r#"{"id":"s","name":"n","attempts":1,"tasks":[{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"]}]}"#,
        )
        .unwrap();
        assert!(valid.validate().is_ok());
    }

    fn suite_with_tasks(tasks_json: &str) -> EvalSuite {
        serde_json::from_str(&format!(r#"{{"id":"s","name":"n","attempts":1,"tasks":[{tasks_json}]}}"#))
            .expect("suite fixture parses")
    }

    #[test]
    fn validate_rejects_vacuous_and_contradictory_suites() {
        // No tasks at all: aggregate metrics would be meaningless zeros.
        let empty: EvalSuite = serde_json::from_str(r#"{"id":"s","name":"n","tasks":[],"attempts":1}"#).unwrap();
        assert!(empty.validate().is_err(), "empty suite must be rejected");
        // Duplicate task ids make per-task reports ambiguous.
        let dup = suite_with_tasks(
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"]},{"id":"t","name":"t2","category":"capability","prompt":"p","verify_commands":["true"]}"#,
        );
        assert!(dup.validate().is_err(), "duplicate ids must be rejected");
        // The verification-signal policy is separate from structural
        // validation: these suites are structurally fine (an executor that
        // verifies internally may run them) but the CLI signal check must
        // reject them, because only the agent's claim could pass them.
        for signal_less in [
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":[]}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["  "]}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":[],"forbidden_tools":["load_skill"]}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":[],"max_turns":8}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":[],"max_cost_usd":0.5}"#,
        ] {
            let suite = suite_with_tasks(signal_less);
            assert!(suite.validate().is_ok(), "structurally valid suite must pass validate(): {signal_less}");
            assert!(
                suite.validate_verification_signals().is_err(),
                "task without positive evidence must fail the signal check: {signal_less}"
            );
        }
        // An expected tool is positive evidence on its own.
        let expected_only = suite_with_tasks(
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":[],"expected_tools":["load_skill"]}"#,
        );
        assert!(expected_only.validate_verification_signals().is_ok());
        // Non-canonical tool names can never match trace vocabulary as
        // intended (padded/wrong-case would fail open for forbidden tools).
        for bad_tool in [
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"forbidden_tools":[" load_skill"]}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"forbidden_tools":["LOAD_SKILL"]}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"expected_tools":["load_skill","load_skill"]}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"expected_tools":["other_tool"]}"#,
        ] {
            assert!(
                suite_with_tasks(bad_tool).validate().is_err(),
                "non-canonical/duplicate tool must be rejected: {bad_tool}"
            );
        }
        // Expecting and forbidding the same tool is contradictory.
        let conflict = suite_with_tasks(
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"expected_tools":["load_skill"],"forbidden_tools":["load_skill"]}"#,
        );
        assert!(conflict.validate().is_err(), "expected/forbidden conflict must be rejected");
        // Zero count budgets and zero timeout can never hold. (A zero cost
        // cap is meaningful: priced-free local attempts satisfy it.)
        for bad in [
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"max_turns":0}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"timeout_secs":0}"#,
            r#"{"id":"t","name":"t","category":"capability","prompt":"p","verify_commands":["true"],"max_cost_usd":-1.0}"#,
        ] {
            assert!(suite_with_tasks(bad).validate().is_err(), "invalid budget/timeout must be rejected: {bad}");
        }
    }

    #[test]
    fn shipped_baseline_suites_pass_validation() {
        for json in [
            include_str!("../evals/smoke-workspace-basics.json"),
            include_str!("../evals/preview-budget-blocked-replan.json"),
        ] {
            let suite: EvalSuite = serde_json::from_str(json).unwrap();
            assert!(suite.validate().is_ok(), "shipped suite '{}' must validate", suite.id);
            assert!(
                suite.validate_verification_signals().is_ok(),
                "shipped suite '{}' must carry verification signals",
                suite.id
            );
        }
    }

    #[test]
    fn skill_trigger_suite_pins_trigger_and_negative_control_tasks() {
        let json = include_str!("../evals/skill-trigger-basics.json");
        let suite: EvalSuite = serde_json::from_str(json).unwrap();
        assert_eq!(suite.id, "skill-trigger-basics");
        assert!(suite.validate().is_ok());
        assert!(suite.validate_verification_signals().is_ok());
        let ids: Vec<&str> = suite.tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(ids, vec!["explicit-skill-load", "plain-task-no-skill", "skill-load-within-budget"]);
        let explicit = &suite.tasks[0];
        assert_eq!(explicit.expected_tools, vec!["load_skill"]);
        assert!(!explicit.verify_commands.is_empty());
        let negative = &suite.tasks[1];
        assert_eq!(negative.forbidden_tools, vec!["load_skill"]);
        let budgeted = &suite.tasks[2];
        assert_eq!(budgeted.expected_tools, vec!["load_skill"]);
        assert!(budgeted.max_turns.is_some() && budgeted.max_tool_calls.is_some());
    }

    #[test]
    fn preview_budget_blocked_replan_regression_suite_is_env_verified() {
        let json = include_str!("../evals/preview-budget-blocked-replan.json");
        let suite: EvalSuite = serde_json::from_str(json).unwrap();
        assert_eq!(suite.id, "preview-budget-blocked-replan");
        assert_eq!(suite.attempts, 3);
        assert_eq!(suite.tasks.len(), 3);
        for task in &suite.tasks {
            assert_eq!(task.category, EvalCategory::Regression);
            assert!(!task.prompt.is_empty());
            assert!(!task.verify_commands.is_empty());
        }
        let ids: Vec<&str> = suite.tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "preview-budget-no-retry",
                "blocked-handoff-resume",
                "replan-continuation"
            ]
        );
    }
}
