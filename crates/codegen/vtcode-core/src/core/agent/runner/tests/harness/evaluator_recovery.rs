use super::*;

#[tokio::test]
async fn evaluator_length_recovery_retries_only_the_tool_free_response_once() {
    for truncate_retry in [false, true] {
        let temp = TempDir::new().unwrap();
        let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "evaluator-length")).await;
        runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
        let mut truncated = text_response("{\"verdict\":\"pass\",\"summary\":\"unfinished");
        truncated.finish_reason = FinishReason::Length;
        let mut provider = RoleQueuedProvider::new();
        provider
            .planner(json_response(planner_response_json("pwd")))
            .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update","index":1,"status":"completed"})))
            .build(text_response("The task is complete."))
            .evaluator(truncated.clone())
            .evaluator(if truncate_retry {
                truncated
            } else {
                json_response(evaluator_response_json("pass", "Checked", 0))
            });
        let observed = provider.clone();
        runner.provider_client = Box::new(provider);
        let result = Box::pin(runner.execute_task(&task("Evaluator length recovery", "exec-task"), &[]))
            .await
            .expect("a cut-off evaluator reply must not abort the run");
        assert_eq!(result.outcome.is_success(), !truncate_retry, "{:?}", result.outcome);
        let requests = observed.recorded_requests();
        let evaluator_requests: Vec<_> = requests
            .iter()
            .filter(|r| harness_role_of(r) == HarnessRole::Evaluator)
            .collect();
        assert_eq!(evaluator_requests.len(), 2);
        assert_eq!(requests.iter().filter(|r| harness_role_of(r) == HarnessRole::Build).count(), 2);
        // The retry doubles the budget: reasoning tokens share it.
        let budgets: Vec<_> = evaluator_requests.iter().map(|request| request.max_tokens).collect();
        assert_eq!(budgets, vec![Some(4096), Some(8192)]);
        for request in &evaluator_requests {
            assert!(request.tools.as_ref().is_some_and(|tools| tools.is_empty()));
            assert_eq!(request.output_format, Some(json!({"type":"json_object"})));
        }
        assert!(
            evaluator_requests[1]
                .messages
                .last()
                .unwrap()
                .content
                .as_text()
                .contains("concise, complete JSON")
        );
    }
}

/// What a reasoning model returns when thinking uses the whole output limit.
fn reasoning_only_cut_off() -> LLMResponse {
    LLMResponse {
        content: None,
        reasoning: Some("Weighing the contract again".into()),
        finish_reason: FinishReason::Length,
        ..Default::default()
    }
}

/// The run ended without approval, and says so everywhere a caller looks.
fn assert_closed_without_verdict(temp: &TempDir, result: &TaskResults, cause: &str) {
    let TaskOutcome::Failed { reason, .. } = &result.outcome else {
        panic!("a missing verdict must not count as approval: {:?}", result.outcome);
    };
    assert!(reason.contains("Not approved: the evaluator gave no verdict"), "{reason}");
    assert!(reason.contains(cause), "the reason names the cause: {reason}");
    let events = harness_events(result);
    assert!(!events.contains(&HarnessEventKind::EvaluationPassed));
    assert_eq!(
        events
            .iter()
            .filter(|event| **event == HarnessEventKind::EvaluationStarted)
            .count(),
        events
            .iter()
            .filter(|event| **event == HarnessEventKind::EvaluationFailed)
            .count(),
        "every evaluation that starts also ends"
    );
    let evaluation =
        fs::read_to_string(temp.path().join(".vtcode/tasks/current_evaluation.md")).expect("evaluation file");
    assert!(evaluation.contains("## Verdict\nnone"), "{evaluation}");
    assert!(evaluation.contains("- [PASS] pwd"), "the passed check stays on record: {evaluation}");
    assert_eq!(harness_paths(result, HarnessEventKind::BlockedHandoffWritten).len(), 2);
}

