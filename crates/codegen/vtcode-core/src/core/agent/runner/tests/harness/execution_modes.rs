use super::*;

#[tokio::test]
async fn headless_loop_stop_preserves_failure_and_workspace_context() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.automation.full_auto.max_turns = 8;
    let mut runner = Box::pin(make_runner(&temp, cfg, "loop-stop")).await;
    assert!(
        runner
            .system_prompt
            .contains(&format!("Working directory: {}", workspace_root(&temp).display()))
    );
    runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
    runner.loop_detector.lock().set_tool_limit(tools::TASK_TRACKER, 1);
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(tools::TASK_TRACKER, json!({"action":"list"})),
        tool_call_response(tools::TASK_TRACKER, json!({"action":"list"})),
        tool_call_response(tools::TASK_TRACKER, json!({"action":"list"})),
        text_response("The task is complete."),
    ]));
    let result = Box::pin(runner.execute_task(&task("Inspect tracker", "loop-stop"), &[]))
        .await
        .unwrap();
    assert_eq!(result.outcome, TaskOutcome::LoopDetected);
}

fn final_agent_message(result: &TaskResults) -> Option<String> {
    result.thread_events.iter().rev().find_map(|event| match event {
        ThreadEvent::ItemCompleted(done) => match &done.item.details {
            ThreadItemDetails::AgentMessage(message) => Some(message.text.clone()),
            _ => None,
        },
        _ => None,
    })
}

#[tokio::test]
async fn successful_plain_text_completion_is_the_published_final_answer() {
    // Exec audit: a plain-text answer was replaced by the bookkeeping report.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, cfg, "plain-answer")).await;
    let answer = "The project is a Rust coding agent. The task is complete.";
    runner.provider_client = Box::new(QueuedProvider::new(vec![text_response(answer)]));
    let result = Box::pin(runner.execute_task(&task("Describe project", "plain-answer"), &[]))
        .await
        .unwrap();
    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert_eq!(final_agent_message(&result).as_deref(), Some(answer));
    // Delegated children hand `final_answer` to their parent; `summary`
    // stays the bookkeeping run report.
    assert_eq!(result.final_answer.as_deref(), Some(answer));
    assert_ne!(result.summary, answer);
}

