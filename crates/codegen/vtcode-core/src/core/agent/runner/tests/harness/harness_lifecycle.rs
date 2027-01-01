use super::*;

#[tokio::test]
async fn plan_build_evaluate_exec_creates_spec_and_evaluation_artifacts() {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::PlanBuildEvaluate;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-plan-build-evaluate")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        json_response(planner_response_json("pwd")),
        tool_call_response(
            tools::TASK_TRACKER,
            json!({
                "action": "update",
                "index": 1,
                "status": "completed",
            }),
        ),
        text_response("The task is complete."),
        json_response(evaluator_response_json("pass", "Evaluator accepted the implementation.", 0)),
    ]));

    let result = Box::pin(runner.execute_task(&task("Planner + evaluator", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(workspace.join(".vtcode/tasks/current_spec.md").exists(), "planner should write current_spec.md");
    assert!(
        workspace.join(".vtcode/tasks/current_contract.md").exists(),
        "planner should write current_contract.md"
    );
    assert!(
        workspace.join(".vtcode/tasks/current_evaluation.md").exists(),
        "evaluator should write current_evaluation.md"
    );
    let tracker = fs::read_to_string(workspace.join(".vtcode/tasks/current_task.md")).expect("tracker file");
    assert!(tracker.contains("outcome: The requested change is implemented and tracked."));
    assert!(tracker.contains("verify: pwd"));

    let contract = fs::read_to_string(workspace.join(".vtcode/tasks/current_contract.md")).expect("contract file");
    assert!(contract.contains("Execution Contract"));
    assert!(contract.contains("Verify with `pwd`"));

    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::PlanningStarted));
    assert!(events.contains(&HarnessEventKind::PlanningCompleted));
    assert!(events.contains(&HarnessEventKind::EvaluationStarted));
    assert!(events.contains(&HarnessEventKind::EvaluationPassed));
}
#[tokio::test]
async fn default_full_auto_exec_uses_plan_build_evaluate_harness() {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);

    let vt_cfg = VTCodeConfig::default();
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-default-plan-build-evaluate")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        json_response(planner_response_json("pwd")),
        tool_call_response(
            tools::TASK_TRACKER,
            json!({
                "action": "update",
                "index": 1,
                "status": "completed",
            }),
        ),
        text_response("The task is complete."),
        json_response(evaluator_response_json("pass", "Evaluator accepted the implementation.", 0)),
    ]));

    let result = Box::pin(runner.execute_task(&task("Default planner + evaluator", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(
        workspace.join(".vtcode/tasks/current_spec.md").exists(),
        "default full-auto should write current_spec.md"
    );
    assert!(
        workspace.join(".vtcode/tasks/current_contract.md").exists(),
        "default full-auto should write current_contract.md"
    );
    assert!(
        workspace.join(".vtcode/tasks/current_evaluation.md").exists(),
        "default full-auto should write current_evaluation.md"
    );

    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::PlanningStarted));
    assert!(events.contains(&HarnessEventKind::PlanningCompleted));
    assert!(events.contains(&HarnessEventKind::EvaluationStarted));
    assert!(events.contains(&HarnessEventKind::EvaluationPassed));
}
#[tokio::test]
async fn evaluator_failure_forces_revision_before_success() {
    let temp = TempDir::new().expect("tempdir");

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::PlanBuildEvaluate;
    vt_cfg.automation.full_auto.max_turns = 4;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-evaluator-revision")).await;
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
        .evaluator(json_response(evaluator_response_json("fail", "A high-severity issue remains.", 1)))
        .replanner(text_response("Revision 1: task is complete."))
        .evaluator(json_response(evaluator_response_json("pass", "All issues have been addressed.", 0)));
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Evaluator revision", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::EvaluationFailed));
    assert!(events.contains(&HarnessEventKind::RevisionStarted));
    assert!(events.contains(&HarnessEventKind::EvaluationPassed));
}
#[tokio::test]
async fn failed_evaluator_request_finalizes_the_canonical_session_and_restores_runner_state() {
    let temp = TempDir::new().unwrap();
    let session_id = "thread-evaluator-error";
    let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), session_id)).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    let (steering_sender, steering_receiver) = tokio::sync::mpsc::unbounded_channel();
    *runner.steering_receiver.lock() = Some(steering_receiver);
    let observed_events = Arc::new(Mutex::new(Vec::new()));
    let observer = Arc::clone(&observed_events);
    runner.set_event_handler(move |event| observer.lock().push(event.clone()));
    let responses = vec![
        json_response(planner_response_json("pwd")),
        tool_call_response(tools::TASK_TRACKER, json!({"action":"update", "index":1, "status":"completed"})),
        text_response("The task is complete."),
    ];
    // Nothing is queued for the evaluator, so its request fails.
    runner.provider_client = Box::new(QueuedProvider::new(responses));

    let error = Box::pin(runner.execute_task(&task("Evaluator error", "exec-task"), &[]))
        .await
        .unwrap_err();
    let expected = "evaluator request failed";
    assert!(format!("{error:#}").contains(expected), "{error:#}");
    assert!(runner.steering_receiver.lock().is_some());
    assert!(!steering_sender.is_closed());
    assert!(runner.tool_registry.harness_context_snapshot().task_id.is_none());
    let events = observed_events.lock();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, ThreadEvent::TurnFailed(_)))
            .count(),
        1
    );
    let completions: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ThreadCompleted(event) => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(completions.len(), 1);
    assert_eq!(completions[0].subtype, vtcode_exec_events::ThreadCompletionSubtype::ErrorDuringExecution);
    assert!(completions[0].stop_reason.as_deref().unwrap().contains(expected));
    drop(events);
    let session = workspace_root(&temp).join(".vtcode/sessions").join(session_id);
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(session.join("manifest.json")).unwrap()).unwrap();
    assert_ne!(manifest["status"], "active");
    assert_eq!(manifest["in_turn"], false);
    let persisted = fs::read_to_string(session.join("events.jsonl")).unwrap();
    let events: Vec<serde_json::Value> = persisted.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(events.iter().filter(|entry| entry["event"]["type"] == "turn.failed").count(), 1);
    assert_eq!(
        events
            .iter()
            .filter(|entry| entry["event"]["type"] == "thread.completed")
            .count(),
        1
    );
}
#[tokio::test]
async fn evaluator_request_includes_verification_results() {
    let temp = TempDir::new().expect("tempdir");

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::PlanBuildEvaluate;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-evaluator-verification")).await;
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
        .evaluator(json_response(evaluator_response_json("pass", "Verification evidence looks good.", 0)));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Evaluator verification evidence", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);

    let requests = recorded.recorded_requests();
    let evaluator_request = requests.last().expect("evaluator request");
    assert_eq!(
        evaluator_request.output_format,
        Some(json!({ "type": "json_object" })),
        "evaluator requests must enable provider JSON mode"
    );
    let evaluator_prompt = evaluator_request
        .messages
        .first()
        .map(|message| message.content.as_text().into_owned())
        .expect("evaluator prompt");
    assert!(evaluator_prompt.contains("Current contract:"));
    assert!(evaluator_prompt.contains("Verification results:"));
    assert!(evaluator_prompt.contains("[PASS] pwd (exit 0)"));
    assert!(evaluator_prompt.contains("contract_fidelity"));
    assert!(evaluator_prompt.contains("Execution evidence (recent bounded tool records)"));
    assert!(evaluator_prompt.contains("Tool call: task_tracker"));
    assert!(!evaluator_prompt.contains("new acceptance criteria"));
    assert!(evaluator_request.system_prompt.as_deref().is_some_and(|prompt| {
        prompt.contains("smallest claim the evidence supports")
            && prompt.contains("falsifier")
            && prompt.contains("generalization_notes")
            && prompt
                .contains("high_severity_findings must be a non-negative integer count (0 when none), never an array")
            && prompt.contains("integer values from 1 through 5")
            && !prompt.contains("arXiv")
    }));
    let evaluator_system = evaluator_request.system_prompt.as_deref().expect("evaluator system prompt");
    assert!(evaluator_system.contains("only for unmet requirements already established by the user's request"));
    assert!(evaluator_system.contains("Identify the requirement and its missing observable check"));
    assert!(evaluator_system.contains("Optional improvements and out-of-scope observations belong in residual_risks"));
    assert!(evaluator_system.contains("must not independently cause failure"));
    assert!(!evaluator_system.contains("discover new acceptance criteria"));

    let planner_request = requests
        .iter()
        .find(|request| harness_role_of(request) == HarnessRole::Planner)
        .expect("planner request");
    let planner_system = planner_request.system_prompt.as_deref().expect("planner system prompt");
    assert_eq!(planner_system.matches("JSON only").count(), 1);
    assert!(
        planner_system.contains("All mandatory checks must be satisfiable together after implementation and cleanup")
    );
    let planner_prompt = planner_request
        .messages
        .first()
        .map(|message| message.content.as_text().into_owned())
        .expect("planner prompt");
    assert!(!planner_prompt.contains("JSON only"));

    for request in [planner_request, evaluator_request] {
        let system = request.system_prompt.as_deref().unwrap();
        assert!(system.contains("Preserve pre-existing workspace changes"));
        assert!(system.contains("do not require an empty git status unless the user explicitly requests a clean tree"));
        assert!(system.contains("a dirty status alone proves neither regression nor preservation"));
        assert!(system.contains("build artifacts); report side effects accurately"));
        assert!(system.contains("report the conflict before implementation"));
        assert!(system.contains("Generalization notes are observations, not new acceptance criteria"));
    }
}
#[cfg(unix)]
#[tokio::test]
async fn smoke_lifecycle_preserves_dirty_user_file_and_verifies_after_cleanup() {
    let temp = TempDir::new().unwrap();
    let workspace = workspace_root(&temp);
    assert!(
        std::process::Command::new("git")
            .arg("init")
            .current_dir(&workspace)
            .output()
            .unwrap()
            .status
            .success()
    );
    fs::write(workspace.join("user-notes.txt"), "original\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "user-notes.txt"])
            .current_dir(&workspace)
            .output()
            .unwrap()
            .status
            .success()
    );
    let user_edit = "pre-existing user edit, preserve exactly\n";
    fs::write(workspace.join("user-notes.txt"), user_edit).unwrap();
    fs::write(workspace.join("expected.txt"), b"smoke literal\n").unwrap();
    fs::create_dir(workspace.join("target")).unwrap();
    let final_check = "test ! -e target/smoke.txt && test ! -L target/smoke.txt";
    let mut config = VTCodeConfig::default();
    config.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::PlanBuildEvaluate;
    config.agent.harness.inspection.mode = vtcode_config::core::agent::InspectionMode::Off;
    // This fixture explicitly authorizes its cleanup command; production
    // command-policy defaults remain unchanged.
    config.commands.deny_glob.retain(|pattern| pattern != "rm *");
    config.commands.deny_list.retain(|command| command != "rm");
    config.commands.allow_glob.push("rm target/smoke.txt".into());
    config.commands.allow_list.extend(["cmp".into(), "test".into()]);
    config.automation.full_auto.max_turns = 12;
    let mut runner = Box::pin(make_runner(&temp, config, "dirty-smoke-lifecycle")).await;
    runner
        .enable_full_auto(&[tools::EXEC_COMMAND.into(), tools::TASK_TRACKER.into()])
        .await;
    let mut provider = RoleQueuedProvider::new();
    provider
        .planner(json_response(planner_response_json(final_check)))
        .build(tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"git status --porcelain"})))
        .build(tool_call_response(
            tools::EXEC_COMMAND,
            json!({"cmd":"printf 'smoke literal\\n' > target/smoke.txt"}),
        ))
        .build(tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"cmp expected.txt target/smoke.txt"})))
        .build(tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rm target/smoke.txt"})))
        .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update","index":1,"status":"completed"})))
        .build(text_response("The task is complete."))
        .evaluator(json_response(evaluator_response_json("pass", "Final absence verified; user edit preserved.", 0)));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);
    let result = Box::pin(runner.execute_task(
        &task("Create, compare, and remove smoke file; preserve existing user edits", "dirty-smoke"),
        &[],
    ))
    .await
    .unwrap();
    assert_eq!(result.outcome, TaskOutcome::Success, "warnings: {:?}", result.warnings);
    assert!(!runner.tool_registry.completion_verification_pending());
    assert_eq!(fs::read_to_string(workspace.join("user-notes.txt")).unwrap(), user_edit);
    assert_eq!(fs::read(workspace.join("expected.txt")).unwrap(), b"smoke literal\n");
    assert!(fs::symlink_metadata(workspace.join("target/smoke.txt")).is_err());
    let command_exits: Vec<_> = result
        .thread_events
        .iter()
        .filter_map(|event| {
            if let ThreadEvent::ItemCompleted(event) = event
                && let ThreadItemDetails::ToolOutput(output) = &event.item.details
            {
                output.exit_code
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        command_exits,
        vec![0, 0, 0, 0],
        "status, creation, exact comparison, and removal must actually pass"
    );
    let requests = recorded.recorded_requests();
    let evaluator = requests
        .iter()
        .find(|request| harness_role_of(request) == HarnessRole::Evaluator)
        .unwrap();
    let prompt = evaluator.messages[0].content.as_text();
    assert!(prompt.contains("user-notes.txt"));
    assert!(prompt.contains(&format!("[PASS] {final_check} (exit 0)")));
    assert!(
        evaluator
            .system_prompt
            .as_deref()
            .unwrap()
            .contains("against the pre-task baseline")
    );
}

#[tokio::test]
async fn planner_failure_falls_back_instead_of_aborting_the_run() {
    // A reasoning model can exhaust the planner's output budget twice (or
    // return unparseable JSON). Every planner field already has a fallback,
    // so the run must continue rather than fail before the first build turn.
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);

    let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "thread-planner-fallback")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    let truncated = LLMResponse {
        content: Some("{\"spec_markdown\": \"# Spec".to_string()),
        model: "gpt-5-codex".to_string(),
        finish_reason: FinishReason::Length,
        ..Default::default()
    };
    let mut provider = RoleQueuedProvider::new();
    provider
        .planner(truncated.clone())
        .planner(truncated)
        .build(tool_call_response(
            tools::TASK_TRACKER,
            json!({ "action": "update", "index": 1, "status": "completed" }),
        ))
        .build(text_response("The task is complete."));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Planner fallback", "exec-task"), &[]))
        .await
        .expect("planner failure must not abort the run");

    assert_eq!(result.outcome, TaskOutcome::Success);
    let planner_calls = recorded
        .recorded_requests()
        .iter()
        .filter(|request| harness_role_of(request) == HarnessRole::Planner)
        .count();
    assert_eq!(planner_calls, 2, "planner retries once on truncation, then falls back");
    assert!(workspace.join(".vtcode/tasks/current_spec.md").exists(), "fallback spec is written");
    assert!(workspace.join(".vtcode/tasks/current_task.md").exists(), "fallback tracker is seeded");

    let completed = result
        .thread_events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ItemCompleted(ItemCompletedEvent { item }) => match &item.details {
                ThreadItemDetails::Harness(harness) if harness.event == HarnessEventKind::PlanningCompleted => {
                    harness.message.clone()
                }
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(completed.len(), 1);
    assert!(
        completed[0].contains("planner unavailable") && completed[0].contains("cut off on every attempt"),
        "the fallback reason keeps the full error chain: {}",
        completed[0]
    );
}