#[tokio::test]
async fn cut_off_evaluator_after_a_revision_ends_the_run_unapproved_with_its_work_on_record() {
    let temp = TempDir::new().unwrap();
    let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "evaluator-cut-off")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
    let mut provider = RoleQueuedProvider::new();
    provider
        .planner(json_response(planner_response_json("pwd")))
        .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update","index":1,"status":"completed"})))
        .build(text_response("The task is complete."))
        .evaluator(json_response(evaluator_response_json("fail", "No focused tests were added.", 1)))
        .replanner(text_response("Revision 1: task is complete."))
        .evaluator(reasoning_only_cut_off())
        .evaluator(reasoning_only_cut_off());
    let observed = provider.clone();
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Evaluator cut off", "exec-task"), &[]))
        .await
        .expect("a cut-off evaluator reply must not abort the run");

    assert_closed_without_verdict(&temp, &result, "output limits 4096, 8192");
    let evaluation = fs::read_to_string(temp.path().join(".vtcode/tasks/current_evaluation.md")).unwrap();
    assert!(!evaluation.contains("No focused tests were added."), "the earlier verdict is stale: {evaluation}");
    let roles: Vec<_> = observed.recorded_requests().iter().map(harness_role_of).collect();
    assert_eq!(roles.iter().filter(|role| **role == HarnessRole::Evaluator).count(), 3);
    assert_eq!(
        roles.last(),
        Some(&HarnessRole::Evaluator),
        "without feedback there is nothing for another builder round to fix"
    );
}

/// Thinking shares the output limit, so a route that can take the larger limit gets it at once,
/// thinks only as hard as configured, and thinks as little as it can when that was too much.
#[tokio::test]
async fn structured_replies_leave_room_for_thinking_and_cut_it_on_the_retry() {
    use crate::config::types::ReasoningEffortLevel::{High, Low, None as Off};

    struct Route {
        configured: crate::config::types::ReasoningEffortLevel,
        efforts: &'static [&'static str],
        can_disable: bool,
        pinned: Option<u32>,
        sent_efforts: [Option<crate::config::types::ReasoningEffortLevel>; 2],
    }
    let reasoning = Route {
        configured: High,
        efforts: &["low", "high"],
        can_disable: true,
        pinned: None,
        sent_efforts: [Some(High), Some(Off)],
    };
    for route in [
        Route {
            can_disable: false,
            sent_efforts: [Some(High), Some(Low)],
            ..reasoning
        },
        // `none` is the unset default, so like build turns it leaves thinking to the provider.
        Route {
            configured: Off,
            sent_efforts: [None, Some(Off)],
            ..reasoning
        },
        // A custom route that states a limit but no reasoning controls: the observed benchmark run.
        Route {
            efforts: &[],
            can_disable: false,
            pinned: Some(262_144),
            sent_efforts: [None, None],
            ..reasoning
        },
        reasoning,
    ] {
        let temp = TempDir::new().unwrap();
        let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "structured-effort")).await;
        runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
        runner.reasoning_effort = Some(route.configured);
        let mut provider = RoleQueuedProvider::new();
        provider.reasoning_efforts = route.efforts;
        provider.can_disable_reasoning = route.can_disable;
        provider.pinned_max_tokens = route.pinned;
        provider
            .planner(reasoning_only_cut_off())
            .planner(json_response(planner_response_json("pwd")))
            .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update","index":1,"status":"completed"})))
            .build(text_response("The task is complete."))
            .evaluator(reasoning_only_cut_off())
            .evaluator(json_response(evaluator_response_json("pass", "Checked", 0)));
        let observed = provider.clone();
        runner.provider_client = Box::new(provider);

        let result = Box::pin(runner.execute_task(&task("Structured effort", "exec-task"), &[]))
            .await
            .unwrap();

        assert_eq!(result.outcome, TaskOutcome::Success);
        for role in [HarnessRole::Planner, HarnessRole::Evaluator] {
            let sent: Vec<_> = observed
                .recorded_requests()
                .iter()
                .filter(|request| harness_role_of(request) == role)
                .map(|request| (request.max_tokens, request.reasoning_effort))
                .collect();
            assert_eq!(sent, route.sent_efforts.map(|effort| (Some(8192), effort)), "{role:?}");
        }
    }
}

#[tokio::test]
async fn skeptic_panel_recovers_a_cut_off_reply_and_never_approves_without_every_verdict() {
    for recovers in [true, false] {
        let temp = TempDir::new().unwrap();
        let mut config = VTCodeConfig::default();
        config.agent.harness.skeptic_panel.enabled = true;
        config.agent.harness.skeptic_panel.models = vec!["skeptic-a".into(), "skeptic-b".into()];
        let mut runner = Box::pin(make_runner(&temp, config, "panel-cut-off")).await;
        runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
        let mut provider = RoleQueuedProvider::new();
        provider
            .planner(json_response(planner_response_json("pwd")))
            .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update","index":1,"status":"completed"})))
            .build(text_response("The task is complete."))
            // The first panelist is cut off and retries; the second approves either way.
            .evaluator(reasoning_only_cut_off())
            .evaluator(if recovers {
                json_response(evaluator_response_json("pass", "Checked", 0))
            } else {
                reasoning_only_cut_off()
            })
            .evaluator(json_response(evaluator_response_json("pass", "Checked", 0)));
        runner.provider_client = Box::new(provider);

        let result = Box::pin(runner.execute_task(&task("Panel cut off", "exec-task"), &[]))
            .await
            .expect("a cut-off panel reply must not abort the run");

        if recovers {
            assert_eq!(result.outcome, TaskOutcome::Success);
        } else {
            assert_closed_without_verdict(&temp, &result, "output limits 4096, 8192");
        }
    }
}

