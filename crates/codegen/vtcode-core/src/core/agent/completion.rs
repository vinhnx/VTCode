use crate::core::agent::session::AgentSessionState;
use crate::llm::provider::MessageRole;

/// Successful tracker mutations establish adoption within the caller's current
/// request history. Listing, rejected calls, and unrelated tool results do not.
pub fn tracker_was_adopted(history: &[crate::llm::provider::Message]) -> bool {
    let mut pending_tracker_calls = std::collections::HashMap::new();
    for message in history {
        if message.role == MessageRole::Assistant {
            // Call IDs can be reused between batches; never match an unanswered
            // tracker request to a later batch's result.
            pending_tracker_calls.clear();
            for call in message.tool_calls.iter().flatten() {
                let Some(function) = call
                    .function
                    .as_ref()
                    .filter(|function| function.name == crate::config::constants::tools::TASK_TRACKER)
                else {
                    continue;
                };
                let Ok(args) = function.parsed_arguments() else {
                    continue;
                };
                if matches!(args.get("action").and_then(serde_json::Value::as_str), Some("create" | "update" | "add")) {
                    pending_tracker_calls.insert(call.id.as_str(), args);
                }
            }
        } else if message.role == MessageRole::Tool
            && let Some(args) = message.tool_call_id.as_deref().and_then(|id| pending_tracker_calls.remove(id))
            && let Ok(output) = serde_json::from_str::<serde_json::Value>(message.content.as_text().as_ref())
            && tracker_adoption_succeeded(crate::config::constants::tools::TASK_TRACKER, &args, &output)
        {
            return true;
        }
    }
    false
}

/// Observe adoption before tool output or conversation history is compacted.
pub(crate) fn tracker_adoption_succeeded(
    tool_name: &str,
    args: &serde_json::Value,
    output: &serde_json::Value,
) -> bool {
    use serde_json::Value;
    tool_name == crate::config::constants::tools::TASK_TRACKER
        && output.get("error").is_none()
        && output.get("success").and_then(Value::as_bool) != Some(false)
        && output.get("blocked").and_then(Value::as_bool) != Some(true)
        && output.get("not_executed").and_then(Value::as_bool) != Some(true)
        && matches!(
            (args.get("action").and_then(Value::as_str), output.get("status").and_then(Value::as_str)),
            (Some("create"), Some("created" | "replaced" | "unchanged"))
                | (Some("update"), Some("updated" | "unchanged"))
                | (Some("add"), Some("added"))
        )
}

/// True when assistant text is a genuine safety/permission handoff that must
/// not be auto-continued, even if `task_tracker` still has incomplete steps.
///
/// Shared by the binary outer-loop Completed queue and AgentRunner status
/// continuation so both surfaces use the same vocabulary. Safety/policy
/// denials are evaluated first so a recap that mentions both a budget and a
/// policy denial still counts as a handoff. Pure budget/recovery recaps are
/// not handoffs (outer/in-turn recoverable classifiers treat those as continue).
pub fn tracker_final_text_is_safety_handoff(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    tracker_final_text_is_policy_handoff_lowercase(&lower)
        || lower.contains("verification is still pending")
        || lower.contains("unverified assistant responses")
        || lower.contains("anti-blind")
        || lower.contains("verification gate")
}

/// Permission, policy, safety, and credential handoffs remain terminal even
/// when a pending-verification block can recover with fresh execution budget.
/// Verification wording is handled separately by the turn's recovery gate.
pub fn tracker_final_text_is_policy_handoff(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    tracker_final_text_is_policy_handoff_lowercase(&lower)
}

fn tracker_final_text_is_policy_handoff_lowercase(lower: &str) -> bool {
    if lower.trim().is_empty() {
        return false;
    }
    // True handoffs win even when the text also mentions a budget.
    if lower.contains("permission denied")
        || lower.contains("access denied")
        || lower.contains("safety fuse")
        || lower.contains("tool-call safety fuse")
        || lower.contains("policy block")
        || lower.contains("blocked by policy")
        || lower.contains("requires manual intervention")
        || lower.contains("missing credentials")
        || lower.contains("credentials are missing")
        || lower.contains("denied by policy")
        || lower.contains("denied by workspace tool policy")
        || lower.contains("denied by tool policy")
        || lower.contains("execution denied by policy")
        || lower.contains("blocked by tool policy")
    {
        return true;
    }
    // Pure budget/recovery recaps ("blocked by wall-clock budget", "tool
    // loop budget exhausted", …) are not user handoffs.
    false
}