#[tokio::test]
async fn truncated_planner_retry_gets_a_larger_output_budget() {
    // Reasoning models count thinking against `max_completion_tokens`: the
    // live Meta planner hit `Length` twice at the same 4096 budget. The retry
    // doubles the budget so the JSON itself can fit.
    let temp = TempDir::new().expect("tempdir");
    let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "thread-planner-retry-budget")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    let mut provider = RoleQueuedProvider::new();
    provider
        .planner(LLMResponse {
            content: Some("{\"spec_markdown\": \"# Spec".to_string()),
            model: "gpt-5-codex".to_string(),
            finish_reason: FinishReason::Length,
            ..Default::default()
        })
        .planner(json_response(planner_response_json("pwd")))
        .build(tool_call_response(
            tools::TASK_TRACKER,
            json!({ "action": "update", "index": 1, "status": "completed" }),
        ))
        .build(text_response("The task is complete."));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Planner retry budget", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    let planner_budgets: Vec<Option<u32>> = recorded
        .recorded_requests()
        .iter()
        .filter(|request| harness_role_of(request) == HarnessRole::Planner)
        .map(|request| request.max_tokens)
        .collect();
    assert_eq!(planner_budgets, vec![Some(4096), Some(8192)]);
    assert!(
        recorded
            .recorded_requests()
            .iter()
            .filter(|request| harness_role_of(request) == HarnessRole::Planner)
            .all(|request| request.reasoning_effort.is_none()),
        "routes without configurable reasoning effort never receive one"
    );
}

