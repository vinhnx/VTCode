//! Plan shape validation and validator-owned repair feedback.

use super::sections::{
    ASSUMPTIONS_SECTION_ALIASES, IMPLEMENTATION_SECTION_ALIASES, ImplementationStepBlock, SUMMARY_SECTION_ALIASES,
    VALIDATION_SECTION_ALIASES, collect_implementation_step_blocks, find_placeholder_tokens, is_numbered_line,
    labeled_body_for_aliases, meaningful_section_lines, section_body_for_aliases,
};
use super::steps::{PLAN_TARGET_LABELS, marker_value, parse_bracket_list, step_action_segments};
use super::tracker::strip_embedded_tracker;
use super::verification::{
    VerificationValidationError, is_concrete_file_target, is_concrete_target, is_markdown_target,
    is_optional_markdown_verification, is_scope_review_action, is_scope_review_command, parse_scope_review_checks,
    validate_concrete_verification,
};

/// The canonical one-line step format that produces reliable validation and
/// tracker generation. All repair directives reference this so the model gets
/// the same contract from every prompt surface.
pub const CANONICAL_STEP_FORMAT: &str = "1. Action -> files: [path/to/file.rs] -> verify: [cargo check]";

/// Shared valid `verify:` examples for planning synthesis/repair prompts.
/// Binary runloop constants stay compile-time literals and preserve these
/// examples via presence tests; repair feedback contains only the contract.
pub const PLANNING_VERIFY_VALID_EXAMPLES: &str = "`verify: [cargo nextest run -p vtcode]`, `verify: [cargo check --locked]`, `verify: [rg -n 'symbol' src/file.rs]`, `verify: [sed -n '1,40p' docs/file.md]`, `verify: [grep -n 'symbol' src/file.rs]`, `verify: [test -f docs/file.md]`, `verify: [git show --stat HEAD]`";

/// Shared invalid `verify:` examples. Kept adjacent to
/// [`PLANNING_VERIFY_VALID_EXAMPLES`] so every prompt surface pairs them.
pub const PLANNING_VERIFY_INVALID_EXAMPLES: &str =
    "`verify: [run checks]`, `verify: [check later]`, `verify: [git diff --check]`";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanValidationReport {
    pub(crate) missing_sections: Vec<String>,
    pub(crate) placeholder_tokens: Vec<String>,
    pub(crate) open_decisions: Vec<String>,
    pub(crate) invalid_implementation_steps: Vec<String>,
    pub implementation_step_count: usize,
    /// Explicit workspace-scope checks; these do not establish content correctness.
    pub(crate) scope_review_step_count: usize,
    /// Non-scope steps whose verification must establish their own content outcome.
    pub(crate) content_verification_step_count: usize,
    pub(crate) validation_item_count: usize,
    pub(crate) assumption_count: usize,
    pub(crate) summary_present: bool,
}

impl PlanValidationReport {
    pub fn is_ready(&self) -> bool {
        self.missing_sections.is_empty()
            && self.placeholder_tokens.is_empty()
            && self.open_decisions.is_empty()
            && self.invalid_implementation_steps.is_empty()
            && self.summary_present
            && self.implementation_step_count > 0
            && self.validation_item_count > 0
            && self.assumption_count > 0
    }

    pub fn reasons(&self) -> Vec<String> {
        let mut reasons = Vec::new();
        if !self.missing_sections.is_empty() {
            reasons.push(format!("missing sections: {}", self.missing_sections.join(", ")));
        }
        if !self.placeholder_tokens.is_empty() {
            reasons.push(format!("placeholder tokens: {}", self.placeholder_tokens.join(", ")));
        }
        if !self.open_decisions.is_empty() {
            reasons.push(format!("unresolved decisions: {}", self.open_decisions.join("; ")));
        }
        if !self.invalid_implementation_steps.is_empty() {
            reasons.push(format!("invalid implementation steps: {}", self.invalid_implementation_steps.join("; ")));
        }
        if !self.summary_present {
            reasons.push("summary is empty".to_string());
        }
        if self.implementation_step_count == 0 {
            reasons.push("no implementation steps".to_string());
        }
        if self.validation_item_count == 0 {
            reasons.push("no validation items".to_string());
        }
        if self.assumption_count == 0 {
            reasons.push("no assumptions or defaults".to_string());
        }
        reasons
    }