/// Shared recoverable status-recap vocabulary for tracker continuation.
///
/// Used by the binary in-turn override and outer blocked-reason classifier
/// tests so session/production budget phrases cannot drift between surfaces.
/// Lowercase input expected.
pub fn recoverable_status_recap_phrasing(lower: &str) -> bool {
    lower.contains("preview budget")
        || lower.contains("tool preview budget")
        || lower.contains("wall clock")
        || lower.contains("wall-clock")
        || lower.contains("safety cap")
        || lower.contains("recovery fallback")
        || lower.contains("recovery could not confirm")
        || lower.contains("recovery exhausted")
        || lower.contains("recovery was exhausted")
        || lower.contains("tool loop")
        || lower.contains("tool follow-up")
        || lower.contains("read cap")
        || lower.contains("max tool")
        || lower.contains("budget exhausted")
        || lower.contains("budget ran out")
}

/// True when final assistant text asks the user for a decision/confirmation.
///
/// Shared by outer tracker auto-queue and in-turn continuation so Completed
/// turns that end with a genuine question are not auto-continued past the ask.
pub fn tracker_final_text_requires_user_input(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.ends_with('?') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    const STRONG: &[&str] = &[
        "please provide",
        "please confirm",
        "please approve",
        "need your approval",
        "need your permission",
        "need your decision",
        "need you to choose",
        "need you to confirm",
        "waiting for your",
        "awaiting your",
        "your choice",
        "your decision",
        "need approval",
        "requires approval",
        "require approval",
        "approval is required",
        "need permission",
        "requires permission",
        "require permission",
        "permission is required",
        "grant permission",
        "authorize this",
        "need a decision",
        "need clarification",
        "waiting for input",
        "awaiting input",
        "waiting on you",
        "how should i proceed",
        "what should i do",
        "what would you like",
        "how would you like",
        "do you want me to",
    ];
    const CLAUSE_START: &[&str] = &["could you ", "can you ", "shall i ", "should i "];
    if STRONG.iter().any(|phrase| states_phrase(&lower, phrase)) {
        return true;
    }
    CLAUSE_START
        .iter()
        .any(|p| lower.trim_start().starts_with(p) || lower.contains(&format!("\n{p}")))
}

/// Whether `text` contains `phrase` without a negation directly before it, so
/// "does not require approval" is not read as a request for approval.
fn states_phrase(text: &str, phrase: &str) -> bool {
    text.match_indices(phrase).any(|(start, _)| {
        let previous = text[..start].split_whitespace().next_back().unwrap_or_default();
        !matches!(previous, "no" | "not" | "never") && !previous.ends_with("n't") && !previous.ends_with("n\u{2019}t")
    })
}

/// Phrases that mean the reply itself reports unfinished work.
const UNRESOLVED_PHRASES: &[&str] = &[
    "still need to",
    "remaining step",
    "remaining work",
    "verification pending",
    "verification still pending",
    "tests not run",
    "haven't run",
    "have not run",
    "blocked on",
    "open questions remain",
    "question remains",
    "todo:",
    "not complete yet",
    "once verification",
    "after verification",
];

/// Returns `true` when a reply says work is still open: an unresolved phrase
/// or a structured contract with open questions or pending verification.
fn reply_reports_unresolved_work(response_text: &str) -> bool {
    let response_lower = response_text.to_lowercase();
    UNRESOLVED_PHRASES.iter().any(|phrase| response_lower.contains(phrase))
        || structured_contract_has_unresolved_sections(response_text)
}

/// First-person reports that the model is stuck.
const STUCK_REPLY_PHRASES: &[&str] = &[
    "i cannot ",
    "i can't ",
    "i could not",
    "i couldn't",
    "i was unable to",
    "i am unable to",
    "i'm unable to",
    "i need",
    "i am blocked",
    "i'm blocked",
];

/// The same report without a subject. Only a sentence that opens this way is
/// about the model: "the parser cannot ..." describes the code.
const STUCK_REPLY_OPENERS: &[&str] = &[
    "unable to",
    "cannot ",
    "can't ",
    "could not",
    "couldn't",
    "waiting for",
    "blocked",
];

