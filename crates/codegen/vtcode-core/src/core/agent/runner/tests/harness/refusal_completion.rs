use super::*;

#[tokio::test]
async fn refusal_stops_runner_immediately_with_reason_instead_of_idle_retries() {
    let temp = TempDir::new().expect("tempdir");
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-refusal-stop")).await;
    let provider = RecordingQueuedProvider::with_name(
        "queued-test-provider",
        vec![
            refusal_response(None, "cyber"),
            text_response("should never be requested"),
            text_response("should never be requested"),
            text_response("should never be requested"),
        ],
    );
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Refused task", "refused-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(provider.recorded_requests().len(), 1, "a refusal must not be resent");
    let TaskOutcome::Refused { reason } = &result.outcome else {
        panic!("expected refused outcome, got {:?}", result.outcome);
    };
    assert!(reason.starts_with("The model declined this request (category: cyber)."));
    assert_eq!(result.outcome.code(), "refused");
    assert!(result.summary.contains("Outcome Code: refused"));
    assert!(result.summary.contains(reason.as_str()));
    assert!(result.thread_events.iter().any(|event| matches!(
        event,
        ThreadEvent::TurnFailed(failed) if failed.message == *reason
    )));
    assert!(
        !runner
            .thread_handle
            .messages()
            .iter()
            .any(|message| message.role == crate::llm::provider::MessageRole::Assistant),
        "refused output must not stay in the kept history"
    );
}
#[tokio::test]
async fn refusal_explanation_falls_back_to_trimmed_content() {
    let temp = TempDir::new().expect("tempdir");
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    let mut runner = Box::pin(make_runner(&temp, vt_cfg, "thread-refusal-content")).await;
    let mut response = refusal_response(Some("  I can't help with that request.  "), "");
    response.reasoning_details = None;
    runner.provider_client = Box::new(QueuedProvider::new(vec![response]));

    let result = Box::pin(runner.execute_task(&task("Refused task", "refused-task"), &[]))
        .await
        .expect("task result");

    assert_eq!(
        result.outcome,
        TaskOutcome::refused(
            "The model declined this request: I can't help with that request. \
             The request was not retried; rephrase it or switch models."
                .to_string()
        )
    );
}
#[tokio::test]
async fn headless_changed_code_cannot_skip_verification_with_continuation_off_or_neutral_text() {
    for verifier in [None, Some("rustc --version")] {
        let temp = TempDir::new().unwrap();
        let mut cfg = VTCodeConfig::default();
        cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
        cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
        cfg.agent.harness.verification.default_verifier_override = verifier.map(str::to_owned);
        cfg.automation.full_auto.max_turns = 5;
        let mut runner = Box::pin(make_runner(&temp, cfg, "short-edit")).await;
        runner.enable_full_auto(&[tools::APPLY_PATCH.into()]).await;
        runner.tool_registry.allow_all_tools().await.unwrap();
        let provider = RecordingQueuedProvider::new(vec![
            tool_call_response(
                tools::APPLY_PATCH,
                json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
            ),
            text_response("Applied the requested change."),
            // Only the run without a verifier asks again before it gives up.
            text_response("The change is in place."),
            text_response("Nothing else needs to change."),
        ]);
        runner.provider_client = Box::new(provider.clone());
        let result = Box::pin(runner.execute_task(&task("One code edit", "exec-task"), &[]))
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "{error}; requests: {:?}",
                    provider
                        .recorded_requests()
                        .iter()
                        .map(|request| &request.messages)
                        .collect::<Vec<_>>()
                )
            });
        assert!(workspace_root(&temp).join("main.rs").exists(), "{:?}", result.outcome);
        assert_eq!(result.outcome.is_success(), verifier.is_some(), "{:?}", result.outcome);
        if verifier.is_none() {
            assert!(result.outcome.description().contains("Unverified"));
        }
    }
}
#[tokio::test]
async fn headless_completion_reuses_a_fresh_model_run_check() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    let mut runner = Box::pin(make_runner(&temp, cfg, "reuse-verifier")).await;
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::EXEC_COMMAND.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rustc --version"})),
        text_response("The task is complete."),
    ]));
    let result = Box::pin(runner.execute_task(&task("Reuse verifier", "exec-task"), &[]))
        .await
        .unwrap();
    assert_eq!(result.outcome, TaskOutcome::Success);
    assert!(!harness_events(&result).contains(&HarnessEventKind::VerificationStarted));
    assert!(workspace_root(&temp).join("main.rs").exists());
}