/// Runs one edit and the given checks, then returns the evaluator's prompt.
async fn evaluator_prompt_after(session: &str, steps: Vec<LLMResponse>) -> String {
    evaluator_prompts_after(session, steps).await.1
}

/// System and user prompts of the evaluator request that follows `steps`.
async fn evaluator_prompts_after(session: &str, steps: Vec<LLMResponse>) -> (String, String) {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::PlanBuildEvaluate;
    let mut runner = Box::pin(make_runner(&temp, cfg, session)).await;
    runner
        .enable_full_auto(&[
            tools::TASK_TRACKER.into(),
            tools::APPLY_PATCH.into(),
            tools::EXEC_COMMAND.into(),
        ])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    let mut plan = planner_response_json("pwd");
    plan["items"][0].as_object_mut().unwrap().remove("verify");
    let mut provider = RoleQueuedProvider::new();
    provider.planner(json_response(plan));
    for step in steps {
        provider.build(step);
    }
    provider
        .build(tool_call_response(tools::TASK_TRACKER, json!({"action":"update", "index":1, "status":"completed"})))
        .build(text_response("The task is complete."))
        .evaluator(json_response(evaluator_response_json("pass", "Evidence looks good.", 0)));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);
    let result = Box::pin(runner.execute_task(&task("Evaluator evidence", "exec-task"), &[]))
        .await
        .unwrap();
    assert_eq!(result.outcome, TaskOutcome::Success, "{:?}", result.warnings);
    let requests = recorded.recorded_requests();
    let request = requests
        .iter()
        .find(|request| harness_role_of(request) == HarnessRole::Evaluator)
        .expect("evaluator request");
    let system = request.system_prompt.as_deref().expect("evaluator system prompt");
    (system.to_string(), request.messages[0].content.as_text().into_owned())
}