#[tokio::test]
async fn hard_loop_stop_grants_one_tool_free_synthesis_turn() {
    // Subagent audit: a hard loop stop ended the run with no findings at all.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.automation.full_auto.max_turns = 8;
    let mut runner = Box::pin(make_runner(&temp, cfg, "loop-synthesis")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
    runner.loop_detector.lock().set_tool_limit(tools::TASK_TRACKER, 1);
    // Limit 1: the second identical call is the hard stop.
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(tools::TASK_TRACKER, json!({"action":"list"})),
        tool_call_response(tools::TASK_TRACKER, json!({"action":"list"})),
        text_response("Findings: the tracker is empty; nothing else was inspected."),
        text_response("unreachable"),
    ]);
    runner.provider_client = Box::new(provider.clone());
    let result = Box::pin(runner.execute_task(&task("Inspect tracker", "loop-synthesis"), &[]))
        .await
        .unwrap();

    assert_eq!(result.outcome, TaskOutcome::LoopDetected);
    let findings_recorded = result.thread_events.iter().any(|event| {
        matches!(event, ThreadEvent::ItemCompleted(done)
            if matches!(&done.item.details, ThreadItemDetails::AgentMessage(message)
                if message.text.contains("the tracker is empty")))
    });
    assert!(findings_recorded, "synthesis findings must be recorded as the final agent message");
    assert_eq!(result.final_answer.as_deref(), Some("Findings: the tracker is empty; nothing else was inspected."));
    let requests = provider.recorded_requests();
    let synthesis = requests.last().expect("synthesis request");
    assert!(synthesis.tools.as_ref().is_none_or(|tools| tools.is_empty()), "synthesis turn must carry no tools");
    assert!(
        synthesis
            .messages
            .iter()
            .any(|message| message.content.as_text().contains("Tools are disabled for this final turn"))
    );
    assert!(
        requests
            .iter()
            .filter(|request| request.tools.as_ref().is_none_or(|tools| tools.is_empty()))
            .count()
            == 1,
        "exactly one tool-free synthesis turn"
    );
}
#[tokio::test]
async fn coordinator_headless_completion_waits_for_owned_verification_and_rejects_failure() {
    use crate::core::agent::events::SessionStoreSink;
    use crate::exec::events::matrix::*;
    use vtcode_memory::matrix::MatrixState;
    for (check, succeeds) in [("sleep 0.05; printf checked > proof.txt", true), ("false", false)] {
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
        fs::write(workspace.join("source.rs"), "source").unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["add", "source.rs"])
                .current_dir(&workspace)
                .status()
                .unwrap()
                .success()
        );
        let mut cfg = VTCodeConfig {
            default_primary_agent: "coordinator".into(),
            ..Default::default()
        };
        cfg.agent.harness.inspection.mode = vtcode_config::core::agent::InspectionMode::Off;
        cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
        cfg.automation.full_auto.enabled = true;
        cfg.automation.full_auto.max_turns = 4;
        cfg.commands.allow_list.push("false".into());
        let session_id = "matrix-headless";
        let mut runner = Box::pin(make_runner(&temp, cfg, session_id)).await;
        runner.set_active_primary_agent(ActivePrimaryAgent::from_spec(
            &vtcode_config::builtin_primary_coordinator_agent(),
        ));
        // Verification checks run `exec_command` in a delegated worker, which
        // the parent allow-list caps (`ParentToolCeiling`): permit it here.
        runner.enable_full_auto(&["matrix".into(), "exec_command".into()]).await;
        let mut state = MatrixState::create(
            MatrixSpec {
                id: "check".into(),
                resources: Default::default(),
                tasks: vec![MatrixTaskSpec {
                    id: "one".into(),
                    instructions: "Inspect source".into(),
                    dependencies: vec![],
                    workspace: ".".into(),
                    access: WorkspaceAccess::Read,
                    checks: vec![check.into()],
                    resources: Default::default(),
                    timeout_secs: 5,
                    replay_safe: false,
                    inputs: vec![],
                }],
            },
            &workspace,
        )
        .unwrap();
        state.start().unwrap();
        let execution = state.reserve_ready(3).unwrap().remove(0);
        state
            .report(&execution.attempt_id, &execution.worker_id, MatrixOutcome::Success, vec![], true)
            .unwrap();
        let sink = SessionStoreSink::open(&workspace, session_id).await.unwrap();
        (sink.matrix_persistence().persist)(state.snapshot().clone()).await.unwrap();
        sink.close().await.unwrap();
        runner.provider_client = Box::new(QueuedProvider::new(vec![
            tool_call_response("matrix", json!({"action":"resume","matrix_id":"check"})),
            text_response("The task is complete."),
            text_response("The matrix results are ready."),
        ]));
        let result = Box::pin(runner.execute_task(&task("Matrix checks", "matrix-task"), &[]))
            .await
            .unwrap();
        assert_eq!(result.outcome.is_success(), succeeds, "{:?}", result.outcome);
        assert_eq!(result.turns_executed, 2);
        let sink = SessionStoreSink::open(&workspace, session_id).await.unwrap();
        let snapshots = (sink.matrix_persistence().load)().await.unwrap();
        assert_eq!(
            snapshots[0].lifecycle,
            if succeeds {
                MatrixLifecycle::Succeeded
            } else {
                MatrixLifecycle::Blocked
            }
        );
        if succeeds {
            assert_eq!(fs::read_to_string(workspace.join("proof.txt")).unwrap(), "checked");
        }
        sink.close().await.unwrap();
    }
}
#[tokio::test]
async fn exec_full_auto_continues_until_tracker_is_completed() {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);
    seed_tracker(&workspace, json!(["Finish tracker step"])).await;

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    vt_cfg.automation.full_auto.max_turns = 4;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-continuation-success")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::TASK_TRACKER,
            json!({"action":"create", "title":"Current task", "items":["Finish tracker step"]}),
        ),
        text_response("The task is complete."),
        tool_call_response(
            tools::TASK_TRACKER,
            json!({
                "action": "update",
                "index": 1,
                "status": "completed",
            }),
        ),
        text_response("I have finished all the work."),
    ]));

    let result = Box::pin(runner.execute_task(&task("Harness continuation", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(result.turns_executed > 1);
    assert!(harness_events(&result).contains(&HarnessEventKind::ContinuationStarted));

    let tracker = fs::read_to_string(workspace.join(".vtcode/tasks/current_task.md")).expect("tracker file");
    assert!(tracker.contains("- [x] Finish tracker step"));
}
#[tokio::test]
async fn informational_exec_does_not_continue_or_edit_an_unadopted_workspace_tracker() {
    for full_auto in [false, true] {
        for answer in [
            "VT Code is a coding assistant. The task is complete.",
            "The task is complete.",
        ] {
            let temp = TempDir::new().expect("tempdir");
            let workspace = workspace_root(&temp);
            seed_tracker(&workspace, json!(["Unrelated README edits"])).await;
            let tracker_path = workspace.join(".vtcode/tasks/current_task.md");
            let before = fs::read_to_string(&tracker_path).expect("old tracker");
            let mut cfg = VTCodeConfig::default();
            cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
            let mut runner = Box::pin(make_runner(&temp, cfg, "thread-informational-tracker")).await;
            if full_auto {
                runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
            }
            runner.provider_client = Box::new(QueuedProvider::new(vec![
                text_response(answer),
                tool_call_response(tools::TASK_TRACKER, json!({"action":"update", "index":1,"status":"completed"})),
                text_response("All work is complete."),
            ]));
            let result = Box::pin(runner.execute_task(&task("what is vtcode", "informational-task"), &[]))
                .await
                .expect("task result");
            assert_eq!(result.turns_executed, 1, "full_auto={full_auto}, answer={answer}");
            assert!(!harness_events(&result).contains(&HarnessEventKind::ContinuationStarted));
            assert_eq!(fs::read_to_string(&tracker_path).expect("preserved tracker"), before);
        }
    }
}
#[tokio::test]
async fn runner_keeps_openai_requests_stateless_and_reuses_session_cache_key() {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);
    seed_tracker(&workspace, json!(["Cache-aware tracker step"])).await;

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-cache-lineage")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.to_string()]).await;
    let mut provider = RoleQueuedProvider::new();
    provider
        .build(tool_call_response_with_request_id(
            tools::TASK_TRACKER,
            json!({
                "action": "update",
                "index": 1,
                "status": "completed",
            }),
            "resp_first_turn",
        ))
        .build(text_response("All work is complete."))
        .build(text_response("All work is complete."))
        .build(text_response("All work is complete."));
    let recorded = provider.clone();
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Cache-aware continuation", "exec-task"), &[]))
        .await
        .expect("task result");

    assert!(result.turns_executed >= 2);

    let requests = recorded.recorded_requests();
    assert!(requests.len() >= 2);
    assert_eq!(requests[0].previous_response_id, None);
    // The key is stable per session with no per-turn suffix: OpenAI routes
    // by (prefix hash + key), so the key must stay consistent across requests
    // sharing a prefix. Prefix identity is tracked separately via
    // `tool_catalog_hash` / `system_prompt_prefix_hash`; both turns must
    // share one stable key.
    assert_eq!(
        requests[0].prompt_cache_key.as_deref(),
        Some("vtcode:openai:thread-cache-lineage"),
        "unexpected cache key: {:?}",
        requests[0].prompt_cache_key
    );
    assert_eq!(requests[1].previous_response_id, None);
    assert!(requests[1].messages.starts_with(&requests[0].messages));
    assert_eq!(requests[1].prompt_cache_key, requests[0].prompt_cache_key);
}
#[tokio::test]
async fn exec_full_auto_runs_verification_before_accepting_completion() {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);
    seed_tracker(
        &workspace,
        json!([{
            "description": "Verify harness",
            "status": "completed",
            "verify": "pwd",
        }]),
    )
    .await;

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-verification-success")).await;
    runner.enable_full_auto(&[]).await;
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::TASK_TRACKER,
            json!({
                "action":"create", "title":"Current verification", "items":[{
                    "description":"Verify harness", "status":"completed", "verify":"pwd"
                }]
            }),
        ),
        text_response("The task is complete."),
    ]));

    let result = Box::pin(runner.execute_task(&task("Verification success", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(result.turns_executed >= 1);
    assert_eq!(turn_started_count(&result), 1);
    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::VerificationStarted));
    assert!(events.contains(&HarnessEventKind::VerificationPassed));
}
#[tokio::test]
async fn exec_full_auto_retries_after_verification_failure() {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);
    seed_tracker(
        &workspace,
        json!([{
            "description": "Verify harness",
            "status": "completed",
            "verify": "cat missing-verification-target",
        }]),
    )
    .await;

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    vt_cfg.automation.full_auto.max_turns = 3;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-verification-failure")).await;
    runner.enable_full_auto(&[]).await;
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::TASK_TRACKER,
            json!({
                "action":"create", "title":"Current verification", "items":[{
                    "description":"Verify harness", "status":"completed", "verify":"cat missing-verification-target"
                }]
            }),
        ),
        text_response("The task is complete."),
        text_response("Task is now complete."),
    ]));

    let result = Box::pin(runner.execute_task(&task("Verification failure", "exec-task"), &[]))
        .await
        .expect("task result");

    assert!(!result.outcome.is_success());
    assert!(result.outcome.description().contains("Unverified"));
    assert!(result.outcome.description().contains("missing-verification-target"));
    assert!(result.turns_executed > 1);
    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::VerificationStarted));
    assert!(events.contains(&HarnessEventKind::VerificationFailed));
    assert!(events.contains(&HarnessEventKind::ContinuationStarted));
}
#[tokio::test]
async fn review_runs_skip_continuation_and_finish_single_pass() {
    let temp = TempDir::new().expect("tempdir");
    let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "thread-review-skip")).await;
    runner.enable_full_auto(&[tools::UNIFIED_FILE.to_string()]).await;
    runner.provider_client = Box::new(QueuedProvider::new(vec![text_response("The task is complete.")]));

    let result = Box::pin(runner.execute_task(&task("Review task", "review-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(result.turns_executed >= 1);
    assert_eq!(turn_started_count(&result), 1);
    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::ContinuationSkipped));
    assert!(!events.contains(&HarnessEventKind::ContinuationStarted));
}
#[tokio::test]
async fn review_non_openai_request_exposes_only_read_only_inspection_tools() {
    let temp = TempDir::new().expect("tempdir");
    let request =
        record_review_request(&temp, ModelId::default(), "queued-test-provider", "thread-review-non-openai-tools")
            .await;
    assert_review_request_exposes_only_inspection_tools(&request);
    assert!(request.tool_choice.is_none());
}
#[tokio::test]
async fn review_openai_compatible_request_filters_inactive_tools() {
    let temp = TempDir::new().expect("tempdir");
    let request = record_review_request(&temp, ModelId::GPT56Sol, "openai", "thread-review-openai-compatible").await;
    assert_review_request_exposes_only_inspection_tools(&request);
}
#[tokio::test]
async fn review_openai_non_responses_request_filters_inactive_tools() {
    let temp = TempDir::new().expect("tempdir");
    let model = ModelId::OpenAIGptOss20b;
    let expected_model = model.as_str().into_owned();
    let request = record_review_request(&temp, model, "openai", "thread-review-openai-non-responses").await;
    assert_eq!(request.model, expected_model);
    assert_review_request_exposes_only_inspection_tools(&request);
}
#[tokio::test]
async fn planning_workflow_runs_skip_continuation_and_finish_single_pass() {
    let temp = TempDir::new().expect("tempdir");
    let mut runner = Box::pin(make_runner(&temp, VTCodeConfig::default(), "thread-planning-workflow-skip")).await;
    runner.enable_full_auto(&[]).await;
    runner.enable_planning();
    runner.provider_client = Box::new(QueuedProvider::new(vec![text_response(COMPLETE_HEADLESS_PLAN)]));

    let result = Box::pin(runner.execute_task(&task("Planning workflow task", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(result.turns_executed >= 1);
    assert_eq!(turn_started_count(&result), 1);
    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::ContinuationSkipped));
    assert!(!events.contains(&HarnessEventKind::ContinuationStarted));
}
#[tokio::test]
async fn exec_only_policy_skips_when_full_auto_is_disabled() {
    let temp = TempDir::new().expect("tempdir");
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::ExecOnly;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-exec-only-skip")).await;
    runner.provider_client = Box::new(QueuedProvider::new(vec![text_response("The task is complete.")]));

    let result = Box::pin(runner.execute_task(&task("Exec task", "exec-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(result.turns_executed >= 1);
    assert_eq!(turn_started_count(&result), 1);
    let events = harness_events(&result);
    assert!(events.contains(&HarnessEventKind::ContinuationSkipped));
    assert!(!events.contains(&HarnessEventKind::ContinuationStarted));
}

#[tokio::test]
async fn last_idle_turn_is_assessed_as_the_final_answer() {
    // Live exec audit: "Said hi via `echo hi`." then "Done — said hi." carry
    // no completion phrase, so the run hit the idle limit and ended
    // `stopped_no_action` although the work was done. The last allowed idle
    // reply goes through the completion gate instead of being abandoned.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let idle_limit = cfg.agent.idle_turn_limit;
    assert!(idle_limit >= 2, "fixture needs at least one non-final idle turn");
    let mut runner = Box::pin(make_runner(&temp, cfg, "idle-final-answer")).await;
    runner.enable_full_auto(&[tools::EXEC_COMMAND.into()]).await;
    let answer = "Done \u{2014} said hi.";
    // One real action first, as in the audited run; then only tool-free text.
    let mut responses = vec![tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "echo hi"}))];
    responses.extend((1..idle_limit).map(|turn| text_response(&format!("Said hi via `echo hi` (note {turn})."))));
    responses.push(text_response(answer));
    responses.extend((0..8).map(|turn| text_response(&format!("unreachable {turn}"))));
    let provider = RecordingQueuedProvider::new(responses);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("say hi", "idle-final-answer"), &[]))
        .await
        .unwrap();

    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert_eq!(result.final_answer.as_deref(), Some(answer));
    assert_eq!(provider.recorded_requests().len(), idle_limit + 1, "no extra turn after the assessed answer");
}

