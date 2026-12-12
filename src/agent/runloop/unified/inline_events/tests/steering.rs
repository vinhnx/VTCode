use super::*;
use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteerRejection};

use crate::agent::runloop::unified::state::CtrlCState;

/// Register an already-accepted live steer the way the UI callback would.
fn accept_steer(state: &Arc<CtrlCState>, text: &str) {
    let (steer, receipt) = FollowUpSteer::channel(text.to_string());
    state.register_pending_steer(receipt, text.to_string().into());
    steer.resolve(SteerOutcome::Accepted { intent_id: format!("intent-{text}") });
}

#[tokio::test]
async fn steering_events_are_passive_in_idle_loop() {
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
        for event in [
            InlineEvent::Pause,
            InlineEvent::Resume,
            InlineEvent::Steer("keep going".into()),
            InlineEvent::GoalCommand("/goal status".into()),
        ] {
            let action = context.process_event(event, &mut queue).await.expect("process steering event");
            assert!(matches!(action, InlineLoopAction::Continue));
        }
    }

    // Undelivered steers fall through to the durable queue so the message is
    // processed once the agent is ready instead of vanishing.
    assert_eq!(queued_inputs.len(), 1);
    assert_eq!(queued_inputs.front().map(|q| q.input.text.as_str()), Some("keep going"));
}
#[tokio::test]
async fn steered_input_already_delivered_is_not_queued_twice() {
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
        // Simulate the UI callback handing this steer to the live channel and
        // the runtime admitting it.
        accept_steer(&ctrl_c_state, "already steered");
        let action = context
            .process_event(InlineEvent::Steer("already steered".into()), &mut queue)
            .await
            .expect("process delivered steer");
        assert!(matches!(action, InlineLoopAction::Continue));

        // A subsequent undelivered steer must still queue.
        let action = context
            .process_event(InlineEvent::Steer("needs queue".into()), &mut queue)
            .await
            .expect("process undelivered steer");
        assert!(matches!(action, InlineLoopAction::Continue));
    }
    // Only the undelivered steer landed in the queue.
    assert_eq!(queued_inputs.len(), 1);
    assert_eq!(queued_inputs.front().map(|q| q.input.text.as_str()), Some("needs queue"));
}
#[tokio::test]
async fn rapid_delivered_steers_are_not_double_queued() {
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
        // Both steers are delivered to the live channel before the runloop
        // drains either event — the common rapid-influx ordering.
        accept_steer(&ctrl_c_state, "steer one");
        accept_steer(&ctrl_c_state, "steer two");
        for text in ["steer one", "steer two"] {
            let action = context
                .process_event(InlineEvent::Steer(text.into()), &mut queue)
                .await
                .expect("process delivered steer");
            assert!(matches!(action, InlineLoopAction::Continue));
        }
    }
    assert!(
        queued_inputs.is_empty(),
        "burst of delivered steers must not fall through to the queue, got {queued_inputs:?}"
    );
}
#[tokio::test]
async fn rejected_steer_falls_back_to_the_inline_queue_exactly_once() {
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
        let (steer, receipt) = FollowUpSteer::channel("needs fallback".to_string());
        ctrl_c_state.register_pending_steer(receipt, "needs fallback".to_string().into());
        // The runtime rejected the live handoff.
        steer.reject(SteerRejection::QueueFull);
        let action = context
            .process_event(InlineEvent::Steer("needs fallback".into()), &mut queue)
            .await
            .expect("process rejected steer");
        assert!(matches!(action, InlineLoopAction::Continue));
        // Not queued inline; the receipt resolution defers a QueueSubmit.
        assert!(queued_inputs.is_empty());
    }
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(
        ctrl_c_state.pending_steer_snapshots().is_empty(),
        "a rejected steer must retire its pending row before falling back to the queue"
    );
    assert!(handle.has_deferred_event(), "a rejected live steer must fall through to the queue once");
}

