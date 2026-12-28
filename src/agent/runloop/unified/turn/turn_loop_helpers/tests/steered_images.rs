use super::*;

async fn steer_image_path(vision: bool) -> (vtcode_core::llm::provider::Message, std::path::PathBuf) {
    let mut backing = TestTurnProcessingBacking::new().await;
    if vision {
        backing.set_provider(Box::new(VisionProvider));
    }
    let image = backing.workspace_path().join("Screenshot 1.png");
    std::fs::write(&image, b"\x89PNG\r\n\x1a\nfixture").expect("write image");
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    backing.set_steering_receiver(receiver);
    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new(format!("check '{}' too", image.display()))))
        .expect("queue steer");

    let mut history = Vec::new();
    let mut result = TurnLoopResult::Completed { plan_approved_execution_pending: false };
    handle_steering_messages(&mut backing.turn_loop_context(), &mut history, &mut result)
        .await
        .expect("apply steer");
    (history.pop().expect("steered message"), image)
}

struct VisionProvider;

#[async_trait::async_trait]
impl vtcode_core::llm::provider::LLMProvider for VisionProvider {
    fn name(&self) -> &str {
        "vision-stub"
    }

    fn supports_vision(&self, _model: &str) -> bool {
        true
    }

    async fn generate(
        &self,
        _request: vtcode_core::llm::provider::LLMRequest,
    ) -> Result<vtcode_core::llm::provider::LLMResponse, vtcode_core::llm::provider::LLMError> {
        Err(vtcode_core::llm::provider::LLMError::Provider {
            message: "steering never calls the provider".to_string(),
            metadata: None,
        })
    }

    fn supported_models(&self) -> Vec<String> {
        Vec::new()
    }

    fn validate_request(
        &self,
        _request: &vtcode_core::llm::provider::LLMRequest,
    ) -> Result<(), vtcode_core::llm::provider::LLMError> {
        Ok(())
    }
}

#[tokio::test]
async fn steered_image_path_attaches_the_image() {
    use vtcode_core::llm::provider::{ContentPart, MessageContent};

    let (message, _) = steer_image_path(true).await;
    let MessageContent::Parts(parts) = &message.content else {
        panic!("steered image must become a content part: {:?}", message.content);
    };
    let images = parts.iter().filter(|part| matches!(part, ContentPart::Image { .. })).count();
    assert_eq!(images, 1);
    assert!(message.content.as_text().contains("check"));
    assert!(
        message.metadata.as_ref().and_then(|metadata| metadata.intent_id()).is_some(),
        "recovery dedup needs the intent id"
    );
}

#[tokio::test]
async fn steered_image_path_stays_text_without_vision_support() {
    let (message, image) = steer_image_path(false).await;
    assert_eq!(message.content.as_text(), format!("check '{}' too", image.display()));
    assert!(matches!(message.content, vtcode_core::llm::provider::MessageContent::Text(_)));
}

/// Steer with an image that stays unreadable until `during` has finished, then
/// report the steered message, or `None` when steering never returned.
#[cfg(unix)]
async fn steer_with_a_stalled_image(
    during: impl AsyncFnOnce(
        &crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
        &crate::agent::runloop::unified::state::CtrlCState,
        &tokio::sync::Notify,
    ),
    release_before_steering_returns: bool,
) -> Option<vtcode_core::llm::provider::Message> {
    steer_goal_behind_a_stalled_image(during, release_before_steering_returns)
        .await
        .map(|(mut history, _)| history.remove(0))
}

/// Like [`steer_with_a_stalled_image`], with a goal activation queued behind the
/// steer. Reports the resulting history and the activation prompt.
#[cfg(unix)]
async fn steer_goal_behind_a_stalled_image(
    during: impl AsyncFnOnce(
        &crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker,
        &crate::agent::runloop::unified::state::CtrlCState,
        &tokio::sync::Notify,
    ),
    release_before_steering_returns: bool,
) -> Option<(Vec<vtcode_core::llm::provider::Message>, String)> {
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.set_provider(Box::new(VisionProvider));
    // Reading a pipe blocks until a writer opens it.
    let image = backing.workspace_path().join("stalled.png");
    let made = std::process::Command::new("mkfifo").arg(&image).status().expect("run mkfifo");
    assert!(made.success());
    let release = || std::fs::write(&image, b"\x89PNG\r\n\x1a\nfixture").expect("release the reader");
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    backing.set_steering_receiver(receiver);
    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new(format!("check '{}' too", image.display()))))
        .expect("queue steer");
    let activation = set_test_goal(&mut *backing.goal_tracker().lock().await);
    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new(activation.clone())))
        .expect("queue goal activation");

    let mut history = Vec::new();
    let mut result = TurnLoopResult::Completed { plan_approved_execution_pending: false };
    let returned = {
        let mut ctx = backing.turn_loop_context();
        let goal_tracker = ctx.goal_tracker.clone();
        let (ctrl_c_state, ctrl_c_notify) = (ctx.ctrl_c_state, ctx.ctrl_c_notify);
        let steering =
            tokio::time::timeout(Duration::from_secs(5), handle_steering_messages(&mut ctx, &mut history, &mut result));
        let (returned, ()) = tokio::join!(steering, async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            during(&goal_tracker, ctrl_c_state, ctrl_c_notify).await;
            if release_before_steering_returns {
                release();
            }
        });
        returned.is_ok()
    };
    if !release_before_steering_returns {
        release();
    }
    returned.then_some((history, activation))
}

#[cfg(unix)]
#[tokio::test]
async fn loading_a_steered_image_leaves_the_goal_tracker_free() {
    let mut free = false;
    let message = steer_with_a_stalled_image(async |tracker, _, _| free = tracker.try_lock().is_ok(), true).await;
    assert!(free, "the goal row and goal tools must not wait for an image");
    let content = message.expect("steering finishes once the image is readable").content;
    assert!(matches!(content, vtcode_core::llm::provider::MessageContent::Parts(_)), "{content:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_stops_waiting_for_a_steered_image() {
    let message = steer_with_a_stalled_image(
        async |_, state, notify| {
            state.request_local_cancel();
            notify.notify_one();
        },
        false,
    )
    .await
    .expect("a cancel must not wait for the image");
    assert!(message.content.as_text().starts_with("check '"), "the message itself is kept");
    assert!(matches!(message.content, vtcode_core::llm::provider::MessageContent::Text(_)));
}

#[cfg(unix)]
#[tokio::test]
async fn a_goal_cleared_while_an_image_loads_never_reaches_the_model() {
    for clear in [false, true] {
        let (history, activation) = steer_goal_behind_a_stalled_image(
            async |tracker, _, _| {
                if clear {
                    tracker.lock().await.clear();
                }
            },
            true,
        )
        .await
        .expect("steering finishes once the image is readable");
        let texts: Vec<_> = history.iter().map(|message| message.content.as_text().into_owned()).collect();
        assert!(texts[0].contains("check"), "the steer itself is kept: {texts:?}");
        assert_eq!(texts.contains(&activation), !clear, "clear={clear}: {texts:?}");
    }
}