/// Runs one real action, then `replies`, and returns the outcome plus the
/// role of the last message in every request the provider received.
async fn idle_run_last_roles(
    session: &str,
    policy: vtcode_config::core::agent::ContinuationPolicy,
    replies: &[&str],
) -> (TaskResults, Vec<crate::llm::provider::MessageRole>) {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = policy;
    let mut runner = Box::pin(make_runner(&temp, cfg, session)).await;
    runner.enable_full_auto(&[tools::EXEC_COMMAND.into()]).await;
    let mut responses = vec![tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "echo probe"}))];
    responses.extend(replies.iter().map(|reply| text_response(reply)));
    let provider = RecordingQueuedProvider::new(responses);
    runner.provider_client = Box::new(provider.clone());
    let result = Box::pin(runner.execute_task(&task("Report failures", session), &[]))
        .await
        .unwrap();
    let roles = provider
        .recorded_requests()
        .iter()
        .map(|request| request.messages.last().expect("request has messages").role)
        .collect();
    (result, roles)
}

#[tokio::test]
async fn idle_follow_up_request_never_ends_with_an_assistant_message() {
    // Live exec audit: a correct answer without a completion phrase is asked
    // for again. With no tracker nag, that request ended on the answer itself,
    // and providers that reject assistant prefill (Meta) failed finished work.
    use crate::llm::provider::MessageRole;
    use vtcode_config::core::agent::ContinuationPolicy;

    let answer = "`cargo test` fails: `tests::punctuation` at `src/lib.rs:17`.";
    let (result, roles) =
        idle_run_last_roles("idle-prefill-on", ContinuationPolicy::ExecOnly, &[answer, answer, "unreachable"]).await;
    assert_eq!(roles, [MessageRole::User, MessageRole::Tool, MessageRole::User]);
    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert_eq!(result.final_answer.as_deref(), Some(answer));

    // A question skips the tracker nag even when continuation is on.
    let (result, roles) = idle_run_last_roles(
        "idle-prefill-question",
        ContinuationPolicy::All,
        &[
            "Which crate should I test?",
            "Should I test every crate?",
            "Is there one crate to test?",
            "unreachable",
        ],
    )
    .await;
    assert_eq!(result.outcome, TaskOutcome::StoppedNoAction);
    assert!(!roles.contains(&MessageRole::Assistant), "{roles:?}");
}

