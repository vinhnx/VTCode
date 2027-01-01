//! Deterministic process and efficiency grading for a single attempt.
//!
//! Environment probes grade the *outcome*; this module grades how the
//! attempt got there, from evidence the harness already recorded: the
//! privacy-preserving trace summary (tool counts, turns, tokens) and the
//! priced attempt cost. It answers the process questions outcome probes
//! cannot: Was the expected tool (e.g. `load_skill`) actually used? Was a
//! forbidden tool used? Did the attempt thrash past its turn, tool-call,
//! token, or cost budget?
//!
//! Grading fails closed, mirroring the cost-efficiency rule that unknown
//! pricing is not free: a budget or tool expectation with no trace (or no
//! price) to check it against is a violation, not a pass. Evidence is
//! per-quantity, not mere trace presence: turn budgets need turn records,
//! tool budgets and forbidden-tool absence need turn-or-tool records, and
//! token budgets need a usage record — an empty or partial summary proves
//! nothing. Expected tools must have a *successful* invocation on record;
//! a failed attempt counts against forbidden tools, not toward expected
//! ones. Token totals use the analyzer's chosen usage aggregate (per-turn
//! records win over thread aggregates, pre-existing reporting semantics),
//! so irregular traces mixing both shapes can undercount; production
//! traces carry one shape. Callers apply these violations only to attempts
//! the executor reported as `Pass` — `run_suite_with_options` downgrades
//! such attempts to `Fail`.

use crate::report::priced_cost;
use crate::task::{EvalRunResult, EvalTask};
use crate::trace_analyzer::{OTHER_TOOL_LABEL, safe_tool_name};

/// Canonicalize a suite tool name for grading, or `None` when the name is
/// not already in trace vocabulary (padded, wrong-case, unknown, or the
/// `other_tool` bucket itself, which proves no specific tool ran). Suite
/// validation rejects such names; direct callers get a violation instead
/// of a silent mismatch in either direction.
fn canonical_tool(tool: &str) -> Option<&'static str> {
    let canonical = safe_tool_name(tool);
    (canonical == tool && canonical != OTHER_TOOL_LABEL).then_some(canonical)
}