#[tokio::test]
async fn steer_with_attachments_restores_full_draft_and_continues() {
    let (handle, mut commands, mut renderer) = renderer_with_handle_and_commands();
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
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    let first_attachment = ContentPart::image("first-image", "image/png");
    let second_attachment = ContentPart::image("second-image", "image/png");
    let input = SubmittedInput::new("keep going", vec![first_attachment.clone(), second_attachment.clone()]);
    let action = context
        .process_event(InlineEvent::Steer(input.clone()), &mut queue)
        .await
        .expect("process steer with attachment");

    assert!(matches!(action, InlineLoopAction::Continue));
    let mut restored_draft = false;
    let mut warning_rendered = false;
    while let Ok(command) = commands.try_recv() {
        if let InlineCommand::Diagnostic(diagnostic) = &command
            && diagnostic
                .summary
                .contains("Live steering supports text only. Remove image attachments before steering.")
        {
            warning_rendered = true;
        }
        if let InlineCommand::RestoreInputDraft(restored_input) = command {
            assert_eq!(restored_input.text, "keep going");
            assert_eq!(restored_input.attachments, vec![first_attachment.clone(), second_attachment.clone()]);
            assert_eq!(restored_input, input);
            restored_draft = true;
        }
    }
    assert!(warning_rendered);
    assert!(restored_draft);
}
#[tokio::test]
async fn process_latest_queued_event_primes_newest_queue_priority() {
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
    let mut queued_inputs = VecDeque::from([
        QueuedInput::new("first".into(), Some("duck".to_string())),
        QueuedInput::new("latest".into(), Some("builder".to_string())),
    ]);
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    let action = context
        .process_event(InlineEvent::ProcessLatestQueued, &mut queue)
        .await
        .expect("process latest queued");

    assert!(matches!(action, InlineLoopAction::Continue));
    assert!(prefer_latest_once);
}

#[test]
fn duplicate_text_pending_steers_retire_by_identity_not_text() {
    let state = CtrlCState::new();
    let (_first, first_receipt) = FollowUpSteer::channel("same".into());
    let (_second, second_receipt) = FollowUpSteer::channel("same".into());
    let seq_first = state.register_pending_steer(first_receipt, "same".into());
    let seq_second = state.register_pending_steer(second_receipt, "same".into());
    assert_ne!(seq_first, seq_second);

    // Each Steer event takes the oldest untaken match: two identical
    // submissions pair with the two receipts in order, and a third take
    // finds nothing left to hand out.
    assert_eq!(state.take_pending_steer(&"same".into()).map(|taken| taken.seq), Some(seq_first));
    assert_eq!(state.take_pending_steer(&"same".into()).map(|taken| taken.seq), Some(seq_second));
    assert!(
        state.take_pending_steer(&"same".into()).is_none(),
        "a taken receipt must never be handed to a second watcher"
    );

    assert!(state.remove_pending_steer(seq_first));
    assert_eq!(state.pending_steer_snapshots().len(), 1, "retiring one duplicate must keep the other row");

    // An unrelated Steer event must never steal another row's receipt.
    let (_third, third_receipt) = FollowUpSteer::channel("other".into());
    state.register_pending_steer(third_receipt, "other".into());
    assert!(state.take_pending_steer(&"unrelated".into()).is_none());
}

#[test]
fn same_text_pending_steers_pair_by_full_input_not_text() {
    let state = CtrlCState::new();
    let (_plain, plain_receipt) = FollowUpSteer::channel("same".into());
    let (_batchable, batchable_receipt) = FollowUpSteer::channel("same".into());
    let plain_input: SubmittedInput = "same".into();
    let batchable_input = plain_input.clone().batchable();
    let seq_plain = state.register_pending_steer(plain_receipt, plain_input);
    let seq_batchable = state.register_pending_steer(batchable_receipt, batchable_input.clone());

    // The batchable event must pair with its own receipt even though the
    // plain registration is older and carries the same text.
    assert_eq!(state.take_pending_steer(&batchable_input).map(|taken| taken.seq), Some(seq_batchable));
    assert_eq!(state.take_pending_steer(&"same".into()).map(|taken| taken.seq), Some(seq_plain));
}

#[tokio::test]
async fn accepted_steer_row_stays_visible_until_application_retires_it() {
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
    let seq: u64;
    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        let (steer, receipt) = FollowUpSteer::channel("keep going".to_string());
        seq = ctrl_c_state.register_pending_steer(receipt, "keep going".into());
        steer.resolve(SteerOutcome::Accepted { intent_id: "intent-keep-going".to_string() });
        let action = context
            .process_event(InlineEvent::Steer("keep going".into()), &mut queue)
            .await
            .expect("process accepted steer");
        assert!(matches!(action, InlineLoopAction::Continue));
        assert!(queued_inputs.is_empty(), "an accepted steer must not also enter the queue");
    }
    // Acceptance alone does not retire the row: it stays visible while the
    // steer waits to apply after the current tool call.
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let texts: Vec<String> = ctrl_c_state
        .pending_steer_snapshots()
        .into_iter()
        .map(|(_, entry)| entry.label)
        .collect();
    assert_eq!(texts, vec!["keep going".to_string()]);

    // Application at the steering boundary retires the row by identity.
    // The event was already processed here, so retirement removes outright.
    assert!(ctrl_c_state.retire_pending_steer_row(seq));
    assert!(ctrl_c_state.pending_steer_snapshots().is_empty());
    assert!(ctrl_c_state.take_pending_steer(&"keep going".into()).is_none());
}

