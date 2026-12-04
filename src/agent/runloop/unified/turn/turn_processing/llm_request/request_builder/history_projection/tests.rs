use super::*;
use serde_json::json;

fn verifier_messages(session_id: &str, launch: bool, output: &str, exit: Option<i64>) -> Vec<uni::Message> {
    let name = if launch { "exec_command" } else { "write_stdin" };
    let args = if launch {
        json!({"cmd":"cargo check --locked"})
    } else {
        json!({"action":"wait", "session_id":session_id})
    };
    let mut result = json!({"output":output, "lifecycle_state":if exit.is_some() {"exited"}else{"running"}});
    if let Some(exit) = exit {
        result["exit_code"] = exit.into();
    } else {
        result["next_wait_args"] = json!({"session_id":session_id,"action":"wait","wait_timeout_seconds":600});
        result["next_action_hint"] = "Use the exact returned wait arguments. ".repeat(30).into();
    }
    let mut messages = Vec::new();
    if launch {
        messages.push(uni::Message::system("Harness auto-verification: running the project verifier".into()));
    }
    messages.push(uni::Message::assistant_with_tools(
        String::new(),
        vec![uni::ToolCall::function(
            HARNESS_AUTO_VERIFY_CALL_ID.into(),
            name.into(),
            args.to_string(),
        )],
    ));
    messages.push(uni::Message::tool_response(HARNESS_AUTO_VERIFY_CALL_ID.into(), result.to_string()));
    messages
}

#[test]
fn verifier_wait_projection_retains_launch_latest_evidence_and_pairing_without_changing_history() {
    let mut history = verifier_messages("owned-a", true, "launch evidence", None);
    for tick in 0..120 {
        history.extend(verifier_messages(
            "owned-a",
            false,
            if tick == 37 { "distinct middle evidence" } else { "" },
            None,
        ));
    }
    history.extend(verifier_messages("owned-a", false, "terminal evidence", Some(0)));
    let original = history.clone();
    let mut projected = history.clone();
    project_runtime_history(&mut projected, false, false);
    assert_eq!(projected.len(), 5);
    assert!(projected[2].content.as_text().contains("launch evidence"));
    let result: serde_json::Value = serde_json::from_str(&projected[4].content.as_text()).unwrap();
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["output"], "terminal evidence");
    assert_eq!(result["harness_waits_omitted"], 120);
    assert!(
        result["prior_harness_wait_output"]
            .as_str()
            .unwrap()
            .contains("distinct middle evidence")
    );
    let normalized = vtcode_core::core::agent::state::normalize_history_for_request(&projected);
    assert!(!vtcode_core::core::agent::state::request_history_needs_normalization(&normalized));
    assert_eq!(history, original);
    let once = projected.clone();
    project_runtime_history(&mut projected, false, false);
    assert_eq!(projected, once, "projection must be idempotent");
    assert!(serde_json::to_vec(&projected).unwrap().len() * 20 < serde_json::to_vec(&history).unwrap().len());
}

#[test]
fn verifier_wait_projection_compacts_distinct_harness_call_ids() {
    let mut history = verifier_messages("owned-a", true, "launch", None);
    history.extend(verifier_messages("owned-a", false, "middle", None));
    history.extend(verifier_messages("owned-a", false, "finished", Some(0)));
    let mut sequence = 0;
    let mut current_id = String::new();
    for message in &mut history {
        if let Some(calls) = message.tool_calls.as_mut() {
            current_id = format!("harness-auto-verify-{sequence}");
            sequence += 1;
            calls[0].id = current_id.clone();
        } else if message.role == uni::MessageRole::Tool {
            message.tool_call_id = Some(current_id.clone());
        }
    }
    project_runtime_history(&mut history, false, false);
    assert_eq!(history.len(), 5);
    let terminal: serde_json::Value = serde_json::from_str(&history.last().unwrap().content.as_text()).unwrap();
    assert_eq!(terminal["exit_code"], 0);
    assert_eq!(terminal["output"], "finished");
    assert_eq!(terminal["prior_harness_wait_output"], "middle");
}