    /// Produce bounded, validator-owned diagnostics for a repair directive.
    ///
    /// Unlike `reasons()`, which joins raw `open_decisions` lines (user/model
    /// controlled text), this method emits only validator-owned category
    /// summaries and step counts. It always includes the canonical step format
    /// so the model knows the exact contract to follow. This is safe to inject
    /// into a system message because every string here is validator-authored.
    pub fn repair_feedback(&self) -> String {
        let mut feedback = Vec::new();

        if !self.missing_sections.is_empty() {
            feedback.push(format!("missing required section(s): {}", self.missing_sections.join(", ")));
        }
        if !self.placeholder_tokens.is_empty() {
            feedback.push(format!("contains {} unresolved placeholder token(s)", self.placeholder_tokens.len()));
        }
        if !self.open_decisions.is_empty() {
            feedback.push(format!("contains {} unresolved decision marker(s)", self.open_decisions.len()));
        }
        if !self.invalid_implementation_steps.is_empty() {
            // Step numbers are parsed digits and reason strings are
            // validator-owned, so this is safe to echo.
            feedback.push(format!(
                "{} of {} implementation step(s) lack a concrete target or verification: {}",
                self.invalid_implementation_steps.len(),
                self.implementation_step_count,
                self.invalid_implementation_steps.join("; ")
            ));
        }
        if !self.summary_present {
            feedback.push("summary is empty".to_string());
        }
        if self.implementation_step_count == 0 {
            feedback.push("no implementation steps".to_string());
        }
        if self.validation_item_count == 0 {
            feedback.push("no validation items".to_string());
        }
        if self.assumption_count == 0 {
            feedback.push("no assumptions or defaults".to_string());
        }

        let mut result = if feedback.is_empty() {
            "The plan has validation issues".to_string()
        } else {
            format!("Plan validation issues: {}", feedback.join("; "))
        };
        result.push_str("\n\nRepair the listed defects in the retained draft; preserve valid steps. Step format:\n");
        result.push_str(CANONICAL_STEP_FORMAT);
        result.push_str(
            "\nName a concrete file path or symbol and a concrete verify command or observable check. \
             Separate commands with commas, preserving quoted commas. \
             Explicit scope-review steps require concrete files, a Git status/diff check, and an observable exclusive changed-file expectation (prefer the captured baseline); \
             they cannot replace content or functional verification. Return the complete plan, not approval commentary.",
        );
        result
    }
}

/// Preserve the best bounded public draft across planning repairs and resume.
/// Callers must pass final content only; private reasoning is never eligible.
pub fn retain_plan_recovery_draft(snapshot: &mut crate::exec::events::planning::PlanningRecoverySnapshot, text: &str) {
    if text.len() > 16 * 1024 {
        return;
    }
    let report = validate_plan_content(text);
    if !report.summary_present || report.implementation_step_count == 0 {
        return;
    }
    let defects = report.reasons().len() + report.invalid_implementation_steps.len();
    if snapshot.best_draft_defects.is_none_or(|best| defects <= best) {
        let redacted = vtcode_commons::sanitizer::redact_secrets(text.to_owned());
        snapshot.best_draft =
            Some(vtcode_commons::formatting::truncate_byte_budget(&redacted, 16 * 1024, "\n[truncated]"));
        snapshot.best_draft_defects = Some(defects);
        snapshot.validation_report = Some(if report.is_ready() {
            "The retained draft validates. Re-emit it as public final plan content without tool calls or approval prose.".to_owned()
        } else {
            let feedback = vtcode_commons::sanitizer::redact_secrets(report.repair_feedback());
            vtcode_commons::formatting::truncate_byte_budget(&feedback, 4096, "\n[truncated]")
        });
    }
}

