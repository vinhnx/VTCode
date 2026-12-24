use super::*;
use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteeringMessage};

#[tokio::test]
async fn steer_arriving_during_the_final_response_is_applied_and_admits_another_request() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (steer, receipt) = FollowUpSteer::channel("one more thing".to_string());
    sender.send(SteeringMessage::FollowUpInput(steer)).expect("in-flight steer");
    backing.set_steering_receiver(receiver);

    let (admitted, outcome, steered, carries_intent) = {
        let mut ctx = backing.turn_processing_context();
        let admitted = ctx.finalize_steering_before_completion().await.expect("final steering drain");
        let outcome = receipt.await.expect("receipt resolved at the final boundary");
        let intent_id = match &outcome {
            SteerOutcome::Accepted { intent_id } => intent_id.clone(),
            other => panic!("a steer received before the drain must be accepted, got {other:?}"),
        };
        let steered: Vec<String> = ctx
            .working_history
            .iter()
            .filter(|message| message.role == uni::MessageRole::User)
            .map(|message| message.content.as_text().into_owned())
            .collect();
        let carries_intent = ctx.working_history.iter().any(|message| {
            message.metadata.as_ref().and_then(|metadata| metadata.intent_id()) == Some(intent_id.as_str())
        });
        (admitted, outcome, steered, carries_intent)
    };

    assert!(admitted, "the final drain must report a steer so the turn continues");
    assert!(matches!(outcome, SteerOutcome::Accepted { .. }));
    assert_eq!(steered, vec!["one more thing".to_string()]);
    assert!(carries_intent, "the admitted steer must reach model history with its intent identity");

    // Admission is closed atomically with the final drain: a later arrival is
    // rejected instead of being stranded in the channel.
    let (late_steer, late_receipt) = FollowUpSteer::channel("too late".to_string());
    sender.send(SteeringMessage::FollowUpInput(late_steer)).expect("late steer");
    let mut ctx = backing.turn_processing_context();
    assert!(!ctx.finalize_steering_before_completion().await.expect("second final drain"));
    assert_eq!(
        late_receipt.await.expect("late receipt resolved"),
        SteerOutcome::Rejected {
            reason: vtcode_core::core::agent::steering::SteerRejection::TurnClosing
        }
    );
}

#[tokio::test]
async fn steer_arriving_during_final_goal_validation_is_rejected() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (first, first_receipt) = FollowUpSteer::channel("first".to_string());
    sender.send(SteeringMessage::FollowUpInput(first)).expect("initial steer");
    backing.set_steering_receiver(receiver);
    let tracker = backing.goal_tracker().clone().lock_owned().await;
    let (late, late_receipt) = FollowUpSteer::channel("late".to_string());

    let admitted = {
        let mut ctx = backing.turn_processing_context();
        let (admitted, ()) = tokio::join!(ctx.finalize_steering_before_completion(), async {
            assert!(matches!(first_receipt.await.expect("initial receipt"), SteerOutcome::Accepted { .. }));
            sender.send(SteeringMessage::FollowUpInput(late)).expect("late steer");
            drop(tracker);
        });
        assert!(admitted.as_ref().expect("final drain"), "the initial steer must continue the turn");
        assert_eq!(
            ctx.working_history
                .iter()
                .filter(|message| message.role == uni::MessageRole::User)
                .count(),
            1
        );
        admitted.expect("final drain result")
    };
    assert!(admitted);
    assert_eq!(
        late_receipt.await.expect("late receipt"),
        SteerOutcome::Rejected {
            reason: vtcode_core::core::agent::steering::SteerRejection::TurnClosing
        }
    );
    assert_eq!(backing.pending_follow_up_intents_snapshot().len(), 1);
}