/// The embedder waiver (`disable_completion_verification`) makes pending
/// verification inert: a mutation followed by a final answer completes
/// without the harness running (or demanding) a verifier. Mirrors the
/// eval-executor contract, where repo auto-verification must not burn
/// attempt budgets.
#[tokio::test]
async fn completion_verification_waiver_skips_pending_gate() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    let mut runner = Box::pin(make_runner(&temp, cfg, "completion-waived")).await;
    runner.disable_completion_verification();
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::EXEC_COMMAND.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        text_response("The task is complete."),
        text_response("The task is complete."),
    ]));
    let result = Box::pin(runner.execute_task(&task("Auto execute off", "exec-task"), &[]))
        .await
        .unwrap();
    assert_eq!(result.outcome, TaskOutcome::Success, "{:?}", result.outcome);
    assert!(!harness_events(&result).contains(&HarnessEventKind::VerificationStarted));
    assert!(workspace_root(&temp).join("main.rs").exists());
}
#[tokio::test]
async fn headless_completion_verification_allows_one_corrective_pass_then_hands_off() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    cfg.agent.harness.verification.default_verifier_override = Some("rustc --invalid-flag-xyz".into());
    cfg.automation.full_auto.max_turns = 8;
    let mut runner = Box::pin(make_runner(&temp, cfg, "bounded-verification")).await;
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::EXEC_COMMAND.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        text_response("Applied the change."),
        text_response("The correction is complete."),
        text_response("This third completion must never run."),
    ]);
    runner.provider_client = Box::new(provider.clone());
    let result = Box::pin(runner.execute_task(&task("Bound completion verification", "exec-task"), &[]))
        .await
        .unwrap();
    assert!(!result.outcome.is_success(), "{:?}", result.outcome);
    assert_eq!(provider.recorded_requests().len(), 3, "one correction after the first completion attempt");
    assert!(result.outcome.description().contains("rustc --invalid-flag-xyz"));
    assert!(result.outcome.description().contains("exit code 1"));
    assert!(
        result
            .outcome
            .description()
            .to_ascii_lowercase()
            .contains("unrecognized option")
    );
    assert!(workspace_root(&temp).join("main.rs").exists(), "failed verification retains edits");
}

/// With `auto_execute = false` (and no waiver), a pending accept becomes a
/// corrective continuation: the model runs the verifier itself on the next
/// turn and completes — no harness-auto verification, no instant failure.
#[tokio::test]
async fn auto_execute_false_converts_pending_accept_to_corrective_continuation() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    cfg.agent.harness.verification.auto_execute = false;
    let mut runner = Box::pin(make_runner(&temp, cfg, "auto-execute-corrective")).await;
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::EXEC_COMMAND.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        text_response("The task is complete."),
        tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rustc --version"})),
        text_response("The task is complete."),
    ]));
    let result = Box::pin(runner.execute_task(&task("Auto execute corrective", "exec-task"), &[]))
        .await
        .unwrap();
    assert_eq!(result.outcome, TaskOutcome::Success, "{:?}", result.outcome);
    assert!(result.turns_executed > 1, "corrective continuation must add a turn: {result:?}");
    assert!(
        !harness_events(&result).contains(&HarnessEventKind::VerificationStarted),
        "harness must not auto-run verifiers when auto_execute is off"
    );
    assert!(workspace_root(&temp).join("main.rs").exists());
}

