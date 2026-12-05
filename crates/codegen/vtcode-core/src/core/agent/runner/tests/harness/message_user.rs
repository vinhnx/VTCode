use super::*;

fn final_user_message_id(events: &[ThreadEvent]) -> Option<String> {
    events.iter().find_map(|event| match event {
        ThreadEvent::ItemCompleted(completed) => match &completed.item.details {
            ThreadItemDetails::UserMessage(message) if message.is_final => Some(completed.item.id.clone()),
            _ => None,
        },
        _ => None,
    })
}

fn single_mode_config() -> VTCodeConfig {
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    vt_cfg
}

#[tokio::test]
async fn final_message_user_post_completes_headless_task_without_another_request() {
    let temp = TempDir::new().expect("tempdir");
    let mut runner = Box::pin(make_runner(&temp, single_mode_config(), "thread-final-post")).await;
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(tools::MESSAGE_USER, json!({"text": "All done: tests pass.", "final": true})),
        text_response("should never be requested"),
    ]);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Answer", "final-post"), &[]))
        .await
        .expect("task result");

    assert_eq!(provider.recorded_requests().len(), 1, "the final post is the answer");
    assert_eq!(result.outcome, TaskOutcome::Success);
    let item_id = final_user_message_id(&result.thread_events).expect("final user message item");
    assert!(item_id.ends_with(":user_message"), "{item_id}");
    let completed = result
        .thread_events
        .iter()
        .find_map(|event| match event {
            ThreadEvent::TurnCompleted(completed) => Some(completed),
            _ => None,
        })
        .expect("turn completed");
    assert_eq!(completed.final_response_item_id.as_deref().map(String::as_str), Some(item_id.as_str()));
}

#[tokio::test]
async fn non_final_message_user_post_keeps_the_task_running() {
    let temp = TempDir::new().expect("tempdir");
    let mut runner = Box::pin(make_runner(&temp, single_mode_config(), "thread-progress-post")).await;
    let provider = RecordingQueuedProvider::new(vec![
        tool_call_response(tools::MESSAGE_USER, json!({"text": "Reading the config first."})),
        text_response("Done. The task is complete."),
    ]);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Answer", "progress-post"), &[]))
        .await
        .expect("task result");

    assert_eq!(provider.recorded_requests().len(), 2, "a progress post must not end the task");
    assert_eq!(final_user_message_id(&result.thread_events), None);
    assert!(result.thread_events.iter().any(|event| matches!(
        event,
        ThreadEvent::ItemCompleted(completed)
            if matches!(&completed.item.details, ThreadItemDetails::UserMessage(message) if !message.is_final)
    )));
}