/// Return human-readable violations of `task`'s process/efficiency
/// expectations for one attempt. An empty result means every declared
/// expectation held (or the task declares none).
pub(crate) fn grade_attempt(task: &EvalTask, result: &EvalRunResult) -> Vec<String> {
    let mut violations = Vec::new();
    let trace = result.trace_summary.as_ref();
    // Skipped malformed lines (unparseable or over the analyzer's line cap)
    // may have hidden turns, tools, or usage, so no quantity in this trace
    // can certify absence or a budget. Unrecognized-but-valid lines are not
    // gated on: they are well-formed records from other/future producers.
    if task.has_process_expectations()
        && let Some(summary) = trace
        && summary.malformed_lines > 0
    {
        violations
            .push(format!("trace has {} malformed lines; process evidence is incomplete", summary.malformed_lines));
        return violations;
    }
    // Per-quantity evidence: a turn budget needs turn records, tool budgets
    // and forbidden-tool absence need turn-or-tool records. One quantity's
    // evidence never certifies another (a tools-only partial trace cannot
    // prove a turn budget).
    let turn_evidence = trace.is_some_and(|summary| summary.turns > 0);
    let tool_evidence = trace.is_some_and(|summary| summary.turns > 0 || summary.tool_calls > 0);

    for tool in &task.expected_tools {
        let Some(tool) = canonical_tool(tool) else {
            violations.push(format!("expected tool '{tool}' is not canonical trace vocabulary"));
            continue;
        };
        match trace {
            Some(summary) if summary.successful_tool_counts.get(tool).copied().unwrap_or(0) > 0 => {}
            Some(_) => violations.push(format!("expected tool '{tool}' has no successful invocation")),
            None => violations.push(format!("expected tool '{tool}' has no trace evidence")),
        }
    }
    for tool in &task.forbidden_tools {
        let Some(tool) = canonical_tool(tool) else {
            violations.push(format!("forbidden tool '{tool}' is not canonical trace vocabulary"));
            continue;
        };
        if !tool_evidence {
            violations.push(format!("forbidden tool '{tool}' absence has no trace evidence"));
        } else if trace.is_some_and(|summary| summary.tool_counts.contains_key(tool)) {
            violations.push(format!("forbidden tool '{tool}' was used"));
        }
    }

    if let Some(max_turns) = task.max_turns {
        match trace {
            Some(summary) if turn_evidence && summary.turns <= max_turns => {}
            Some(summary) if turn_evidence => {
                violations.push(format!("turns {} exceeded max_turns {max_turns}", summary.turns));
            }
            _ => violations.push(format!("max_turns {max_turns} has no trace evidence")),
        }
    }
    if let Some(max_tool_calls) = task.max_tool_calls {
        match trace {
            Some(summary) if tool_evidence && summary.tool_calls <= max_tool_calls => {}
            Some(summary) if tool_evidence => {
                violations.push(format!("tool calls {} exceeded max_tool_calls {max_tool_calls}", summary.tool_calls));
            }
            _ => violations.push(format!("max_tool_calls {max_tool_calls} has no trace evidence")),
        }
    }
    if let Some(max_tokens) = task.max_tokens {
        match trace {
            Some(summary) if summary.saw_usage => {
                let gross = summary
                    .token_usage
                    .input_tokens
                    .saturating_add(summary.token_usage.output_tokens);
                if gross > max_tokens {
                    violations.push(format!("gross tokens {gross} exceeded max_tokens {max_tokens}"));
                }
            }
            _ => violations.push(format!("max_tokens {max_tokens} has no trace evidence")),
        }
    }
    if let Some(max_cost_usd) = task.max_cost_usd {
        if !max_cost_usd.is_finite() {
            violations.push(format!("max_cost_usd {max_cost_usd} is not finite"));
        } else {
            match priced_cost(result.cost_usd) {
                Some(cost) if cost <= max_cost_usd => {}
                Some(cost) => violations.push(format!("cost ${cost:.6} exceeded max_cost_usd ${max_cost_usd:.6}")),
                None => violations.push(format!("max_cost_usd ${max_cost_usd:.6} has no priced cost evidence")),
            }
        }
    }

    violations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{EvalCategory, RunOutcome};
    use crate::trace_analyzer::{HarnessTraceSummary, TokenUsage};
    use std::collections::BTreeMap;

    fn task() -> EvalTask {
        EvalTask {
            id: "t".into(),
            name: "t".into(),
            category: EvalCategory::Capability,
            prompt: "p".into(),
            verify_commands: vec!["true".into()],
            timeout_secs: None,
            expected_tools: vec![],
            forbidden_tools: vec![],
            max_turns: None,
            max_tool_calls: None,
            max_tokens: None,
            max_cost_usd: None,
        }
    }

    fn result(trace: Option<HarnessTraceSummary>, cost: Option<f64>) -> EvalRunResult {
        EvalRunResult {
            task_id: "t".into(),
            outcome: RunOutcome::Pass,
            error_message: None,
            duration_secs: 0.0,
            attempt: 1,
            cost_usd: cost,
            transcript_path: None,
            trace_summary: trace,
        }
    }

    fn trace_with(tool: &str) -> HarnessTraceSummary {
        HarnessTraceSummary {
            turns: 3,
            tool_calls: 4,
            tool_counts: BTreeMap::from([(tool.to_string(), 1)]),
            successful_tool_counts: BTreeMap::from([(tool.to_string(), 1)]),
            saw_usage: true,
            token_usage: TokenUsage {
                input_tokens: 700,
                output_tokens: 300,
                ..TokenUsage::default()
            },
            ..HarnessTraceSummary::default()
        }
    }

    #[test]
    fn no_expectations_no_violations() {
        assert!(grade_attempt(&task(), &result(None, None)).is_empty());
    }

    #[test]
    fn expected_and_forbidden_tools_are_graded_from_trace() {
        let mut task = task();
        task.expected_tools = vec!["load_skill".into()];
        task.forbidden_tools = vec!["web_fetch".into()];
        assert!(grade_attempt(&task, &result(Some(trace_with("load_skill")), None)).is_empty());

        let missing = grade_attempt(&task, &result(Some(trace_with("read_file")), None));
        assert!(
            missing
                .iter()
                .any(|v| v.contains("expected tool 'load_skill' has no successful invocation")),
            "{missing:?}"
        );

        let forbidden = grade_attempt(&task, &result(Some(trace_with("web_fetch")), None));
        assert!(forbidden.iter().any(|v| v.contains("forbidden tool 'web_fetch' was used")), "{forbidden:?}");
    }

    #[test]
    fn missing_trace_fails_closed_for_tool_expectations() {
        let mut task = task();
        task.expected_tools = vec!["load_skill".into()];
        task.forbidden_tools = vec!["web_fetch".into()];
        let violations = grade_attempt(&task, &result(None, None));
        assert_eq!(violations.len(), 2, "{violations:?}");
        assert!(violations.iter().all(|v| v.contains("no trace evidence")), "{violations:?}");
    }

    #[test]
    fn budgets_pass_at_limit_and_fail_above_it() {
        let mut task = task();
        task.max_turns = Some(3);
        task.max_tool_calls = Some(4);
        task.max_tokens = Some(1_000);
        task.max_cost_usd = Some(0.10);
        assert!(grade_attempt(&task, &result(Some(trace_with("read_file")), Some(0.10))).is_empty());

        let over = grade_attempt(&task, &result(Some(trace_with("read_file")), Some(0.11)));
        assert!(over.iter().any(|v| v.contains("cost $0.110000 exceeded")), "{over:?}");

        task.max_turns = Some(2);
        let over_turns = grade_attempt(&task, &result(Some(trace_with("read_file")), Some(0.01)));
        assert!(over_turns.iter().any(|v| v.contains("turns 3 exceeded max_turns 2")), "{over_turns:?}");

        task.max_tokens = Some(999);
        let over_tokens = grade_attempt(&task, &result(Some(trace_with("read_file")), Some(0.01)));
        assert!(over_tokens.iter().any(|v| v.contains("gross tokens 1000 exceeded")), "{over_tokens:?}");
    }

    #[test]
    fn failed_expected_invocation_does_not_satisfy_expectation() {
        let mut task = task();
        task.expected_tools = vec!["load_skill".into()];
        // Attempted (tool_counts) but never succeeded (successful_tool_counts empty).
        let mut trace = trace_with("load_skill");
        trace.successful_tool_counts.clear();
        let violations = grade_attempt(&task, &result(Some(trace), None));
        assert!(violations.iter().any(|v| v.contains("no successful invocation")), "{violations:?}");
    }

    #[test]
    fn empty_summary_is_not_evidence_for_budgets_or_absence() {
        let mut task = task();
        task.forbidden_tools = vec!["load_skill".into()];
        task.max_turns = Some(8);
        task.max_tool_calls = Some(8);
        task.max_tokens = Some(1_000);
        // Some(default): the shape persist_eval_trace produced for an empty
        // event slice before it learned to fail on empty input.
        let violations = grade_attempt(&task, &result(Some(HarnessTraceSummary::default()), None));
        assert_eq!(violations.len(), 4, "{violations:?}");
        assert!(violations.iter().all(|v| v.contains("no trace evidence")), "{violations:?}");

        // Activity without any usage record still cannot prove a token budget.
        let mut no_usage = trace_with("read_file");
        no_usage.saw_usage = false;
        no_usage.token_usage = TokenUsage::default();
        let mut token_task = task.clone();
        token_task.max_tokens = Some(1_000);
        let violations = grade_attempt(&token_task, &result(Some(no_usage), None));
        assert!(violations.iter().any(|v| v.contains("max_tokens 1000 has no trace evidence")), "{violations:?}");
    }

    #[test]
    fn non_finite_cost_budget_fails_closed() {
        let mut task = task();
        task.max_cost_usd = Some(f64::INFINITY);
        let violations = grade_attempt(&task, &result(Some(trace_with("read_file")), Some(0.01)));
        assert!(violations.iter().any(|v| v.contains("is not finite")), "{violations:?}");
    }

    #[test]
    fn non_canonical_tool_names_are_violations_not_matches() {
        // Direct grade_attempt callers bypass suite validation; a padded or
        // wrong-case name must not silently match (expected) or silently
        // miss (forbidden), and the other_tool bucket proves no specific tool.
        let mut task = task();
        task.expected_tools = vec!["LOAD_SKILL".into()];
        task.forbidden_tools = vec![" load_skill".into(), "other_tool".into()];
        let trace = trace_with("load_skill");
        let violations = grade_attempt(&task, &result(Some(trace), None));
        assert_eq!(violations.len(), 3, "{violations:?}");
        assert!(violations.iter().all(|v| v.contains("not canonical trace vocabulary")), "{violations:?}");
    }

    #[test]
    fn partial_trace_evidence_does_not_certify_other_quantities() {
        // Tools ran but no turn was recorded: turn budgets have no evidence.
        let mut task = task();
        task.max_turns = Some(8);
        task.max_tool_calls = Some(8);
        let mut tools_only = trace_with("read_file");
        tools_only.turns = 0;
        let violations = grade_attempt(&task, &result(Some(tools_only), None));
        assert!(violations.iter().any(|v| v.contains("max_turns 8 has no trace evidence")), "{violations:?}");
        assert!(!violations.iter().any(|v| v.contains("max_tool_calls")), "{violations:?}");
    }

    #[test]
    fn malformed_lines_void_process_evidence() {
        // A skipped oversized invocation line could have hidden exactly
        // the forbidden call; budgets/absence cannot be certified.
        let mut task = task();
        task.forbidden_tools = vec!["load_skill".into()];
        task.max_tool_calls = Some(5);
        let mut trace = trace_with("read_file");
        trace.malformed_lines = 1;
        let violations = grade_attempt(&task, &result(Some(trace), None));
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("malformed lines"), "{violations:?}");
    }

    #[test]
    fn budgets_fail_closed_without_trace_or_price() {
        let mut task = task();
        task.max_turns = Some(5);
        task.max_cost_usd = Some(0.10);
        let violations = grade_attempt(&task, &result(None, None));
        assert!(violations.iter().any(|v| v.contains("max_turns 5 has no trace evidence")), "{violations:?}");
        assert!(violations.iter().any(|v| v.contains("no priced cost evidence")), "{violations:?}");
        // Non-finite or negative cost is unpriced, never "free".
        let violations = grade_attempt(&task, &result(Some(trace_with("read_file")), Some(f64::NAN)));
        assert_eq!(violations.len(), 1, "{violations:?}");
    }
}
