use super::*;

#[test]
fn idle_reply_is_answer_rejects_questions_and_stuck_reports() {
    for answer in [
        "Done \u{2014} said hi.",
        "Package name from Cargo.toml is `vtcode`.",
        // Quoted code and descriptions of behaviour are not the model's status.
        "`git status --short` shows `?? notes.txt`, which is untracked.",
        "The parser cannot handle nested quotes; `a?.b` returns `None`.",
        "`slugify` drops hyphens, so the caller can't tell `a-b` from `ab`.",
        "The UI needs no change, and the writer is never blocked by readers.",
    ] {
        assert!(idle_reply_is_answer(answer), "{answer:?}");
    }
    for not_answer in [
        "",
        "  \n ",
        "Which env var holds the DB password?",
        "I was unable to reach the server.",
        "I cannot proceed without credentials.",
        "The key is missing, so I can't continue.",
        "- Blocked: the registry is offline.",
        "Could not find the file.",
        "`foo` is unclear. Which one do you mean?",
        "An unbalanced ` mark hides nothing: which file?",
        "Still need to run the migration.",
        "Waiting for the build to finish.",
        "I'll start by reading src/main.rs.",
        "I\u{2019}m going to check the tests next.",
        "Let me look at the config first.",
    ] {
        assert!(!idle_reply_is_answer(not_answer), "{not_answer:?}");
    }
}

#[test]
fn review_reply_is_answer_accepts_findings_that_mention_open_points() {
    for answer in [
        "**Low** `src/lib.rs:6` merges words. The tests look consistent by inspection (tests not run, read-only review).",
        "1. The guard cannot reject `None`. Is that intended? I could not run the tests.",
        "The new branch returns \"permission denied\" to the owner.",
    ] {
        assert!(review_reply_is_answer(answer), "{answer:?}");
    }
    for not_answer in [
        "",
        "I'll read the changed files next.",
        "**Let me** check the diff.",
        "I couldn't read the diff.",
        "Unable to resolve the requested commit.",
        "Which commit should I review?",
    ] {
        assert!(!review_reply_is_answer(not_answer), "{not_answer:?}");
    }
}

use crate::llm::provider::{ContentPart, Message};

#[test]
fn handoff_classification_preserves_case_and_policy_precedence() {
    for text in [
        "Permission denied after wall-clock budget exhaustion.",
        "Access denied.",
        "Safety fuse reached.",
        "Tool-call safety fuse stopped verification.",
        "Policy block remains.",
        "Blocked by policy.",
        "Requires manual intervention.",
        "Missing credentials.",
        "Credentials are missing.",
        "Denied by policy.",
        "Denied by workspace tool policy.",
        "Denied by tool policy.",
        "Execution denied by policy.",
        "Blocked by tool policy.",
    ] {
        for variant in [text.to_string(), text.to_ascii_uppercase()] {
            assert!(tracker_final_text_is_policy_handoff(&variant), "policy: {variant}");
            assert!(tracker_final_text_is_safety_handoff(&variant), "safety: {variant}");
        }
    }
    for text in [
        "Verification is still pending after wall-clock budget exhaustion.",
        "Unverified assistant responses remain.",
        "Anti-blind checkpoint reached.",
        "Verification gate remains.",
    ] {
        let variant = text.to_ascii_uppercase();
        assert!(!tracker_final_text_is_policy_handoff(&variant), "policy: {variant}");
        assert!(tracker_final_text_is_safety_handoff(&variant), "safety: {variant}");
    }
    for text in [
        "",
        " \t\n\u{2003}",
        "TOOL LOOP BUDGET EXHAUSTED.",
        "REVIEWED TOOL POLICY.",
        "VERIFICATION PASSED.",
    ] {
        assert!(!tracker_final_text_is_policy_handoff(text), "policy: {text:?}");
        assert!(!tracker_final_text_is_safety_handoff(text), "safety: {text:?}");
    }
}

#[test]
fn policy_handoffs_are_distinct_from_pending_verification_recaps() {
    for text in [
        "Verification is still pending after the wall-clock budget was exhausted.",
        "Repeated unverified assistant responses reached the anti-blind verification gate.",
    ] {
        assert!(tracker_final_text_is_safety_handoff(text));
        assert!(!tracker_final_text_is_policy_handoff(text));
    }
    for text in [
        "Verification is still pending; permission denied.",
        "Tool loop budget exhausted; blocked by tool policy.",
        "Missing credentials for the verifier.",
        "Tool-call safety fuse stopped verification.",
    ] {
        assert!(tracker_final_text_is_policy_handoff(text));
        assert!(tracker_final_text_is_safety_handoff(text));
    }
}