#[test]
fn retired_row_keeps_pairing_record_for_its_buffered_event() {
    let state = CtrlCState::new();
    let (steer, receipt) = FollowUpSteer::channel("slow drain".into());
    let seq = state.register_pending_steer(receipt, "slow drain".into());
    steer.resolve(SteerOutcome::Accepted { intent_id: "intent-slow".to_string() });

    // The intent entered history while its Steer event was still buffered:
    // the row leaves the visible list but the entry stays for pairing.
    assert!(state.retire_pending_steer_row(seq));
    assert!(state.pending_steer_snapshots().is_empty());
    assert!(state.newest_pending_steer("slow drain").is_none());

    // The stale event still pairs (instead of falling through to the queue
    // and delivering twice) and completes the record silently.
    let taken = state.take_pending_steer(&"slow drain".into()).expect("stale event must pair");
    assert_eq!(taken.seq, seq);
    assert!(taken.row_retired);
    assert!(state.remove_pending_steer(seq));
    assert!(state.take_pending_steer(&"slow drain".into()).is_none());
}

#[test]
fn turn_prep_abandon_keeps_admitted_taken_and_retired_rows() {
    let state = CtrlCState::new();
    let (_a, receipt_a) = FollowUpSteer::channel("admitted".into());
    let seq_a = state.register_pending_steer(receipt_a, "admitted".into());
    state.mark_pending_steer_accepted(seq_a, "intent-a");
    let (_b, receipt_b) = FollowUpSteer::channel("never admitted".into());
    state.register_pending_steer(receipt_b, "never admitted".into());
    let (_c, receipt_c) = FollowUpSteer::channel("watcher owned".into());
    let _seq_c = state.register_pending_steer(receipt_c, "watcher owned".into());
    assert!(state.take_pending_steer(&"watcher owned".into()).is_some());
    let (_d, receipt_d) = FollowUpSteer::channel("delivered".into());
    let seq_d = state.register_pending_steer(receipt_d, "delivered".into());
    state.retire_pending_steer_row(seq_d);
    // Admitted by the runtime but not yet marked: its Steer event has not
    // drained, so no watcher has recorded an intent id. Turn prep learns
    // about it only from the runtime pending snapshot seqs.
    let (_e, receipt_e) = FollowUpSteer::channel("admitted unmarked".into());
    let seq_e = state.register_pending_steer(receipt_e, "admitted unmarked".into());

    state.abandon_unadmitted_pending_steers(&[seq_e], seq_d);

    // Only the unprocessed, never-admitted row is retired as a pairing
    // record: its event still pairs on drain (row_retired) so the
    // rejection watcher routes it to the queue exactly once.
    let abandoned = state
        .take_pending_steer(&"never admitted".into())
        .expect("abandoned row must remain pair-able for its buffered event");
    assert!(abandoned.row_retired);
    let texts: Vec<String> = state
        .pending_steer_snapshots()
        .into_iter()
        .map(|(_, entry)| entry.label)
        .collect();
    assert_eq!(
        texts,
        vec![
            "admitted".to_string(),
            "watcher owned".to_string(),
            "admitted unmarked".to_string()
        ]
    );
    // The admitted row keeps its receipt for its buffered event, and the
    // retired pairing record is untouched.
    assert_eq!(state.take_pending_steer(&"admitted".into()).map(|taken| taken.seq), Some(seq_a));
    assert_eq!(
        state.take_pending_steer(&"admitted unmarked".into()).map(|taken| taken.seq),
        Some(seq_e),
        "an admitted-but-unmarked row must survive abandonment so its stale event pairs instead of re-queueing"
    );
    assert_eq!(state.take_pending_steer(&"delivered".into()).map(|taken| taken.seq), Some(seq_d));
    // The watcher-owned entry survived (visible in the snapshot above);
    // its receipt stays taken.
    assert!(state.take_pending_steer(&"watcher owned".into()).is_none());
}

#[tokio::test]
async fn edit_queue_retires_the_newest_visible_row() {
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
        queue.push("queued older".into(), None);
        let (_steer, receipt) = FollowUpSteer::channel("steered newer".to_string());
        let seq = ctrl_c_state.register_pending_steer(receipt, "steered newer".into());

        let action = context
            .process_event(
                InlineEvent::EditQueue {
                    entry_id: Some(crate::agent::runloop::unified::state::steer_entry_id(seq)),
                    text: "steered newer".into(),
                    target_is_steer: true,
                },
                &mut queue,
            )
            .await
            .expect("edit steer row");
        assert!(matches!(action, InlineLoopAction::Continue));
        assert!(ctrl_c_state.is_steer_cancelled(seq), "editing a steer row must tombstone its intent");
        assert!(ctrl_c_state.pending_steer_snapshots().is_empty());
    }
    assert_eq!(queued_inputs.len(), 1, "editing the steer row must not pop a queued message");
    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        let action = context
            .process_event(
                InlineEvent::EditQueue {
                    entry_id: None,
                    text: "queued older".into(),
                    target_is_steer: false,
                },
                &mut queue,
            )
            .await
            .expect("edit queued row");
        assert!(matches!(action, InlineLoopAction::Continue));
    }
    assert!(queued_inputs.is_empty(), "editing the queued row removes exactly that row");
}