fn published_count(result: &TaskResults, text: &str) -> usize {
    result
        .thread_events
        .iter()
        .filter(|event| {
            matches!(event, ThreadEvent::ItemCompleted(done)
                if matches!(&done.item.details, ThreadItemDetails::AgentMessage(message) if message.text == text))
        })
        .count()
}

#[tokio::test]
async fn one_answer_ends_a_single_pass_run_and_is_published_once() {
    // Nothing continues a run with continuation off, so asking for the answer
    // again only made the model repeat it, and the harness then published the
    // same text a third time.
    use vtcode_config::core::agent::ContinuationPolicy;

    let answer = "`cargo test` fails: `tests::punctuation` at `src/lib.rs:17`.";
    let (result, roles) = idle_run_last_roles("single-pass", ContinuationPolicy::Off, &[answer, "unreachable"]).await;
    assert_eq!(roles.len(), 2, "one tool turn and one answer turn: {roles:?}");
    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert_eq!(result.final_answer.as_deref(), Some(answer));
    assert_eq!(published_count(&result, answer), 1);

    // A question is not an answer: it still gets the bounded idle retries.
    let (result, roles) = idle_run_last_roles(
        "single-pass-question",
        ContinuationPolicy::Off,
        &[
            "Which crate should I test?",
            "The failing test is `tests::punctuation`.",
            "unreachable",
        ],
    )
    .await;
    assert_eq!(roles.len(), 3, "{roles:?}");
    assert!(result.outcome.is_success(), "{:?}", result.outcome);
}