/// Phrases that mark a tool-free reply as a preamble announcing work it has
/// not done yet ("I'll start by reading main.rs."), not a finished answer.
const INTENT_REPLY_PHRASES: &[&str] = &[
    "i'll ",
    "i will ",
    "let me ",
    "let's ",
    "i'm going to",
    "i am going to",
    "next, i",
    "next i ",
];

/// The reply's own words, lowercased: quoted code (`a?.b`, `?? file`) says
/// nothing about the model's status. Unbalanced backticks hide nothing.
fn reply_prose(response_text: &str) -> String {
    // Fold typographic apostrophes so "I\u{2019}ll" matches "i'll", and drop
    // emphasis marks so "**Let me** check" matches "let me ".
    let lower = response_text.to_lowercase().replace('\u{2019}', "'").replace('*', "");
    if !lower.matches('`').count().is_multiple_of(2) {
        return lower;
    }
    // A placeholder keeps the words around a removed span apart.
    lower.split('`').step_by(2).collect::<Vec<_>>().join("_")
}

/// Sentences without leading list or emphasis marks.
fn reply_sentences(prose: &str) -> impl Iterator<Item = &str> {
    prose
        .split_inclusive(['.', '!', '?', ';', '\n'])
        .map(|sentence| sentence.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_'))
        .filter(|sentence| !sentence.trim().is_empty())
}

fn contains_any_phrase(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        text.match_indices(phrase)
            .any(|(start, _)| !text[..start].ends_with(char::is_alphanumeric))
    })
}

/// Whether the sentence reports that the model is stuck or only announces work.
fn sentence_defers_answer(sentence: &str) -> bool {
    STUCK_REPLY_OPENERS.iter().any(|opener| sentence.starts_with(opener))
        || contains_any_phrase(sentence, STUCK_REPLY_PHRASES)
        || contains_any_phrase(sentence, INTENT_REPLY_PHRASES)
}

/// Whether an idle tool-free reply may be assessed as the run's final answer
/// although it carries no completion phrase. Conservative on purpose: a
/// question, unresolved work, a stuck report, a preamble announcing work, or a
/// safety/policy handoff keeps the reply out, so the run ends
/// `stopped_no_action` as before instead of reporting success.
pub(crate) fn idle_reply_is_answer(response_text: &str) -> bool {
    let prose = reply_prose(response_text);
    !response_text.trim().is_empty()
        && !prose.contains('?')
        && !reply_reports_unresolved_work(response_text)
        && !tracker_final_text_is_safety_handoff(response_text)
        && !reply_sentences(&prose).any(sentence_defers_answer)
}

/// Whether a tool-free reply is the result of a read-only review.
///
/// A review leaves nothing to finish, and its findings rightly mention unrun
/// tests, denied access, and open questions. Only the opening tells findings
/// from a reply that asks, announces work, or could not start.
pub(crate) fn review_reply_is_answer(response_text: &str) -> bool {
    let prose = reply_prose(response_text);
    reply_sentences(&prose)
        .next()
        .is_some_and(|opening| !opening.trim_end().ends_with('?') && !sentence_defers_answer(opening))
}