#[test]
fn verifier_wait_projection_preserves_exact_chunks_split_inside_tokens_and_lines() {
    let mut history = verifier_messages("owned-a", true, "launch prefix", None);
    for chunk in ["error: missing sym", "bol ", "", "foo\nline ", "two"] {
        history.extend(verifier_messages("owned-a", false, chunk, None));
    }
    history.extend(verifier_messages("owned-a", false, "\nterminal suffix", Some(1)));
    let original = history.clone();
    project_runtime_history(&mut history, false, false);
    let result: serde_json::Value = serde_json::from_str(&history.last().unwrap().content.as_text()).unwrap();
    assert_eq!(result["prior_harness_wait_output"], "error: missing symbol foo\nline two");
    assert_eq!(result["prior_harness_wait_output_truncated"], false);
    assert_eq!(result["output"], "\nterminal suffix");
    assert_eq!(result["exit_code"], 1);
    assert_eq!(result["harness_waits_omitted"], 5);
    assert!(original[4].content.as_text().contains("error: missing sym"));
    assert_eq!(history.len(), 5);
}

#[test]
fn verifier_wait_projection_bounds_unicode_output_and_preserves_nonzero_terminal_status() {
    let mut history = verifier_messages("owned-a", true, "launch", None);
    for _ in 0..20 {
        history.extend(verifier_messages("owned-a", false, &"界".repeat(3000), None));
    }
    history.extend(verifier_messages("owned-a", false, "last diagnostic line", None));
    history.extend(verifier_messages("owned-a", false, "checker failed", Some(7)));
    project_runtime_history(&mut history, false, false);
    let result: serde_json::Value = serde_json::from_str(&history.last().unwrap().content.as_text()).unwrap();
    assert_eq!(result["exit_code"], 7);
    assert_eq!(result["output"], "checker failed");
    let retained = result["prior_harness_wait_output"].as_str().unwrap();
    assert!(retained.len() <= VERIFIER_WAIT_OUTPUT_BYTES);
    assert!(retained.ends_with("last diagnostic line"));
    assert!(retained.contains('界'));
    assert_eq!(result["prior_harness_wait_output_truncated"], true);
}

#[test]
fn verifier_wait_projection_preserves_control_identity_and_rich_evidence_boundaries() {
    let mut boundaries = vec![
        vec![uni::Message::user("New scope".into())],
        vec![uni::Message::system(
            "Verification is still pending: new mutation generation".into(),
        )],
        verifier_messages("different-session", false, "other session", None),
        verifier_messages("owned-a", true, "new launch", None),
    ];
    for field in [
        "diagnosis",
        "spool_path",
        "reused_recent_result",
        "error",
        "cancelled",
        "unknown_evidence",
        "output_truncated",
    ] {
        let mut batch = verifier_messages("owned-a", false, "retain this evidence", None);
        let response = batch.last_mut().unwrap();
        let mut result: serde_json::Value = serde_json::from_str(&response.content.as_text()).unwrap();
        result[field] = if field == "output_truncated" {
            json!(true)
        } else {
            json!("preserve")
        };
        response.content = uni::MessageContent::Text(result.to_string());
        boundaries.push(batch);
    }
    let mut ordinary = verifier_messages("owned-a", false, "model-owned wait", None);
    ordinary[0].tool_calls.as_mut().unwrap()[0].id = "model-call".into();
    ordinary[1].tool_call_id = Some("model-call".into());
    boundaries.push(ordinary);
    for boundary in boundaries {
        let mut history = verifier_messages("owned-a", true, "launch", None);
        history.extend(verifier_messages("owned-a", false, "before", None));
        history.extend(boundary);
        history.extend(verifier_messages("owned-a", false, "terminal", Some(0)));
        let original = history.clone();
        project_runtime_history(&mut history, false, false);
        assert_eq!(history, original);
    }
}

#[test]
fn expired_controls_and_duplicate_handoffs_are_request_only() {
    let history = vec![
        uni::Message::system("Planning recovery: the proposed plan was rejected. Emit only a plan.".into()),
        uni::Message::system("Execution handoff is active. old approved plan".into()),
        uni::Message::system("Tool follow-up failed. Tools disabled; respond with text.".into()),
        uni::Message::user("Implement the approved plan now.".into()),
        uni::Message::system("Execution handoff is active. current approved plan".into()),
        uni::Message::system("Keep sandbox and permission checks.".into()),
    ];
    let mut projected = history.clone();
    project_runtime_history(&mut projected, false, true);
    assert_eq!(projected.len(), 3);
    assert_eq!(projected[1].content.as_text(), "Execution handoff is active. current approved plan");
    assert_eq!(history.len(), 6);
    assert!(history[0].content.as_text().contains("proposed plan was rejected"));
}

#[test]
fn active_restrictions_and_user_text_are_preserved() {
    let history = vec![
        uni::Message::user("Planning recovery: the proposed plan was rejected.".into()),
        uni::Message::system("Planning recovery: the proposed plan was rejected. Repair it.".into()),
        uni::Message::system("Tool follow-up failed. Tools disabled; respond with text.".into()),
    ];
    let mut projected = history.clone();
    project_runtime_history(&mut projected, true, false);
    assert_eq!(projected, history);
}