fn scope_review_shape_error(
    step: &ImplementationStepBlock,
    segments: &[String],
    validation_body: Option<&str>,
) -> Option<String> {
    let fields: Vec<&str> = segments
        .iter()
        .skip(1)
        .map(String::as_str)
        .chain(step.lines.iter().skip(1).map(String::as_str))
        .collect();
    let targets: Vec<String> = fields
        .iter()
        .filter_map(|field| marker_value(field, PLAN_TARGET_LABELS))
        .flat_map(parse_bracket_list)
        .collect();
    if targets.is_empty() || !targets.iter().all(|target| is_concrete_file_target(target)) {
        return Some("scope review must name concrete file targets".to_string());
    }
    let verifications: Vec<String> = fields
        .iter()
        .filter_map(|field| marker_value(field, &["verify", "verification"]))
        .flat_map(parse_scope_review_checks)
        .collect();
    if verifications.is_empty() || !verifications.iter().any(|verify| is_scope_review_command(verify)) {
        return Some("scope review must include a concrete Git status or diff check".to_string());
    }
    // A scope-review step may pair its Git scope check with concrete gate
    // commands; each companion must stand alone as concrete verification
    // while only the Git check establishes changed-file scope.
    for (index, verify) in verifications.iter().enumerate() {
        if !is_scope_review_command(verify) && validate_concrete_verification(verify).is_err() {
            return Some(format!("verification item {} must be a concrete command or check", index + 1));
        }
    }
    // Expectations may accompany the command or live in the explicit outcome.
    // Match whole tokens, so README.md cannot stand in for other-README.md.
    let expectation = fields
        .iter()
        .filter_map(|field| marker_value(field, &["verify", "verification", "outcome"]))
        .chain(segments.first().map(String::as_str))
        .chain(validation_body)
        .collect::<Vec<_>>()
        .join(" ");
    let words: Vec<&str> = expectation
        .split_whitespace()
        .map(|word| word.trim_matches(|character: char| character.is_ascii_punctuation()))
        .collect();
    let has = |needle: &str| words.iter().any(|word| word.eq_ignore_ascii_case(needle));
    // A single named file can also use the concise `README-only` form.
    let shorthand = (targets.len() == 1)
        .then(|| {
            std::path::Path::new(targets[0].trim_matches(['`', '\'', '"']))
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(|stem| format!("{stem}-only"))
        })
        .flatten();
    let has_shorthand = shorthand.as_deref().is_some_and(|shorthand| words.contains(&shorthand));
    let has_exclusive_scope = has("only")
        || has_shorthand
        || (has("unchanged") && has("except"))
        || (has("no") && has("other") && has("than"));
    let is_reference_character =
        |character: char| character.is_alphanumeric() || matches!(character, '/' | '\\' | '.' | '_' | '-');
    let names_all_targets = targets.iter().all(|target| {
        let target = target.trim_matches(['`', '\'', '"']);
        has_shorthand
            || expectation.match_indices(target).any(|(index, _)| {
                expectation[..index]
                    .chars()
                    .next_back()
                    .is_none_or(|character| !is_reference_character(character))
                    && expectation[index + target.len()..]
                        .chars()
                        .next()
                        .is_none_or(|character| !is_reference_character(character))
            })
    });
    if !has_exclusive_scope
        || (![
            "differs",
            "differ",
            "changed",
            "changes",
            "modified",
            "unchanged",
            "edit",
            "edits",
        ]
        .iter()
        .any(|word| has(word))
            && !(has("no") && has("unrelated") && has("hunks")))
        || !names_all_targets
    {
        return Some(
            "scope review must state an observable expectation limiting changed files to its concrete targets"
                .to_string(),
        );
    }
    None
}