/// Checks if the agent's response is a candidate for completion handling.
pub(crate) fn check_completion_candidate(response_text: &str) -> bool {
    // High-confidence terminal markers that strongly indicate intent to stop.
    const COMPLETION_SENTENCES: &[&str] = &[
        "the task is complete",
        "task is complete",
        "task has been completed",
        "i have successfully completed the task",
        "work is finished",
        "operation successful",
        "i am done",
        "no more actions needed",
        "successfully accomplished",
        "task is now complete",
        "everything is finished",
        "i've finished the task",
        "all requested changes have been applied",
        "i have finished all the work",
    ];

    // Lower-confidence markers that need to be at the core of the message.
    const SOFT_INDICATORS: &[&str] = &[
        "task completed",
        "task done",
        "all done",
        "finished.",
        "complete.",
        "done.",
    ];

    let response_lower = response_text.to_lowercase();

    if reply_reports_unresolved_work(response_text) {
        return false;
    }

    // Strategy 1: Explicit terminal sentences
    if COMPLETION_SENTENCES.iter().any(|&s| response_lower.contains(s)) {
        return true;
    }

    // Strategy 2: Soft indicators that appear at the very end or are the entire message
    let trimmed = response_lower.trim();
    for &indicator in SOFT_INDICATORS {
        if trimmed.ends_with(indicator) || trimmed == indicator {
            // Heuristic: Ensure it's not "I will soon have the task completed"
            // Check if preceded by future-tense markers within the same sentence
            let sentences: Vec<_> = trimmed.split(['.', '!', '?']).collect();
            if let Some(last_sentence) = sentences.last() {
                let ls = last_sentence.trim();
                if ls.contains(indicator)
                    && !ls.contains("will")
                    && !ls.contains("going to")
                    && !ls.contains("about to")
                    && !ls.contains("once")
                    && !ls.contains("after")
                {
                    return true;
                }
            }
        }
    }

    // Strategy 3: Structured subagent markdown contract output.
    // When the model produces the canonical "## Summary / ## Facts / ..." contract, it has
    // finished its task even without an explicit done phrase.  Detect this by checking that
    // the response opens with a "## Summary" heading (after stripping leading whitespace) and
    // also contains a "## Facts" section.  Headers are matched line-by-line after trimming so
    // CRLF, extra spaces, and capitalisation variations are handled uniformly.
    {
        let mut has_summary_header = false;
        let mut has_facts_header = false;
        for line in response_text.lines() {
            let line_lower = line.trim().to_lowercase();
            if line_lower == "## summary" || line_lower == "# summary" {
                has_summary_header = true;
            }
            if line_lower == "## facts" || line_lower == "# facts" {
                has_facts_header = true;
            }
            if has_summary_header && has_facts_header {
                return true;
            }
        }
    }

    false
}

fn structured_contract_has_unresolved_sections(response_text: &str) -> bool {
    let mut in_open_questions = false;
    let mut in_verification = false;

    for line in response_text.lines() {
        let line_lower = line.trim().to_lowercase();
        if line_lower.starts_with('#') {
            in_open_questions = line_lower == "## open questions" || line_lower == "# open questions";
            in_verification = line_lower == "## verification" || line_lower == "# verification";
            continue;
        }

        if line_lower.is_empty() {
            continue;
        }

        if in_open_questions && !section_entry_is_none(&line_lower) {
            return true;
        }

        if in_verification && section_entry_is_unresolved(&line_lower) {
            return true;
        }
    }

    false
}

fn section_entry_is_none(line: &str) -> bool {
    let normalized = normalized_section_entry(line).trim_end_matches('.');
    matches!(normalized, "none" | "n/a")
}

fn section_entry_is_unresolved(line: &str) -> bool {
    let normalized = normalized_section_entry(line);
    normalized.contains("pending")
        || normalized.contains("not run")
        || normalized.contains("failed")
        || normalized.contains("blocked")
}

fn normalized_section_entry(line: &str) -> &str {
    line.trim_start_matches(['-', '*']).trim()
}

/// Check for repetitive text in assistant responses to catch non-tool-calling loops.
/// Returns true if a loop is detected.
/// Returns `true` when `response_text` repeats one of the two assistant
/// replies before the latest one. Detection only; see
/// [`check_for_response_loop`] for the recorded side effects.
pub(crate) fn is_repeated_response(response_text: &str, session_state: &AgentSessionState) -> bool {
    if response_text.len() < 10 {
        return false;
    }

    // Compare word sequences, ignoring whitespace differences.
    session_state
        .messages
        .iter()
        .rev()
        .filter(|m| m.role == MessageRole::Assistant)
        .skip(1)
        .take(2)
        .any(|m| {
            let previous_text = m.content.as_text();
            previous_text.split_whitespace().eq(response_text.split_whitespace())
        })
}

pub(crate) fn check_for_response_loop(response_text: &str, session_state: &mut AgentSessionState) -> bool {
    if is_repeated_response(response_text, session_state) {
        let warning = "Repetitive assistant response detected. Breaking potential loop.".to_string();
        session_state.push_warning(warning);
        session_state.consecutive_idle_turns = session_state.consecutive_idle_turns.saturating_add(1);
        return true;
    }

    false
}

#[cfg(test)]
mod tests;