fn project_for_route(history: &[uni::Message], turn_scoped: bool, planning_active: bool) -> Vec<uni::Message> {
    let mut projected = history.to_vec();
    scope_turn_restrictions(&mut projected, turn_scoped);
    project_runtime_history(&mut projected, planning_active, false);
    projected
}

#[test]
fn turn_scoped_routes_expire_restrictions_without_editing_the_sent_prefix() {
    let mut history = vec![
        uni::Message::user("first question".into()),
        uni::Message::system("Tool follow-up failed. Tools disabled; respond with text.".into()),
        uni::Message::assistant("answer from context".into()),
    ];
    let first_request = project_for_route(&history, true, false);
    assert_eq!(first_request[1].clear_at, Some(uni::MessageClearAt::NextUserMessage));
    assert_eq!(history[1].clear_at, None, "canonical history stays untouched");

    history.push(uni::Message::user("second question".into()));
    let second_request = project_for_route(&history, true, false);
    assert_eq!(second_request[..first_request.len()], first_request[..]);
    assert_eq!(second_request.len(), 4);

    // Routes without native expiry still drop the expired restriction.
    let legacy_request = project_for_route(&history, false, false);
    assert_eq!(legacy_request.len(), 3);
    assert!(legacy_request.iter().all(|message| message.clear_at.is_none()));
}

#[test]
fn turn_scoped_routes_still_drop_a_rejected_plan_directive_after_planning_ends() {
    let history = vec![
        uni::Message::user("plan this".into()),
        uni::Message::system("Planning recovery: the proposed plan was rejected. Repair it.".into()),
        uni::Message::system("Keep sandbox and permission checks.".into()),
    ];
    assert_eq!(project_for_route(&history, true, true).len(), 3);
    let after_planning = project_for_route(&history, true, false);
    assert_eq!(after_planning.len(), 2);
    assert!(!after_planning[1].content.as_text().contains("proposed plan was rejected"));
    assert_eq!(after_planning[1].clear_at, None, "only restrictions are scoped");
}

#[test]
fn duplicate_observations_keep_earliest_full_state_and_all_call_pairs() {
    let mut history = vec![];
    for (id, completed) in [("first", 0), ("second", 1), ("third", 1)] {
        history.push(uni::Message::assistant_with_tools(
            String::new(),
            vec![uni::ToolCall::function(
                id.into(),
                "task_tracker".into(),
                json!({"action":"list"}).to_string(),
            )],
        ));
        history.push(uni::Message::tool_response(
            id.into(),
            json!({"status":"ok", "checklist":{
                "completed":completed, "items":[{"index":1,"status":if completed==1 {"completed"}else{"pending"}}]
            }})
            .to_string(),
        ));
    }
    let mut projected = history.clone();
    project_runtime_history(&mut projected, false, false);
    assert_eq!(projected.len(), 6);
    assert!(projected[1].content.as_text().contains("pending"));
    assert!(projected[3].content.as_text().contains("completed"));
    assert!(projected[5].content.as_text().contains("Repeated tracker observation omitted"));
    assert!(!history[5].content.as_text().contains("omitted"));
    for (old, new) in history.iter().zip(&projected) {
        assert_eq!(old.tool_call_id, new.tool_call_id);
        assert_eq!(old.tool_calls, new.tool_calls);
    }
}

fn tracker_list_history(states: &[&str]) -> Vec<uni::Message> {
    states
        .iter()
        .enumerate()
        .flat_map(|(index, state)| {
            let id = format!("list-{index}");
            [
                uni::Message::assistant_with_tools(
                    String::new(),
                    vec![uni::ToolCall::function(
                        id.clone(),
                        "task_tracker".into(),
                        json!({"action":"list"}).to_string(),
                    )],
                ),
                uni::Message::tool_response(
                    id,
                    json!({"status":"ok", "checklist":{"items":[{"index":1,"status":state}]}}).to_string(),
                ),
            ]
        })
        .collect()
}

#[test]
fn tracker_dedup_keeps_a_state_that_returns_after_a_change() {
    let mut projected = tracker_list_history(&["pending", "completed", "pending"]);
    project_runtime_history(&mut projected, false, false);
    for (position, state) in [(1, "pending"), (3, "completed"), (5, "pending")] {
        let text = projected[position].content.as_text();
        assert!(text.contains(state) && !text.contains("omitted"), "{position}: {text}");
    }
}