fn patch(body: &str) -> LLMResponse {
    tool_call_response(tools::APPLY_PATCH, json!({"input": format!("*** Begin Patch\n{body}\n*** End Patch")}))
}

/// The harness has no command to run when the plan names none. The evaluator
/// must still see the check the agent ran and the files it changed.
#[tokio::test]
async fn evaluator_sees_the_agents_own_check_and_changed_files() {
    let prompt = evaluator_prompt_after(
        "evaluator-agent-evidence",
        vec![
            patch("*** Add File: main.rs\n+fn main() {}"),
            patch("*** Add File: scratch.rs\n+fn scratch() {}"),
            patch("*** Delete File: scratch.rs"),
            tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rustc --version"})),
        ],
    )
    .await;
    assert!(
        prompt.contains("- [PASS] rustc --version (exit 0, run by the agent after its last code change)"),
        "{prompt}"
    );
    assert!(prompt.contains("### main.rs\nfn main() {}"), "{prompt}");
    assert!(prompt.contains("### scratch.rs\n(no longer present)"), "{prompt}");
}

/// The harness asks for a check when a project has none. The evaluator must not
/// then fail the run because the contract named only the production file.
#[tokio::test]
async fn evaluator_is_told_that_an_added_test_is_in_scope() {
    let (system, _) = evaluator_prompts_after(
        "evaluator-added-test",
        vec![
            patch("*** Add File: main.rs\n+fn main() {}"),
            tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rustc --version"})),
        ],
    )
    .await;
    assert!(
        system.contains("test or check file the builder added to verify this change is in scope"),
        "{system}"
    );
    assert!(system.contains("unless the user's request rules it out"), "{system}");
}