#[tokio::test]
async fn edit_queue_acknowledged_id_miss_never_falls_back_to_text() {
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
        queue.push("same text".into(), None);
        let (_steer, receipt) = FollowUpSteer::channel("same text".to_string());
        let seq = ctrl_c_state.register_pending_steer(receipt, "same text".into());

        // The popped row carried an acknowledged id whose entry already
        // dispatched before this gesture drained. Text fallback would
        // happily remove the queued duplicate or cancel this steer.
        let action = context
            .process_event(
                InlineEvent::EditQueue {
                    entry_id: Some("qe-already-dispatched".into()),
                    text: "same text".into(),
                    target_is_steer: false,
                },
                &mut queue,
            )
            .await
            .expect("edit with stale acknowledged id");
        assert!(matches!(action, InlineLoopAction::Continue));
        assert!(!ctrl_c_state.is_steer_cancelled(seq), "a stale ack id must not tombstone the live steer");
        assert_eq!(ctrl_c_state.pending_steer_snapshots().len(), 1, "the live steer row must survive");
    }
    assert_eq!(queued_inputs.len(), 1, "a stale ack id must not delete the same-text queued row");
}

#[test]
fn pending_steer_registry_rejects_registration_past_its_bound() {
    let state = CtrlCState::new();
    for _ in 0..vtcode_ui::tui::queue::MAX_QUEUED_INPUTS {
        let (_steer, receipt) = FollowUpSteer::channel("burst".into());
        assert_ne!(state.register_pending_steer(receipt, "burst".into()), 0);
    }
    let (_steer, receipt) = FollowUpSteer::channel("burst".into());
    assert_eq!(
        state.register_pending_steer(receipt, "burst".into()),
        0,
        "seq 0 must signal the caller to skip the live handoff past the bound"
    );
}

#[tokio::test]
async fn stale_steer_event_after_delivery_completes_silently() {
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

    // The intent entered history while its Steer event was still buffered
    // (events never drain mid-turn): the row retires but the pairing
    // record stays.
    let (steer, receipt) = FollowUpSteer::channel("already applied".to_string());
    let seq = ctrl_c_state.register_pending_steer(receipt, "already applied".into());
    steer.resolve(SteerOutcome::Accepted { intent_id: "intent-applied".to_string() });
    assert!(ctrl_c_state.retire_pending_steer_row(seq));
    assert!(ctrl_c_state.pending_steer_snapshots().is_empty());

    // The stale event pairs with the retired record and completes
    // silently: no queue fallback, no deferred event, no double delivery.
    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        let action = context
            .process_event(InlineEvent::Steer("already applied".into()), &mut queue)
            .await
            .expect("process stale steer");
        assert!(matches!(action, InlineLoopAction::Continue));
    }
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(queued_inputs.is_empty(), "a delivered steer must not fall through to the queue");
    assert!(!handle.has_deferred_event(), "a delivered steer must not defer a queue fallback");
    assert!(ctrl_c_state.take_pending_steer(&"already applied".into()).is_none());
}

#[tokio::test]
async fn cancelled_steer_rejection_stays_silent() {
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

    // The event drains first (watcher pends on the unresolved receipt),
    // then the user edits the row back into the composer.
    let (steer, receipt) = FollowUpSteer::channel("changed mind".to_string());
    let seq = ctrl_c_state.register_pending_steer(receipt, "changed mind".into());
    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        let action = context
            .process_event(InlineEvent::Steer("changed mind".into()), &mut queue)
            .await
            .expect("process steer");
        assert!(matches!(action, InlineLoopAction::Continue));
    }
    assert!(ctrl_c_state.cancel_pending_steer(seq, "changed mind"));
    assert!(ctrl_c_state.pending_steer_snapshots().is_empty());

    // A later rejection must not re-queue the cancelled message.
    steer.reject(SteerRejection::TurnClosing);
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(queued_inputs.is_empty(), "a cancelled steer must not enter the queue");
    assert!(!handle.has_deferred_event(), "a cancelled steer must not defer a queue fallback");
}