fn implementation_step_shape_error(step: &ImplementationStepBlock, validation_body: Option<&str>) -> Option<String> {
    let first_line = step.lines.first().map(String::as_str).unwrap_or_default();
    let action = first_line.trim();
    if action.is_empty() {
        return Some("action is empty".to_string());
    }

    let segments = step_action_segments(action);
    if segments.first().is_some_and(|action| is_scope_review_action(action)) {
        return scope_review_shape_error(step, &segments, validation_body);
    }
    let verify_index = segments
        .iter()
        .position(|segment| marker_value(segment, &["verify", "verification"]).is_some());
    let mut has_target = false;
    let mut invalid_target = false;
    let mut markdown_targets_only = true;

    if let Some(index) = verify_index {
        if index < 2 {
            return Some("must include a concrete target before the verification marker".to_string());
        }
        for target in segments.iter().skip(1).take(index.saturating_sub(1)) {
            if marker_value(target, &["outcome"]).is_some() {
                continue;
            }
            has_target = true;
            invalid_target |= !is_concrete_target(target);
            markdown_targets_only &= is_markdown_target(target);
        }
    } else if segments.len() > 1 {
        for target in segments.iter().skip(1) {
            if marker_value(target, &["outcome"]).is_some() {
                continue;
            }
            has_target = true;
            invalid_target |= !is_concrete_target(target);
            markdown_targets_only &= is_markdown_target(target);
        }
    }

    let mut has_verification = verify_index.is_some();
    let mut has_regular_verification = verify_index
        .and_then(|index| marker_value(&segments[index], &["verify", "verification"]))
        .is_some_and(|verify| !is_optional_markdown_verification(verify));
    let mut verification_error = verify_index
        .and_then(|index| marker_value(&segments[index], &["verify", "verification"]))
        .and_then(|verify| validate_concrete_verification(verify).err());
    let trailing_inline_fields = segments.iter().skip(verify_index.map_or(segments.len(), |index| index + 1));
    for continuation in trailing_inline_fields.chain(step.lines.iter().skip(1)) {
        if let Some(target) = marker_value(continuation, PLAN_TARGET_LABELS) {
            has_target = true;
            invalid_target |= !is_concrete_target(target);
            markdown_targets_only &= is_markdown_target(target);
        }
        if let Some(verify) = marker_value(continuation, &["verify", "verification"]) {
            has_verification = true;
            has_regular_verification |= !is_optional_markdown_verification(verify);
            if verification_error.is_none() {
                verification_error = validate_concrete_verification(verify).err();
            }
        }
    }

    if !has_target || invalid_target {
        return Some("must name a concrete file, symbol, or behavior target".to_string());
    }
    if !has_verification {
        return Some("must include a `verify:` or `verification:` marker".to_string());
    }
    if let Some(error) = verification_error {
        return Some(match error {
            VerificationValidationError::NotConcrete => {
                "verification marker must include a concrete command or check".to_string()
            }
            VerificationValidationError::InvalidItem { ordinal } => {
                format!("verification item {ordinal} must be a concrete command or check")
            }
        });
    }
    if !markdown_targets_only && !has_regular_verification {
        return Some(
            "non-Markdown targets require a concrete command or observable check beyond skipped Markdown lint"
                .to_string(),
        );
    }
    None
}

fn find_open_decisions(content: &str) -> Vec<String> {
    content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            (lower.contains("next open decision") || lower.contains("open question"))
                && ![
                    "none",
                    "no open",
                    "no remaining",
                    "no further",
                    "resolved",
                    "closed",
                    "n/a",
                    "not applicable",
                ]
                .iter()
                .any(|needle| lower.contains(needle))
        })
        .map(ToString::to_string)
        .collect()
}