/// A check that ran before a later edit says nothing about the final code.
#[tokio::test]
async fn evaluator_is_not_given_a_check_that_predates_the_last_edit() {
    let prompt = evaluator_prompt_after(
        "evaluator-stale-evidence",
        vec![
            patch("*** Add File: main.rs\n+fn main() {}"),
            tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rustc --version"})),
            patch("*** Update File: main.rs\n@@\n-fn main() {}\n+fn main() { }"),
            tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rustc --version --verbose"})),
        ],
    )
    .await;
    assert!(prompt.contains("- [PASS] rustc --version --verbose (exit 0, run by the agent"), "{prompt}");
    assert!(!prompt.contains("[PASS] rustc --version ("), "{prompt}");
}

/// Without the file list the planner guesses a toolchain. A guessed command
/// becomes a mandatory check that the project cannot run.
#[tokio::test]
async fn planner_and_replanner_see_the_projects_files() {
    let temp = TempDir::new().unwrap();
    let workspace = workspace_root(&temp);
    fs::create_dir_all(workspace.join("lib")).unwrap();
    fs::write(workspace.join("status_line.py"), "x = 1\n").unwrap();
    fs::write(workspace.join("lib/tracker.py"), "y = 1\n").unwrap();
    let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "planner-files")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
    let mut provider = RoleQueuedProvider::new();
    let done = || tool_call_response(tools::TASK_TRACKER, json!({"action":"update", "index":1, "status":"completed"}));
    provider
        .planner(json_response(planner_response_json("pwd")))
        .build(done())
        .build(text_response("The task is complete."))
        .evaluator(json_response(evaluator_response_json("fail", "Needs work.", 1)))
        .replanner(json_response(json!({"rationale":"Retry.", "new_tracker_items":[]})))
        .build(text_response("The task is complete."))
        .evaluator(json_response(evaluator_response_json("pass", "Good.", 0)));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);
    Box::pin(runner.execute_task(&task("Planner files", "exec-task"), &[]))
        .await
        .unwrap();

    let requests = recorded.recorded_requests();
    for role in [HarnessRole::Planner, HarnessRole::Replanner] {
        let request = requests.iter().find(|request| harness_role_of(request) == role).unwrap();
        let prompt = request.messages[0].content.as_text();
        assert!(prompt.contains("- status_line.py\n"), "{prompt}");
        assert!(prompt.contains("- lib/tracker.py\n"), "{prompt}");
        let system = request.system_prompt.as_deref().unwrap();
        assert!(system.contains("Never assume a language, test runner, or build tool"), "{system}");
        assert!(system.contains("leave verify empty"), "{system}");
        // A check against a missing `main` failed a solved task.
        assert!(
            system.contains("A Git check may compare only with a branch or commit from the Git line"),
            "{system}"
        );
        assert!(system.contains("may also name a branch that the task asks to create"), "{system}");
        assert!(
            system.contains("If the line says `more branches not listed`, a branch that the task names"),
            "{system}"
        );
        // A plan that guessed a file's role from its name had it deleted.
        assert!(system.contains("A file name does not show what the file is for"), "{system}");
        assert!(system.contains("unless the user's request names it"), "{system}");
    }
}