#[test]
fn tracker_final_text_is_safety_handoff_vocabulary() {
    assert!(tracker_final_text_is_safety_handoff(
        "Permission denied for exec_command. Next step: retry after access is granted."
    ));
    assert!(tracker_final_text_is_safety_handoff(
        "I hit the tool-call safety fuse mid-verification; policy block."
    ));
    assert!(tracker_final_text_is_safety_handoff(
        "Blocked action: exec_command is denied by workspace tool policy."
    ));
    assert!(tracker_final_text_is_safety_handoff(
        "Turn blocked after repeated unverified assistant responses; verification is still pending."
    ));
    assert!(tracker_final_text_is_safety_handoff(
        "Anti-blind checkpoint remains; verification is still pending."
    ));
    assert!(!tracker_final_text_is_safety_handoff(
        "## Status\nBlocked by wall-clock budget. Next step: read design/diff.rs."
    ));
    assert!(!tracker_final_text_is_safety_handoff(
        "## Status\nBlocked by tool loop budget. Next step: patch the struct."
    ));
    assert!(!tracker_final_text_is_safety_handoff(
        "Tool loop budget exhausted; continuing next turn with remaining tracker steps."
    ));
    assert!(!tracker_final_text_is_safety_handoff(
        "Fix 1 partially applied, needs verification; next step is cargo check."
    ));
    // Bare tool-policy mention is not a handoff; explicit denial still is.
    assert!(!tracker_final_text_is_safety_handoff("Reviewed tool policy docs; next step is the tracker patch."));
    assert!(tracker_final_text_is_safety_handoff(
        "Blocked action: exec_command is denied by workspace tool policy."
    ));
    assert!(!tracker_final_text_is_safety_handoff("Implemented patch apply; verification passed."));
    assert!(!tracker_final_text_is_safety_handoff(""));
    // Policy denial wins even when a budget is also mentioned.
    assert!(tracker_final_text_is_safety_handoff(
        "Tool loop budget exhausted; denied by policy for exec_command."
    ));
    assert!(tracker_final_text_is_safety_handoff("Wall-clock budget hit, then permission denied for the write."));
}

#[test]
fn recoverable_status_recap_phrasing_covers_session_budget_recaps() {
    for phrase in [
        "blocked by the turn's preview budget",
        "wall-clock budget ran out",
        "hit the per-file read cap",
        "preview budget exhausted",
        "tool loop budget exhausted",
        "recovery fallback",
        "reached the safety cap",
        "wall-clock budget exhausted",
    ] {
        assert!(
            recoverable_status_recap_phrasing(&phrase.to_ascii_lowercase()),
            "must treat as recoverable: {phrase}"
        );
    }
    for phrase in [
        "permission denied for exec_command",
        "verification is still pending",
        "needs a user decision",
    ] {
        assert!(
            !recoverable_status_recap_phrasing(&phrase.to_ascii_lowercase()),
            "must not treat as recoverable budget phrasing: {phrase}"
        );
    }
}

#[test]
fn tracker_final_text_requires_user_input_vocabulary() {
    assert!(tracker_final_text_requires_user_input("Step 1 done. Which branch should I use for step 2?"));
    assert!(tracker_final_text_requires_user_input(
        "## Status\nPlease confirm whether to use the stable schema."
    ));
    assert!(tracker_final_text_requires_user_input("Can you confirm the migration path before I edit."));
    assert!(!tracker_final_text_requires_user_input(
        "## Status\nNext we need your workspace path in CONFIG; patching the struct now."
    ));
    assert!(!tracker_final_text_requires_user_input("Blocked by wall-clock budget. Next step: read helpers.rs."));
    assert!(!tracker_final_text_requires_user_input(""));
}

#[test]
fn negated_approval_statements_do_not_request_user_input() {
    for text in [
        "These changes do not require approval.",
        "These checks don't require permission.",
        "These checks don\u{2019}t need permission.",
        "No approval is required for step 2.",
    ] {
        assert!(!tracker_final_text_requires_user_input(text), "{text}");
    }
    for text in [
        "These changes require approval.",
        "Step 1 does not require approval. Step 2 and step 3 require approval.",
    ] {
        assert!(tracker_final_text_requires_user_input(text), "{text}");
    }
}

#[test]
fn test_completion_candidates() {
    assert!(check_completion_candidate("The task is complete"));
    assert!(check_completion_candidate("Revision 1: task is complete."));
    assert!(check_completion_candidate("I have successfully completed the task."));
    assert!(check_completion_candidate("Task done"));
    assert!(check_completion_candidate("All done"));

    // Negative cases
    assert!(!check_completion_candidate("I will have the task done soon"));
    assert!(!check_completion_candidate("Is the task done?"));
    assert!(!check_completion_candidate("random text"));
    assert!(!check_completion_candidate("The task is complete once verification finishes."));
    assert!(!check_completion_candidate("All done. Verification pending."));
    assert!(!check_completion_candidate("All done, but open questions remain."));
}