#[test]
fn tracker_dedup_never_rewrites_a_result_already_sent() {
    let mut before = tracker_list_history(&["pending", "completed"]);
    project_runtime_history(&mut before, false, false);
    let mut after = tracker_list_history(&["pending", "completed", "completed"]);
    project_runtime_history(&mut after, false, false);
    assert_eq!(after[..before.len()], before[..], "earlier projected messages must stay byte-identical");
    assert!(after[5].content.as_text().contains("Repeated tracker observation omitted"));
}

/// Builds one request view the way the request builder does: turn-scoped
/// restrictions are marked first, then the sealed prefix is reused and only
/// the appended tail is projected.
fn send(
    sealed: &mut crate::agent::runloop::unified::state::SealedRequestPrefix,
    history: &[uni::Message],
    planning_active: bool,
    approved_execution: bool,
) -> Vec<uni::Message> {
    let mut canonical = history.to_vec();
    scope_turn_restrictions(&mut canonical, true);
    sealed.project(
        canonical,
        |tail, sealed_canonical| project_unsealed_tail(tail, sealed_canonical, planning_active, approved_execution),
        |view| retire_expired_controls(view, planning_active, true),
    )
}

#[test]
fn verifier_waits_the_model_saw_replay_verbatim_and_later_waits_still_compact() {
    let mut sealed = crate::agent::runloop::unified::state::SealedRequestPrefix::default();
    let mut history = verifier_messages("owned-a", true, "launch", None);
    history.extend(verifier_messages("owned-a", false, "first wait", None));
    let first = send(&mut sealed, &history, false, false);
    assert_eq!(first.len(), 5, "two batches are below the compaction threshold");

    for (output, exit) in [("second", None), ("third", None), ("fourth", None), ("done", Some(0))] {
        history.extend(verifier_messages("owned-a", false, output, exit));
    }
    let second = send(&mut sealed, &history, false, false);
    assert_eq!(second[..first.len()], first[..], "sent batches must stay byte-identical");
    // The unsent run (second..done) compacts its middle batches into the last.
    assert_eq!(second.len(), first.len() + 4);
    let terminal: serde_json::Value = serde_json::from_str(&second.last().unwrap().content.as_text()).unwrap();
    assert_eq!(terminal["harness_waits_omitted"], 2);
    assert_eq!(terminal["prior_harness_wait_output"], "thirdfourth");
    assert!(second[first.len() + 1].content.as_text().contains("second"));
}

#[test]
fn sent_handoff_copies_stay_while_an_unsent_burst_collapses() {
    let mut sealed = crate::agent::runloop::unified::state::SealedRequestPrefix::default();
    let mut history = vec![
        uni::Message::user("Implement the approved plan now.".into()),
        uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} first plan")),
    ];
    let first = send(&mut sealed, &history, false, true);
    assert_eq!(first.len(), 2);

    history.push(uni::Message::assistant("done with the first plan".into()));
    history.push(uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} second plan draft")));
    history.push(uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} second plan")));
    let second = send(&mut sealed, &history, false, true);
    assert_eq!(second[..first.len()], first[..]);
    let handoffs: Vec<_> = second
        .iter()
        .map(|message| message.content.as_text())
        .filter(|text| text.starts_with(EXECUTION_HANDOFF_PREFIX))
        .collect();
    assert_eq!(handoffs.len(), 2, "{handoffs:?}");
    assert!(handoffs[1].ends_with("second plan"));
}

#[test]
fn leaving_execution_needs_exactly_one_end_notice_per_handoff() {
    let mut history = vec![uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} plan"))];
    assert!(!needs_execution_handoff_end_notice(&history, false, true), "execution still active");
    assert!(needs_execution_handoff_end_notice(&history, false, false));
    assert!(needs_execution_handoff_end_notice(&history, true, true), "planning resumed");

    history.push(uni::Message::system(EXECUTION_HANDOFF_ENDED_NOTICE.into()));
    assert!(!needs_execution_handoff_end_notice(&history, false, false));

    history.push(uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} next plan")));
    assert!(needs_execution_handoff_end_notice(&history, false, false));
    assert!(!needs_execution_handoff_end_notice(&[], false, false));
}

