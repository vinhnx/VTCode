//! Scope-review and observable-manual-verification classification for
//! planning-workflow verification commands.

use std::path::Path;

use super::{
    contains_shell_metacharacter, git_verification_command_start, is_concrete_target,
    is_git_command_token, parse_bracket_list, verification_words,
};

/// Scope review is an explicit step category, never inferred from a Git command.
/// Both `scope` and `scoped` phrasing qualify when paired with a review verb.
pub(crate) fn is_scope_review_action(action: &str) -> bool {
    let words = action.to_ascii_lowercase().replace('-', " ");
    let words: Vec<&str> = words
        .split_whitespace()
        .map(|word| word.trim_matches(|character: char| character.is_ascii_punctuation()))
        .collect();
    (words.contains(&"scope") || words.contains(&"scoped"))
        && words
            .iter()
            .any(|word| matches!(*word, "review" | "check" | "confirm" | "verify"))
}

pub(crate) fn is_concrete_file_target(value: &str) -> bool {
    let path = value.trim().trim_matches(['`', '\'', '"']);
    is_concrete_target(path)
        && (Path::new(path).extension().is_some() || path.contains('/') || path.contains('\\'))
        && !path
            .chars()
            .any(|character| matches!(character, ';' | '&' | '|' | '$' | '<' | '>' | '*' | '?'))
}

/// Listing checks establish workspace scope, not source or behavior correctness.
pub(super) fn is_scope_listing(words: &[&str]) -> bool {
    let Some(start) = git_verification_command_start(words) else {
        return false;
    };
    match words.get(start + 1) {
        Some(&"status") => true,
        Some(&"diff") => words
            .iter()
            .skip(start + 2)
            .any(|arg| matches!(*arg, "--name-only" | "--name-status" | "--stat" | "--shortstat" | "--numstat")),
        _ => false,
    }
}

/// Tolerate the bracket-group conjunction emitted by retained planning drafts.
/// Each command remains a separate scope check in generated trackers.
pub(crate) fn parse_scope_review_checks(value: &str) -> Vec<String> {
    parse_bracket_list(&value.replace("] and [", "], ["))
}

pub(crate) fn is_scope_review_command(value: &str) -> bool {
    if value.contains(['\n', '\r']) {
        return false;
    }
    let words = verification_words(value);
    let Some(start) = git_verification_command_start(&words) else {
        return false;
    };
    matches!(words.get(start + 1), Some(&"status" | &"diff"))
        && !words.iter().skip(start + 1).any(|word| is_git_command_token(word))
        && words.iter().all(|word| !contains_shell_metacharacter(word))
        && words.iter().skip(start + 2).all(|arg| {
            !["--check", "--output", "--ext-diff", "--exec", "--no-index"]
                .iter()
                .any(|flag| arg.starts_with(flag))
        })
}

/// Luu agentic-testing: fresh-context independent re-derivation counts as verification.
/// Accepts `independent-rederive <target> (fresh context, no helper reuse)`
/// so high-risk steps can require an oracle independent of production helpers.
pub(crate) fn is_independent_rederivation(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    let fresh = lowered.contains("fresh") || lowered.contains("independent");
    let rederive = lowered.contains("re-derive") || lowered.contains("rederive") || lowered.contains("re derive");
    let no_reuse = lowered.contains("without reusing")
        || lowered.contains("no helper reuse")
        || lowered.contains("no reuse")
        || lowered.contains("fresh context");
    if !(fresh && rederive && no_reuse) {
        return false;
    }
    // Require a concrete target beyond the keywords so vacuous
    // `independent rederive fresh context` cannot pass as verification.
    verification_words(value).len() >= 4
}

pub(super) fn is_observable_manual_verification(value: &str) -> bool {
    let words = verification_words(value);
    if words.len() < 2 {
        return false;
    }

    const CUES: &[&str] = &[
        "benchmark",
        "benchmarks",
        "check",
        "checks",
        "compare",
        "compares",
        "confirm",
        "confirms",
        "instrument",
        "instrumented",
        "launch",
        "launches",
        "measure",
        "measures",
        "record",
        "records",
        "review",
        "reviews",
        "observe",
        "observes",
        "inspect",
        "inspects",
        "profile",
        "profiles",
        "run",
        "runs",
        "test",
        "tests",
        "validate",
        "validates",
        "verify",
        "verifies",
    ];
    const EVIDENCE: &[&str] = &[
        "after",
        "baseline",
        "before",
        "cold",
        "debug",
        "duration",
        "durations",
        "faster",
        "fewer",
        "improve",
        "improved",
        "improvement",
        "improves",
        "latency",
        "log",
        "logs",
        "metric",
        "metrics",
        "output",
        "outputs",
        "phase",
        "phases",
        "read",
        "reads",
        "reported",
        "result",
        "results",
        "speed",
        "startup",
        "time",
        "times",
        "timing",
        "unchanged",
        "warm",
        "launch",
        "launches",
        "prompt",
    ];

    let cue_count = words
        .iter()
        .filter(|word| CUES.iter().any(|cue| word.eq_ignore_ascii_case(cue)))
        .count();
    if cue_count == 0 {
        return false;
    }

    let evidence_count = words
        .iter()
        .filter(|word| {
            word.chars().any(|character| character.is_ascii_digit())
                || EVIDENCE.iter().any(|evidence| word.eq_ignore_ascii_case(evidence))
        })
        .count();
    let has_non_temporal_evidence = words.iter().any(|word| {
        !matches!(*word, "after" | "before") && EVIDENCE.iter().any(|evidence| word.eq_ignore_ascii_case(evidence))
    });
    let legacy_observable_marker = [
        "assert",
        "available",
        "completes",
        "contains",
        "deferred",
        "emits",
        "expected",
        "fails",
        "finishes",
        "holds",
        "includes",
        "matches",
        "manual",
        "measure",
        "never",
        "observable",
        "outputs",
        "persists",
        "preserves",
        "remains",
        "renders",
        "reports",
        "returns",
        "shows",
        "starts",
        "stays",
        "survives",
        "updates",
        "visible",
        "waits",
    ]
    .iter()
    .any(|marker| words.iter().any(|word| word.eq_ignore_ascii_case(marker)));
    let tests_pass = words
        .iter()
        .any(|word| word.eq_ignore_ascii_case("tests") || word.eq_ignore_ascii_case("checks"))
        && words.iter().any(|word| word.eq_ignore_ascii_case("pass"));

    (evidence_count >= 2 && has_non_temporal_evidence) || legacy_observable_marker || tests_pass
}