#[test]
fn subagent_markdown_contract_detected_as_complete() {
    let contract = "## Summary\n- Background subprocess launched; PID 86065.\n\n## Facts\n- Script started at 2026-04-25T08:39:10Z.\n\n## Touched Files\n- None\n\n## Verification\n- Process confirmed.\n\n## Open Questions\n- None";
    assert!(check_completion_candidate(contract));
}

#[test]
fn subagent_markdown_contract_with_crlf_detected_as_complete() {
    let contract = "## Summary\r\n- Done.\r\n\r\n## Facts\r\n- Fact 1.\r\n";
    assert!(check_completion_candidate(contract));
}

#[test]
fn subagent_markdown_contract_with_leading_whitespace_detected() {
    let contract = "\n\n## Summary\n- item\n\n## Facts\n- fact\n";
    assert!(check_completion_candidate(contract));
}

#[test]
fn document_with_only_summary_header_not_detected() {
    let doc = "## Summary\n- This is a doc without a Facts section.\n";
    assert!(!check_completion_candidate(doc));
}

#[test]
fn document_with_only_facts_header_not_detected() {
    let doc = "## Facts\n- Fact without summary.\n";
    assert!(!check_completion_candidate(doc));
}

#[test]
fn structured_contract_with_open_questions_is_not_complete() {
    let doc = "## Summary\n- Work applied.\n\n## Facts\n- Fact.\n\n## Verification\n- Process confirmed.\n\n## Open Questions\n- Need to rerun the end-to-end flow.";
    assert!(!check_completion_candidate(doc));
}

#[test]
fn structured_contract_with_unresolved_verification_is_not_complete() {
    let doc = "## Summary\n- Work applied.\n\n## Facts\n- Fact.\n\n## Verification\n- Verification pending.\n\n## Open Questions\n- None";
    assert!(!check_completion_candidate(doc));
}

#[test]
fn structured_contract_with_none_punctuation_is_complete() {
    let doc = "## Summary\n- Work applied.\n\n## Facts\n- Fact.\n\n## Verification\n- Process confirmed.\n\n## Open Questions\n- None.";
    assert!(check_completion_candidate(doc));
}

#[test]
fn response_loop_ignores_current_assistant_message() {
    let repeated_response = "The task is complete";
    let mut state = AgentSessionState::new(8, 128_000);
    state.messages_mut().push(Message::assistant(repeated_response.to_string()));
    let history = state.messages.clone();
    state.push_warning("Existing warning");
    state.consecutive_idle_turns = 3;

    assert!(!check_for_response_loop(repeated_response, &mut state));
    assert_eq!(state.warnings, ["Existing warning"]);
    assert_eq!(state.consecutive_idle_turns, 3);
    assert!(std::sync::Arc::ptr_eq(&history, &state.messages));
}

#[test]
fn response_loop_still_detects_prior_duplicate_assistant_message() {
    let repeated_response = "The task is complete";
    for prior_position in 0..2 {
        let mut state = AgentSessionState::new(8, 128_000);
        for position in 0..2 {
            let text = if position == prior_position {
                repeated_response
            } else {
                "A different earlier response"
            };
            state.messages_mut().push(Message::assistant(text.to_string()));
        }
        state.messages_mut().push(Message::assistant(repeated_response.to_string()));

        assert!(check_for_response_loop(repeated_response, &mut state), "prior position {prior_position}");
    }
}

#[test]
fn response_loop_equates_ascii_and_unicode_whitespace() {
    for response in [
        "The task is complete",
        " \tThe\r\ntask\u{000b}is\u{000c}complete  ",
        "\u{00a0}The\u{2003}task\u{2028}is\u{3000}complete\u{0085}",
    ] {
        let mut state = AgentSessionState::new(8, 128_000);
        state
            .messages_mut()
            .push(Message::assistant("The\ttask  is\ncomplete".to_string()));
        state.messages_mut().push(Message::assistant(response.to_string()));

        assert!(check_for_response_loop(response, &mut state), "response: {response:?}");
    }
}

#[test]
fn response_loop_equates_whitespace_only_responses() {
    let response = " \t\n\r\u{2003}\u{3000}";
    let mut state = AgentSessionState::new(8, 128_000);
    state.messages_mut().push(Message::assistant("\n \t".to_string()));
    state.messages_mut().push(Message::assistant(response.to_string()));

    assert!(check_for_response_loop(response, &mut state));
}