/// A complete reply that breaks the reply format holds no verdict either. It ends the run the same
/// way as a cut-off, whichever part of the format it breaks.
#[tokio::test]
async fn malformed_evaluator_reply_ends_the_run_unapproved_with_its_work_on_record() {
    let secret = format!("sk-{}", "test1234567890abcdef");
    let mut quotes_a_secret = evaluator_response_json("pass", "Checked", 0);
    quotes_a_secret["high_severity_findings"] = json!(secret);
    let blank_note = json!([{"claim": " ", "scope": "s", "evidence": "e", "falsifier": "f"}]);
    for (reply, cause) in [
        (text_response("Looks good to me, approved."), "unreadable reply (finish reason Stop)"),
        (text_response(""), "empty model response"),
        (json_response(quotes_a_secret), "expected usize"),
        (
            json_response(evaluator_response_json_with_notes("pass", "Checked", 0, blank_note)),
            "generalization note claim must not be empty",
        ),
    ] {
        let temp = TempDir::new().unwrap();
        let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "evaluator-malformed")).await;
        runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
        let mut provider = RoleQueuedProvider::new();
        provider
            .planner(json_response(planner_response_json("pwd")))
            .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update","index":1,"status":"completed"})))
            .build(text_response("The task is complete."))
            .evaluator(reply);
        runner.provider_client = Box::new(provider);

        let result = Box::pin(runner.execute_task(&task("Evaluator malformed", "exec-task"), &[]))
            .await
            .expect("a malformed evaluator reply must not abort the run");

        assert_closed_without_verdict(&temp, &result, cause);
        let evaluation = fs::read_to_string(temp.path().join(".vtcode/tasks/current_evaluation.md")).unwrap();
        assert!(!evaluation.contains(&secret), "{evaluation}");
        assert!(!format!("{:?}", result.outcome).contains(&secret), "{:?}", result.outcome);
    }
}

/// An approval needs every panelist's verdict. A rejection stands without the missing ones, and its
/// feedback still starts a revision.
#[tokio::test]
async fn skeptic_panel_without_every_verdict_never_approves_but_keeps_a_rejection() {
    let unreadable = || text_response("Looks good to me, approved.");
    let approval = || json_response(evaluator_response_json("pass", "Checked", 0));
    let rejection = || json_response(evaluator_response_json("fail", "No focused tests were added.", 1));
    for (replies, unapproved_because) in [
        // The first panelist is cut off on both attempts.
        (vec![reasoning_only_cut_off(), reasoning_only_cut_off(), rejection()], None),
        (vec![unreadable(), approval()], Some("(skeptic-a: unreadable reply")),
        (vec![approval(), unreadable()], Some("(skeptic-b: unreadable reply")),
        (vec![unreadable(), unreadable()], Some("; skeptic-b: unreadable reply")),
        (vec![unreadable(), rejection()], None),
    ] {
        let temp = TempDir::new().unwrap();
        let mut config = VTCodeConfig::default();
        config.agent.harness.skeptic_panel.enabled = true;
        config.agent.harness.skeptic_panel.models = vec!["skeptic-a".into(), "skeptic-b".into()];
        let mut runner = Box::pin(make_runner(&temp, config, "panel-unreadable")).await;
        runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
        let first_round = replies.len();
        let mut provider = RoleQueuedProvider::new();
        provider
            .planner(json_response(planner_response_json("pwd")))
            .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update","index":1,"status":"completed"})))
            .build(text_response("The task is complete."));
        for reply in replies {
            provider.evaluator(reply);
        }
        provider
            // Only the round after a rejection reaches these.
            .replanner(text_response("Revision 1: task is complete."))
            .evaluator(approval())
            .evaluator(approval());
        let observed = provider.clone();
        runner.provider_client = Box::new(provider);

        let result = Box::pin(runner.execute_task(&task("Panel unreadable", "exec-task"), &[]))
            .await
            .expect("an unreadable panel reply must not abort the run");

        let evaluator_requests = observed
            .recorded_requests()
            .iter()
            .filter(|request| harness_role_of(request) == HarnessRole::Evaluator)
            .count();
        if let Some(cause) = unapproved_because {
            assert_closed_without_verdict(&temp, &result, cause);
            assert_eq!(evaluator_requests, first_round);
        } else {
            assert_eq!(result.outcome, TaskOutcome::Success);
            assert!(harness_events(&result).contains(&HarnessEventKind::RevisionStarted));
            assert_eq!(evaluator_requests, first_round + 2);
        }
    }
}