pub fn validate_plan_content(content: &str) -> PlanValidationReport {
    let stripped = strip_embedded_tracker(content);
    let mut report = PlanValidationReport {
        placeholder_tokens: find_placeholder_tokens(&stripped),
        open_decisions: find_open_decisions(&stripped),
        ..PlanValidationReport::default()
    };

    let summary_body = section_body_for_aliases(&stripped, SUMMARY_SECTION_ALIASES)
        .or_else(|| labeled_body_for_aliases(&stripped, SUMMARY_SECTION_ALIASES));
    let implementation_section_body = section_body_for_aliases(&stripped, IMPLEMENTATION_SECTION_ALIASES);
    let implementation_labeled_body = labeled_body_for_aliases(&stripped, IMPLEMENTATION_SECTION_ALIASES);
    let implementation_blocks = if let Some(body) = implementation_section_body.as_deref() {
        collect_implementation_step_blocks(body, false)
    } else if implementation_labeled_body.is_some() {
        collect_implementation_step_blocks(implementation_labeled_body.as_deref().unwrap_or_default(), false)
    } else {
        // Older compact plans omit a Steps heading and put the numbered list
        // between labeled Summary/Validation/Assumptions lines. Keep that
        // compatibility, but stop collecting when the next labeled section
        // begins so validation bullets cannot masquerade as step details.
        collect_implementation_step_blocks(&stripped, true)
    };
    let validation_body = section_body_for_aliases(&stripped, VALIDATION_SECTION_ALIASES)
        .or_else(|| labeled_body_for_aliases(&stripped, VALIDATION_SECTION_ALIASES));
    let assumptions_body = section_body_for_aliases(&stripped, ASSUMPTIONS_SECTION_ALIASES)
        .or_else(|| labeled_body_for_aliases(&stripped, ASSUMPTIONS_SECTION_ALIASES));

    for (section, body) in [
        ("Summary", summary_body.as_ref()),
        ("Implementation Steps", (!implementation_blocks.is_empty()).then_some(&stripped)),
        ("Test Cases and Validation", validation_body.as_ref()),
        ("Assumptions and Defaults", assumptions_body.as_ref()),
    ] {
        if body.is_none() {
            report.missing_sections.push(section.to_string());
        }
    }

    if let Some(body) = summary_body.as_deref() {
        report.summary_present = !meaningful_section_lines(body).is_empty();
    }
    if !report.summary_present && !report.missing_sections.iter().any(|s| s == "Summary") {
        report.missing_sections.push("Summary".to_string());
    }

    report.implementation_step_count = implementation_blocks.len();
    report.scope_review_step_count = implementation_blocks
        .iter()
        .filter(|step| {
            step.lines
                .first()
                .map(|line| step_action_segments(line))
                .and_then(|segments| segments.first().cloned())
                .is_some_and(|action| is_scope_review_action(&action))
        })
        .count();
    report.content_verification_step_count = report.implementation_step_count - report.scope_review_step_count;
    report.invalid_implementation_steps = implementation_blocks
        .iter()
        .filter_map(|step| {
            implementation_step_shape_error(step, validation_body.as_deref())
                .map(|reason| format!("step {}: {reason}", step.number))
        })
        .collect();
    if report.implementation_step_count == 0 && !report.missing_sections.iter().any(|s| s == "Implementation Steps") {
        report.missing_sections.push("Implementation Steps".to_string());
    }

    if let Some(body) = validation_body.as_deref() {
        let lines = meaningful_section_lines(body);
        report.validation_item_count = lines
            .iter()
            .filter(|line| is_numbered_line(line) || line.starts_with("- "))
            .count();
        if report.validation_item_count == 0 {
            report.validation_item_count = lines.len();
        }
    }
    if report.validation_item_count == 0 && !report.missing_sections.iter().any(|s| s == "Test Cases and Validation") {
        report.missing_sections.push("Test Cases and Validation".to_string());
    }

    if let Some(body) = assumptions_body.as_deref() {
        let lines = meaningful_section_lines(body);
        report.assumption_count = lines
            .iter()
            .filter(|line| is_numbered_line(line) || line.starts_with("- "))
            .count();
        if report.assumption_count == 0 {
            report.assumption_count = lines.len();
        }
    }
    if report.assumption_count == 0 && !report.missing_sections.iter().any(|s| s == "Assumptions and Defaults") {
        report.missing_sections.push("Assumptions and Defaults".to_string());
    }

    report
}