#[test]
fn ended_handoffs_and_the_end_notice_survive_projection_after_execution() {
    let mut sealed = crate::agent::runloop::unified::state::SealedRequestPrefix::default();
    let mut history = vec![
        uni::Message::user("Implement the approved plan now.".into()),
        uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} plan")),
    ];
    let first = send(&mut sealed, &history, false, true);
    history.push(uni::Message::assistant("implemented".into()));
    history.push(uni::Message::system(EXECUTION_HANDOFF_ENDED_NOTICE.into()));
    history.push(uni::Message::user("next question".into()));
    let second = send(&mut sealed, &history, false, false);
    assert_eq!(second[..first.len()], first[..]);
    assert_eq!(second.len(), 5);
    assert!(
        !crate::agent::runloop::unified::turn::turn_loop_helpers::is_turn_scoped_tool_restriction(
            EXECUTION_HANDOFF_ENDED_NOTICE
        ),
        "the end notice must never expire as a restriction"
    );
}

#[test]
fn every_projection_keeps_each_sent_request_as_a_prefix_of_the_next() {
    let mut sealed = crate::agent::runloop::unified::state::SealedRequestPrefix::default();
    let mut history = vec![uni::Message::user("start".into())];
    let mut previous = send(&mut sealed, &history, false, true);
    // The verifier run grows across requests (a full re-projection would
    // compact batches already sent), then a second handoff, a repeated
    // tracker list, and an expiring restriction follow.
    let mut steps: Vec<Vec<uni::Message>> = vec![
        tracker_list_history(&["pending"]),
        vec![uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} plan"))],
        verifier_messages("owned-a", true, "launch", None),
        verifier_messages("owned-a", false, "wait one", None),
        verifier_messages("owned-a", false, "wait two", None),
        verifier_messages("owned-a", false, "wait three", None),
        verifier_messages("owned-a", false, "finished", Some(0)),
        tracker_list_history(&["pending"]),
        vec![uni::Message::system(format!("{EXECUTION_HANDOFF_PREFIX} revised plan"))],
        vec![uni::Message::system(
            "Tool follow-up failed. Tools disabled; respond with text.".into(),
        )],
        vec![uni::Message::user("follow-up".into())],
        tracker_list_history(&["completed"]),
    ];
    // Distinct tracker call ids per step keep tool pairing unambiguous.
    for (step, messages) in steps.iter_mut().enumerate() {
        for message in messages.iter_mut() {
            if let Some(calls) = message.tool_calls.as_mut()
                && calls[0].id.starts_with("list-")
            {
                calls[0].id = format!("list-step-{step}");
            } else if message.tool_call_id.as_deref().is_some_and(|id| id.starts_with("list-")) {
                message.tool_call_id = Some(format!("list-step-{step}"));
            }
        }
    }
    for messages in steps {
        history.extend(messages);
        let request = send(&mut sealed, &history, false, true);
        assert_eq!(request[..previous.len()], previous[..], "a sent message changed after {history:#?}");
        previous = request;
    }
}

#[test]
fn compaction_resets_the_seal_and_projects_the_new_history_in_full() {
    let mut sealed = crate::agent::runloop::unified::state::SealedRequestPrefix::default();
    let mut history = verifier_messages("owned-a", true, "launch", None);
    history.extend(verifier_messages("owned-a", false, "one", None));
    send(&mut sealed, &history, false, false);
    // A compacted history starts with a summary instead of the old prefix.
    let mut compacted = vec![uni::Message::user("[summary of earlier work]".into())];
    compacted.extend(verifier_messages("owned-a", true, "relaunch", None));
    for output in ["a", "b", "c"] {
        compacted.extend(verifier_messages("owned-a", false, output, None));
    }
    let mut expected = compacted.clone();
    project_runtime_history(&mut expected, false, false);
    let request = send(&mut sealed, &compacted, false, false);
    let mut scoped_expected = expected;
    scope_turn_restrictions(&mut scoped_expected, true);
    assert_eq!(request, scoped_expected);
}

#[test]
fn routes_without_native_expiry_drop_a_persisted_turn_scoped_restriction_after_the_user_boundary() {
    let restriction =
        uni::Message::turn_scoped_system("Planning recovery: research is closed. Do not emit tool calls.".into());
    let mut on_native_route = vec![restriction.clone(), uni::Message::user("next".into())];
    retire_expired_controls(&mut on_native_route, true, true);
    assert_eq!(on_native_route.len(), 2, "the provider expires it on a turn-scoped route");

    let mut after_route_switch = vec![restriction.clone(), uni::Message::user("next".into())];
    retire_expired_controls(&mut after_route_switch, true, false);
    assert_eq!(after_route_switch, [uni::Message::user("next".into())]);

    let mut still_current = vec![uni::Message::user("next".into()), restriction];
    retire_expired_controls(&mut still_current, true, false);
    assert_eq!(still_current.len(), 2, "a restriction after the latest user message still applies");
}
