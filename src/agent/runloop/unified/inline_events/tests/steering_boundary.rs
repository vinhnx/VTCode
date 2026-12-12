use super::*;
use vtcode_core::core::agent::steering::FollowUpSteer;

use crate::agent::runloop::unified::state::CtrlCState;

#[test]
fn drop_cancelled_pending_intents_removes_tombstoned_steer_before_boundary_pop() {
    use vtcode_core::core::agent::runtime::RuntimeSteering;

    let state = CtrlCState::new();
    let mut steering = RuntimeSteering::default();
    let mut cancelled_steer = FollowUpSteer::new("edited back".to_string());
    cancelled_steer.client_id = Some(41);
    steering
        .admit_follow_up_steer(cancelled_steer)
        .expect("steer should be admitted");
    let mut live_steer = FollowUpSteer::new("still live".to_string());
    live_steer.client_id = Some(42);
    steering.admit_follow_up_steer(live_steer).expect("steer should be admitted");

    state.cancel_pending_steer(41, "edited back");
    state.drop_cancelled_pending_intents(&mut steering);

    let pending = steering.pending_follow_up_intents_snapshot();
    assert_eq!(pending.len(), 1, "only the tombstoned intent is dropped");
    assert_eq!(pending[0].client_id(), Some(42));
}

#[tokio::test]
async fn local_id_edit_after_steer_drain_tombstones_steer_not_queued_row() {
    let (handle, mut renderer) = renderer_with_handle();
    let (ctrl_c_state, _ctrl_c_notify) = ctrl_c_handles();
    let interrupts = InlineInterruptCoordinator::new(ctrl_c_state.as_ref());
    let mut ctrl_c_notice_displayed = false;
    let mut model_picker_state: Option<ModelPickerState> = None;
    let mut palette_state: Option<ActivePalette> = None;
    let mut config = runtime_config();
    let mut vt_cfg = None;
    let mut provider_client: Box<dyn uni::LLMProvider> = Box::new(DummyProvider);
    let session_bootstrap = SessionBootstrap::default();
    let mut header_context = vtcode_ui::tui::app::InlineHeaderContext::default();
    let mut history = Vec::<uni::Message>::new();
    let mut session_stats = SessionStats::default();
    let mut context_manager = ContextManager::default_for_test();
    let mut context = InlineEventContext::new(
        &mut renderer,
        &handle,
        interrupts,
        &mut ctrl_c_notice_displayed,
        &mut header_context,
        &mut model_picker_state,
        &mut palette_state,
        &mut config,
        &mut vt_cfg,
        &mut provider_client,
        &ctrl_c_state,
        &session_bootstrap,
        false,
        &mut history,
        &mut session_stats,
        &mut context_manager,
        "test-session",
        "test-thread",
        None,
        None,
    );
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        // Submit order during the turn: queued first, steer second (the
        // steer row is the last visible row, so it is the edit target).
        // The runloop drain pushes the queued row before it takes the
        // steer, so only drain-time stamps (take re-stamps the steer)
        // route this edit to the steer instead of the queued row.
        let (_steer, receipt) = FollowUpSteer::channel("steer text".to_string());
        let seq = ctrl_c_state.register_pending_steer(receipt, "steer text".into());
        queue.push("queued text".into(), None);
        assert!(ctrl_c_state.take_pending_steer(&"steer text".into()).is_some());

        let action = context
            .process_event(
                InlineEvent::EditQueue {
                    entry_id: Some("local-qe-optimistic".into()),
                    text: "steer text".into(),
                    target_is_steer: true,
                },
                &mut queue,
            )
            .await
            .expect("edit optimistic steer row");
        assert!(matches!(action, InlineLoopAction::Continue));
        assert!(ctrl_c_state.is_steer_cancelled(seq), "the steer row must be tombstoned by its own edit");
    }
    assert_eq!(queued_inputs.len(), 1, "the queued row must survive an edit of the steer row");

    // A rejected-steer fallback deferred before the edit lands must be
    // suppressed on the main task by the tombstone; without a tombstone
    // the same fallback queues exactly once.
    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        let cancelled_seq =
            ctrl_c_state.register_pending_steer(FollowUpSteer::channel("dropped".to_string()).1, "dropped".into());
        ctrl_c_state.cancel_pending_steer(cancelled_seq, "dropped");
        let action = context
            .process_event(
                InlineEvent::RejectedSteerFallback { seq: cancelled_seq, input: "dropped".into() },
                &mut queue,
            )
            .await
            .expect("cancelled fallback drains");
        assert!(matches!(action, InlineLoopAction::Continue));
        assert!(!queue.is_empty(), "the earlier queued row is still present");

        let live_seq = ctrl_c_state.register_pending_steer(FollowUpSteer::channel("kept".to_string()).1, "kept".into());
        let action = context
            .process_event(InlineEvent::RejectedSteerFallback { seq: live_seq, input: "kept".into() }, &mut queue)
            .await
            .expect("live fallback drains");
        assert!(matches!(action, InlineLoopAction::Continue));
    }
    assert_eq!(queued_inputs.len(), 2, "an untombstoned fallback queues exactly once");
}