#[test]
fn response_loop_rejects_different_word_sequences_without_mutating_state() {
    for response in [
        "The task complete is",
        "the task is complete",
        "The task is complete.",
        "The task is",
        "The task is complete now",
        "Thetask is complete",
        "The\u{200b}task is complete",
    ] {
        let mut state = AgentSessionState::new(8, 128_000);
        state
            .messages_mut()
            .push(Message::assistant("The task is complete".to_string()));
        state.messages_mut().push(Message::assistant(response.to_string()));
        let history = state.messages.clone();
        state.push_warning("Existing warning");
        state.consecutive_idle_turns = 3;

        assert!(!check_for_response_loop(response, &mut state), "response: {response:?}");
        assert_eq!(state.warnings, ["Existing warning"]);
        assert_eq!(state.consecutive_idle_turns, 3);
        assert!(std::sync::Arc::ptr_eq(&history, &state.messages));
    }
}

#[test]
fn response_loop_ignores_duplicates_outside_prior_assistant_window() {
    let response = "The task is complete";
    let mut state = AgentSessionState::new(8, 128_000);
    for text in [
        response,
        "Second older response",
        "Most recent prior response",
        response,
    ] {
        state.messages_mut().push(Message::assistant(text.to_string()));
    }
    let history = state.messages.clone();

    assert!(!check_for_response_loop(response, &mut state));
    assert!(state.warnings.is_empty());
    assert_eq!(state.consecutive_idle_turns, 0);
    assert!(std::sync::Arc::ptr_eq(&history, &state.messages));
}

#[test]
fn response_loop_filters_interleaved_user_and_tool_messages_before_windowing() {
    let response = "The task is complete";
    for prior_response in [response, "An unrelated prior response"] {
        let mut state = AgentSessionState::new(8, 128_000);
        state.messages_mut().extend([
            Message::assistant(prior_response.to_string()),
            Message::user(response.to_string()),
            Message::tool_response("older-call".to_string(), response.to_string()),
            Message::assistant("Another prior response".to_string()),
            Message::user(response.to_string()),
            Message::tool_response("recent-call".to_string(), response.to_string()),
            Message::assistant(response.to_string()),
            Message::user(response.to_string()),
            Message::tool_response("latest-call".to_string(), response.to_string()),
        ]);

        assert_eq!(check_for_response_loop(response, &mut state), prior_response == response);
    }
}

#[test]
fn response_loop_preserves_ten_byte_cutoff() {
    for response in ["123456789", "éééé", "1234567890", "ééééé"] {
        let mut state = AgentSessionState::new(8, 128_000);
        state.messages_mut().push(Message::assistant(response.to_string()));
        state.messages_mut().push(Message::assistant(response.to_string()));

        let expected = matches!(response, "1234567890" | "ééééé");
        assert_eq!(check_for_response_loop(response, &mut state), expected, "response: {response:?}");
        assert_eq!(state.warnings.len(), usize::from(expected));
        assert_eq!(state.consecutive_idle_turns, usize::from(expected));
    }
}

#[test]
fn response_loop_preserves_multipart_text_concatenation() {
    for response in ["The task is complete", "The ta sk is complete"] {
        let mut state = AgentSessionState::new(8, 128_000);
        state.messages_mut().push(Message::assistant_with_parts(vec![
            ContentPart::Text { text: "The ta".to_string() },
            ContentPart::Text { text: "sk\tis complete".to_string() },
        ]));
        state.messages_mut().push(Message::assistant(response.to_string()));
        let history = state.messages.clone();

        assert_eq!(check_for_response_loop(response, &mut state), response == "The task is complete");
        assert!(std::sync::Arc::ptr_eq(&history, &state.messages));
    }
}

#[test]
fn response_loop_preserves_warning_and_saturating_idle_counter() {
    let response = "The task is complete";
    for initial_idle_turns in [3, usize::MAX] {
        let mut state = AgentSessionState::new(8, 128_000);
        state.messages_mut().push(Message::assistant(response.to_string()));
        state.messages_mut().push(Message::assistant(response.to_string()));
        let history = state.messages.clone();
        state.push_warning("Existing warning");
        state.consecutive_idle_turns = initial_idle_turns;

        assert!(check_for_response_loop(response, &mut state));
        assert_eq!(state.consecutive_idle_turns, if initial_idle_turns == 3 { 4 } else { usize::MAX });
        assert_eq!(
            state.warnings,
            [
                "Existing warning",
                "Repetitive assistant response detected. Breaking potential loop."
            ]
        );
        assert!(std::sync::Arc::ptr_eq(&history, &state.messages));
    }
}