#[tokio::test]
async fn tracker_nags_stay_bounded_by_the_idle_limit() {
    // A tracker nag used to set `forced_continuation`, which reset the idle
    // counter, so an idle model with an open tracker was nagged until
    // `max_turns`. Nags now count as idle turns; the final-idle assessment
    // runs once per idle stretch.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.automation.full_auto.max_turns = 40;
    let idle_limit = cfg.agent.idle_turn_limit;
    let mut runner = Box::pin(make_runner(&temp, cfg, "tracker-nag-bound")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
    let mut responses = vec![tool_call_response(
        tools::TASK_TRACKER,
        json!({"action": "create", "title": "Two steps", "items": ["first step", "second step"]}),
    )];
    responses.extend((0..40).map(|turn| text_response(&format!("Still thinking about it, note {turn}."))));
    let provider = RecordingQueuedProvider::new(responses);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Two steps", "tracker-nag-bound"), &[]))
        .await
        .unwrap();

    assert_eq!(result.outcome, TaskOutcome::StoppedNoAction);
    let model_turns = provider.recorded_requests().len();
    assert!(
        model_turns <= 1 + 2 * idle_limit,
        "nags must stop at the idle limit, not max_turns: {model_turns} turns"
    );
}

#[tokio::test]
async fn restated_answer_is_assessed_once_before_loop_detection() {
    // Live exec audit: the parent reported the delegated result twice,
    // verbatim, and the run ended `loop_detected` with the answer in hand.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, cfg, "restated-answer")).await;
    runner.enable_full_auto(&[tools::EXEC_COMMAND.into()]).await;
    let answer = "Package name from Cargo.toml is `vtcode`.";
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "echo vtcode"})),
        text_response(answer),
        text_response(answer),
        text_response("unreachable"),
    ]);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Report package name", "restated-answer"), &[]))
        .await
        .unwrap();

    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert_eq!(result.final_answer.as_deref(), Some(answer));
    assert_eq!(provider.recorded_requests().len(), 3);
    assert!(
        !result
            .warnings
            .iter()
            .any(|warning| warning.contains("Repetitive assistant response")),
        "an accepted restatement is not a loop: {:?}",
        result.warnings
    );
}