#[tokio::test]
async fn stop_arriving_during_final_goal_validation_is_not_discarded() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (first, first_receipt) = FollowUpSteer::channel("first".to_string());
    sender.send(SteeringMessage::FollowUpInput(first)).expect("initial steer");
    backing.set_steering_receiver(receiver);
    let tracker = backing.goal_tracker().clone().lock_owned().await;

    let admitted = {
        let mut ctx = backing.turn_processing_context();
        let (admitted, ()) = tokio::join!(ctx.finalize_steering_before_completion(), async {
            assert!(matches!(first_receipt.await.expect("initial receipt"), SteerOutcome::Accepted { .. }));
            sender.send(SteeringMessage::SteerStop).expect("stop during validation");
            drop(tracker);
        });
        assert!(admitted.expect("final drain"), "the stop must request another boundary");
        ctx.runtime_steering.has_deferred_control_interrupt()
    };
    assert!(admitted);
}

#[tokio::test]
async fn final_drain_stop_rejects_same_batch_follow_up() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (steer, receipt) = FollowUpSteer::channel("outranked".to_string());
    sender.send(SteeringMessage::FollowUpInput(steer)).expect("queue follow-up");
    sender.send(SteeringMessage::SteerStop).expect("queue stop");
    backing.set_steering_receiver(receiver);
    let mut ctx = backing.turn_processing_context();
    assert!(ctx.finalize_steering_before_completion().await.expect("final steering drain"));
    assert_eq!(
        receipt.await.expect("receipt"),
        SteerOutcome::Rejected {
            reason: vtcode_core::core::agent::steering::SteerRejection::CancellationPrecedence
        }
    );
}

#[tokio::test]
async fn validation_drain_stop_rejects_same_batch_follow_up() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (first, first_receipt) = FollowUpSteer::channel("first".to_string());
    sender.send(SteeringMessage::FollowUpInput(first)).expect("initial steer");
    backing.set_steering_receiver(receiver);
    let tracker = backing.goal_tracker().clone().lock_owned().await;
    let (late, late_receipt) = FollowUpSteer::channel("late".to_string());

    let admitted = {
        let mut ctx = backing.turn_processing_context();
        let (admitted, ()) = tokio::join!(ctx.finalize_steering_before_completion(), async {
            assert!(matches!(first_receipt.await.expect("initial receipt"), SteerOutcome::Accepted { .. }));
            sender.send(SteeringMessage::FollowUpInput(late)).expect("late steer");
            sender.send(SteeringMessage::SteerStop).expect("late stop");
            drop(tracker);
        });
        admitted.expect("final drain")
    };
    assert!(admitted);
    assert_eq!(
        late_receipt.await.expect("late receipt"),
        SteerOutcome::Rejected {
            reason: vtcode_core::core::agent::steering::SteerRejection::CancellationPrecedence
        }
    );
}

#[tokio::test]
async fn no_steer_at_the_final_boundary_leaves_history_untouched() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::Resume).expect("unrelated control message");
    backing.set_steering_receiver(receiver);

    let (admitted, empty) = {
        let mut ctx = backing.turn_processing_context();
        let admitted = ctx.finalize_steering_before_completion().await.expect("final steering drain");
        (admitted, ctx.working_history.is_empty())
    };
    assert!(!admitted);
    assert!(empty);
}

#[tokio::test]
async fn channel_stop_at_the_final_boundary_requests_another_boundary() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::SteerStop).expect("channel stop");
    backing.set_steering_receiver(receiver);
    let mut ctx = backing.turn_processing_context();
    assert!(ctx.finalize_steering_before_completion().await.expect("final steering drain"));
    assert!(ctx.runtime_steering.has_deferred_control_interrupt());
}

#[tokio::test]
async fn deferred_stop_requests_another_boundary_before_completion() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::SteerStop).expect("deferred stop");
    backing.set_steering_receiver(receiver);

    let mut ctx = backing.turn_processing_context();
    ctx.runtime_steering.pump_steering_while_blocked().await;
    assert!(ctx.finalize_steering_before_completion().await.expect("final steering drain"));
    assert!(ctx.runtime_steering.has_deferred_control_interrupt());
    assert_eq!(ctx.runtime_steering.take_deferred_control_messages().len(), 1);
}