/// The corrective continuation is capped: a model that finishes twice
/// without verifying fails closed at finalize instead of burning the whole
/// turn budget on repeated corrective prompts.
#[tokio::test]
async fn auto_execute_false_corrective_continuation_is_capped() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    cfg.agent.harness.verification.auto_execute = false;
    let mut runner = Box::pin(make_runner(&temp, cfg, "auto-execute-capped")).await;
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::EXEC_COMMAND.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        text_response("The task is complete."),
        text_response("The task is complete."),
        text_response("The task is complete."),
    ]));
    let result = Box::pin(runner.execute_task(&task("Auto execute capped", "exec-task"), &[]))
        .await
        .unwrap();
    // Bounded fail-closed: either the finalize pending gate or the
    // response-loop guard stops the repeated unverified finish.
    assert!(
        result.outcome.description().contains("Verification is still pending")
            || format!("{:?}", result.outcome).contains("LoopDetected"),
        "expected fail-closed pending/loop outcome, got: {:?}",
        result.outcome
    );
    assert!(
        result.turns_executed <= 4,
        "corrective continuation must be capped, turns_executed={}",
        result.turns_executed
    );
}

/// A workspace without a project marker has no default verifier for the harness
/// to run. The model must be asked for one instead of the run failing at once.
#[tokio::test]
async fn missing_default_verifier_asks_the_model_to_check_its_change() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    let mut runner = Box::pin(make_runner(&temp, cfg, "no-default-verifier")).await;
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::EXEC_COMMAND.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        text_response("The task is complete."),
        tool_call_response(tools::EXEC_COMMAND, json!({"cmd":"rustc --version"})),
        text_response("The task is complete."),
    ]);
    runner.provider_client = Box::new(provider.clone());
    let result = Box::pin(runner.execute_task(&task("No default verifier", "exec-task"), &[]))
        .await
        .unwrap();
    assert_eq!(result.outcome, TaskOutcome::Success, "{:?}", result.outcome);
    let requests = provider.recorded_requests();
    assert_eq!(requests.len(), 4, "one reminder must buy exactly one check and one answer");
    let reminder = requests[2]
        .messages
        .iter()
        .map(|m| m.content.as_text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(reminder.contains("Changed code has no current-generation verifier evidence"), "{reminder}");
}

/// The reminder is bounded: a model that never verifies still ends unverified.
#[tokio::test]
async fn missing_default_verifier_still_fails_when_the_model_never_checks() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    let mut runner = Box::pin(make_runner(&temp, cfg, "no-default-verifier-capped")).await;
    runner.enable_full_auto(&[tools::APPLY_PATCH.into()]).await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    runner.provider_client = Box::new(QueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        text_response("The task is complete."),
        text_response("Everything is finished; the task is complete."),
        text_response("Nothing is left to do. The task is complete."),
    ]));
    let result = Box::pin(runner.execute_task(&task("No default verifier", "exec-task"), &[]))
        .await
        .unwrap();
    assert!(result.outcome.description().contains("Verification is still pending"), "{:?}", result.outcome);
    assert_eq!(result.turns_executed, 4, "two reminders, then an unverified handoff");
}

/// Live exec audit: a headless run denied `apply_patch` (policy `prompt`, with
/// nobody to answer), and the denial itself advised "Use alternative tools
/// that comply with policies", so the model rewrote the same file with a shell
/// heredoc. The denial must carry the same rule as the runtime guidance: the
/// outcome is denied, not only the tool.
#[tokio::test]
async fn policy_denial_does_not_send_the_model_to_another_tool() {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.continuation_policy = vtcode_config::core::agent::ContinuationPolicy::Off;
    let mut runner = Box::pin(make_runner(&temp, cfg, "denied-edit")).await;
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::EXEC_COMMAND.into()])
        .await;
    runner
        .tool_registry
        .set_tool_policy(tools::APPLY_PATCH, ToolPolicy::Prompt)
        .await
        .unwrap();
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input":"*** Begin Patch\n*** Add File: main.rs\n+fn main() {}\n*** End Patch"}),
        ),
        text_response("Blocked: apply_patch is denied by policy."),
        text_response("Blocked: apply_patch is denied by policy."),
    ]);
    runner.provider_client = Box::new(provider.clone());
    Box::pin(runner.execute_task(&task("Add main.rs", "denied-edit"), &[]))
        .await
        .unwrap();

    assert!(!workspace_root(&temp).join("main.rs").exists());
    let requests = provider.recorded_requests();
    let denial = requests[1].messages.last().unwrap().content.as_text().to_string();
    assert!(denial.contains("denied by policy"), "{denial}");
    assert!(!denial.contains("Use alternative tools"), "{denial}");
    assert!(denial.contains("do not produce the same result with a shell command"), "{denial}");
}