#[tokio::test]
async fn restated_reply_after_its_assessment_still_stops_as_a_loop() {
    // The one-shot assessment does not disable loop detection: an open,
    // adopted tracker rejects the answer, and the next verbatim repeat stops.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, cfg, "restated-loop")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
    // An answer-shaped reply, so the loop stop really follows its assessment.
    let reply = "Both checklist items are summarized in the tracker.";
    let mut responses = vec![tool_call_response(
        tools::TASK_TRACKER,
        json!({"action": "create", "title": "Two steps", "items": ["first step", "second step"]}),
    )];
    responses.extend((0..10).map(|_| text_response(reply)));
    let provider = RecordingQueuedProvider::new(responses);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Two steps", "restated-loop"), &[]))
        .await
        .unwrap();

    assert_eq!(result.outcome, TaskOutcome::LoopDetected);
    assert!(provider.recorded_requests().len() <= 5, "{} turns", provider.recorded_requests().len());
}

#[tokio::test]
async fn restated_non_answer_stops_as_a_loop_without_an_assessment() {
    // Review finding: loop detection waited for an idle assessment that a
    // question never gets, so a restated question under an open tracker kept
    // being forced onward until `max_turns`.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.automation.full_auto.max_turns = 20;
    let mut runner = Box::pin(make_runner(&temp, cfg, "restated-question")).await;
    runner.enable_full_auto(&[tools::TASK_TRACKER.into()]).await;
    let reply = "All done. Anything else?";
    let mut responses = vec![tool_call_response(
        tools::TASK_TRACKER,
        json!({"action": "create", "title": "Two steps", "items": ["first step", "second step"]}),
    )];
    responses.extend((0..20).map(|_| text_response(reply)));
    let provider = RecordingQueuedProvider::new(responses);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Two steps", "restated-question"), &[]))
        .await
        .unwrap();

    assert_eq!(result.outcome, TaskOutcome::LoopDetected);
    assert!(provider.recorded_requests().len() <= 5, "{} turns", provider.recorded_requests().len());
}