#[tokio::test]
async fn evaluator_notes_remain_evidence_and_replan_adds_only_executable_task_checks() {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::PlanBuildEvaluate;
    vt_cfg.automation.full_auto.max_turns = 8;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-evidence-bounded-replan")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    let mut provider = RoleQueuedProvider::new();
    provider
        .planner(json_response(planner_response_json("pwd")))
        .build(tool_call_response(
            tools::TASK_TRACKER,
            json!({
                "action": "update",
                "index": 1,
                "status": "completed",
            }),
        ))
        .build(text_response("The task is complete."))
        .evaluator(json_response(evaluator_response_json_with_notes(
            "fail",
            "The implementation needs one bounded follow-up.",
            1,
            json!([{
                "claim": "The changed code-search scope remains bounded",
                "scope": "Only code-search changes in this task",
                "evidence": "The focused code-search regression tests pass",
                "falsifier": "A regression test returns a result outside the requested scope",
            }]),
        )))
        .replanner(json_response(json!({
            "revised_feature_list": "# Features\n\n- [x] Preserve bounded code-search scope",
            "contract_addendum": "- Preserve the supplied scope.",
            "new_tracker_items": [{
                "description": "Verify the requested bounded search result",
                "outcome": "The task-specific check passes",
                "verify": ["pwd"],
            }],
            "preserved_scopes": ["Only code-search changes in this task"],
            "rationale": "Keep the observation task-scoped.",
        })))
        .build(tool_call_response(
            tools::TASK_TRACKER,
            json!({
                "action": "update",
                "index": 2,
                "status": "completed",
            }),
        ))
        .build(text_response("The falsifier is verified."))
        .build(text_response("The evidence-bounded follow-up is complete."))
        .build(text_response("All task-scoped verification is complete."))
        .evaluator(json_response(evaluator_response_json("pass", "Follow-up verified.", 0)));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Evidence-bounded replan", "exec-task"), &[]))
        .await
        .expect("task result");

    assert!(
        matches!(result.outcome, TaskOutcome::Success | TaskOutcome::StoppedNoAction),
        "unexpected replan outcome: {:?}",
        result.outcome
    );
    let replan_request = recorded
        .recorded_requests()
        .into_iter()
        .find(|request| harness_role_of(request) == HarnessRole::Replanner)
        .expect("replanner request");
    let replan_prompt = replan_request
        .messages
        .first()
        .map(|message| message.content.as_text().into_owned())
        .expect("replanner prompt");
    assert!(replan_prompt.contains("Only code-search changes in this task"));
    assert!(replan_prompt.contains("A regression test returns a result outside the requested scope"));
    assert!(replan_request.system_prompt.as_deref().is_some_and(|prompt| {
        prompt.contains("smallest claim the evidence supports")
            && prompt.contains("Preserve pre-existing workspace changes")
            && prompt.contains("Generalization notes are observations, not new acceptance criteria")
            && !prompt.contains("Every supplied falsifier must become a verification step")
            && !prompt.contains("arXiv")
    }));
    let tracker = fs::read_to_string(workspace.join(".vtcode/tasks/current_task.md")).expect("tracker file");
    assert!(tracker.contains("Verify the requested bounded search result"));
    assert!(!tracker.contains("Falsify task-scoped claim"));
    assert!(!tracker.contains("A regression test returns a result outside the requested scope"));

    let contract = fs::read_to_string(workspace.join(".vtcode/tasks/current_contract.md")).expect("contract file");
    assert!(contract.contains("Only code-search changes in this task"));
    assert!(contract.contains("Evidence: The focused code-search regression tests pass"));
    assert!(contract.contains("Falsifier: A regression test returns a result outside the requested scope"));
    assert!(contract.contains("these notes do not add acceptance criteria or executable tracker checks"));
}