#[tokio::test]
async fn deferred_stop_is_cancelled_by_final_boundary_handler() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::SteerStop).expect("deferred stop");
    backing.set_steering_receiver(receiver);
    let mut ctx = backing.turn_processing_context();
    ctx.runtime_steering.pump_steering_while_blocked().await;
    let mut result = TurnLoopResult::Completed { plan_approved_execution_pending: false };
    let interrupted = {
        let (mut loop_ctx, working_history) = ctx.as_turn_loop_context_with_history();
        crate::agent::runloop::unified::turn::turn_loop_helpers::handle_steering_messages(
            &mut loop_ctx,
            working_history,
            &mut result,
        )
        .await
        .expect("handle final deferred stop")
    };
    assert!(interrupted);
    assert!(matches!(result, TurnLoopResult::Cancelled));
}

#[tokio::test]
async fn deferred_stop_cancels_early_planning_clarifying_question() {
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.activate_planning_for_test();
    backing.activate_tool_free_recovery_for_test("steering regression");
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::SteerStop).expect("deferred stop");
    backing.set_steering_receiver(receiver);
    let mut ctx = backing.turn_processing_context();
    assert!(ctx.consume_recovery_pass());
    ctx.runtime_steering.pump_steering_while_blocked().await;

    let outcome = ctx
        .handle_text_response("Which file should I inspect?".to_string(), Vec::new(), None, None, false)
        .await
        .expect("early planning response");
    assert!(matches!(outcome, TurnHandlerOutcome::Break(TurnLoopResult::Cancelled)));
}

#[tokio::test]
async fn deferred_stop_cancels_final_text_response() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::SteerStop).expect("deferred stop");
    backing.set_steering_receiver(receiver);
    let mut ctx = backing.turn_processing_context();
    ctx.runtime_steering.pump_steering_while_blocked().await;

    let outcome = ctx
        .handle_text_response("done".to_string(), Vec::new(), None, None, false)
        .await
        .expect("final text response");
    assert!(matches!(outcome, TurnHandlerOutcome::Break(TurnLoopResult::Cancelled)));
}

#[tokio::test]
async fn stop_during_final_validation_is_caught_by_late_drain_loop() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (mut steer, receipt) = FollowUpSteer::channel("cancelled".to_string());
    steer.client_id = Some(7);
    sender
        .send(SteeringMessage::FollowUpInput(steer))
        .expect("queue cancelled steer");
    backing.set_steering_receiver(receiver);
    backing.turn_loop_context().ctrl_c_state.cancel_pending_steer(7, "cancelled");
    let tracker = backing.goal_tracker().clone().lock_owned().await;
    let mut ctx = backing.turn_processing_context();

    let (outcome, ()) =
        tokio::join!(ctx.handle_text_response("done".to_string(), Vec::new(), None, None, false), async {
            assert!(matches!(receipt.await.expect("steer receipt"), SteerOutcome::Accepted { .. }));
            sender.send(SteeringMessage::SteerStop).expect("stop during validation");
            drop(tracker);
        });
    let outcome = outcome.expect("final text response");
    assert!(matches!(outcome, TurnHandlerOutcome::Break(TurnLoopResult::Cancelled)));
}

#[tokio::test]
async fn deferred_stop_cancels_plan_response_before_approval() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::SteerStop).expect("deferred stop");
    backing.set_steering_receiver(receiver);
    let mut ctx = backing.turn_processing_context();
    ctx.runtime_steering.pump_steering_while_blocked().await;

    let outcome = ctx
        .handle_text_response(String::new(), Vec::new(), None, Some("plan".to_string()), false)
        .await
        .expect("final plan response");
    assert!(matches!(outcome, TurnHandlerOutcome::Break(TurnLoopResult::Cancelled)));
}

#[tokio::test]
async fn settled_deferred_pause_resume_does_not_block_completion() {
    let mut backing = TestTurnProcessingBacking::new().await;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(SteeringMessage::Pause).expect("deferred pause");
    sender.send(SteeringMessage::Resume).expect("deferred resume");
    backing.set_steering_receiver(receiver);

    let mut ctx = backing.turn_processing_context();
    ctx.runtime_steering.pump_steering_while_blocked().await;
    assert!(!ctx.finalize_steering_before_completion().await.expect("final steering drain"));
    assert!(ctx.runtime_steering.take_deferred_control_messages().is_empty());
}