#[tokio::test]
async fn idle_question_is_never_assessed_as_success() {
    // Review finding: with no adopted tracker the assessment skips
    // continuation and accepts, so a question on the last idle turn would
    // have ended as `Success` with the question as the parent's handoff.
    // Distinct wording keeps this on the idle-limit path, not loop detection.
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, cfg, "idle-question")).await;
    runner.enable_full_auto(&[tools::EXEC_COMMAND.into()]).await;
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "echo probe"})),
        text_response("I need the DB password; which env var holds it?"),
        text_response("Which env var should I read for the DB password?"),
        text_response("Where is the DB password configured?"),
        text_response("unreachable"),
    ]);
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Connect to DB", "idle-question"), &[]))
        .await
        .unwrap();

    assert_eq!(result.outcome, TaskOutcome::StoppedNoAction);
    assert!(result.final_answer.is_none(), "an unanswered stop hands back no answer");
}

/// A headless run that answers while an explorer it started still works.
async fn run_with_background_agent(
    session: &str,
    timeout_seconds: u64,
    finish_after: Option<Duration>,
) -> (TaskResults, Vec<String>) {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    cfg.automation.full_auto.max_turns = 6;
    cfg.subagents.default_timeout_seconds = timeout_seconds;
    let mut runner = Box::pin(make_runner(&temp, cfg, session)).await;
    let controller = runner.tool_registry.subagent_controller().expect("controller");
    controller.insert_running_test_child("agent-1").await;
    let provider = RecordingQueuedProvider::new(vec![
        text_response("The explorer is still reading the crate."),
        text_response("The crate has 3 modules."),
    ]);
    runner.provider_client = Box::new(provider.clone());
    let child = finish_after.map(|delay| {
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            controller.finish_test_child("agent-1", "found 3 modules").await;
        })
    });
    let result = Box::pin(runner.execute_task(&task("Describe the crate", session), &[]))
        .await
        .unwrap();
    if let Some(child) = child {
        child.await.unwrap();
    }
    let last_messages = provider
        .recorded_requests()
        .iter()
        .map(|request| request.messages.last().unwrap().content.as_text().into_owned())
        .collect();
    (result, last_messages)
}

#[tokio::test]
async fn headless_run_waits_for_its_background_agent_and_answers_with_the_result() {
    let (result, asked) = run_with_background_agent("background-agent", 30, Some(Duration::from_millis(250))).await;
    assert_eq!(asked.len(), 2, "the early answer must not end the run: {asked:?}");
    assert!(asked[1].contains("agent_id=agent-1, status=completed; result=found 3 modules"), "{}", asked[1]);
    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert_eq!(result.final_answer.as_deref(), Some("The crate has 3 modules."));
}

#[tokio::test]
async fn headless_run_gives_up_on_an_agent_that_never_finishes() {
    let (result, asked) = run_with_background_agent("stuck-agent", 1, None).await;
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert!(
        result.warnings.iter().any(|warning| warning.contains("1 delegated agent(s)")),
        "{:?}",
        result.warnings
    );
}
