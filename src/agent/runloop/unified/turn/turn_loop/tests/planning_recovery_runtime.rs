use super::planning_recovery::*;
use super::*;
use vtcode_core::exec::events::planning::{PlanningOutcome, PlanningRecoverySnapshot};

#[tokio::test]
async fn planning_recovery_displayed_retry_reaches_provider_and_persists_plan_before_approval() {
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.activate_planning_for_test();
    backing.activate_tool_free_recovery_for_test("Planning research guard reached.");
    let harness = backing.enable_harness_emitter();
    let requests = install_script(
        &mut backing,
        &[
            Reply::Empty,
            Reply::NativeToolCall,
            Reply::ApprovalOnly,
            Reply::RepairedDraft,
        ],
    );
    let mut modal = RecoveryModalFixture::new();
    let popup = modal.answer_displayed_options(vec![vec![PopupAnswer::Option(0)]], true);
    let mut history = retained_history();
    let mut ctx = backing.turn_loop_context();
    ctx.handle = &modal.handle;
    ctx.session = &mut modal.session;
    ctx.renderer = &mut modal.renderer;
    let outcome = run_turn_loop(&mut history, ctx).await.expect("retry from displayed popup");
    assert_eq!(popup.await.expect("popup interaction"), 1);
    assert_tool_free(&requests, 4);
    assert!(!outcome.plan_approved_execution_pending, "retry cannot approve implementation");
    assert!(outcome.turn_modified_files.is_empty());
    assert_eq!(outcome.turn_diagnostics.admitted_tool_calls, 0);
    let saved = checkpoints(&harness);
    let last = saved.last().expect("persisted repaired plan");
    assert_eq!(last.outcome, PlanningOutcome::AwaitingApproval);
    assert_eq!(last.cycle, 1);
    assert_eq!(last.requests_used, 1);
    assert!(
        last.best_draft
            .as_deref()
            .unwrap()
            .contains("python3 scripts/check_markdown.py")
    );
    assert!(
        events(&harness)
            .iter()
            .any(|event| matches!(event, ThreadEvent::PlanApprovalRequested(_)))
    );
}

#[tokio::test]
async fn planning_recovery_runtime_retry_answer_starts_one_cycle_without_approval() {
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.activate_planning_for_test();
    let harness = backing.enable_harness_emitter();
    let mut modal = RecoveryModalFixture::new();
    let popup = modal.answer_displayed_options(vec![vec![PopupAnswer::Option(0)]], false);
    let mut ctx = backing.turn_processing_context();
    ctx.plan_session.recovery = PlanningRecoverySnapshot {
        research_closed: false,
        ..exhausted_recovery_snapshot()
    };
    ctx.handle = &modal.handle;
    ctx.session = &mut modal.session;
    ctx.renderer = &mut modal.renderer;
    let outcome = ctx
        .await_planning_recovery_input("all three responses failed")
        .await
        .expect("runtime retry response");
    assert!(matches!(outcome, TurnHandlerOutcome::Continue));
    assert_eq!(ctx.plan_session.recovery.cycle, 1);
    assert_eq!(ctx.plan_session.recovery.requests_used, 0);
    assert!(ctx.plan_session.recovery.research_closed);
    assert_eq!(ctx.plan_session.recovery.best_draft.as_deref(), Some(RETAINED_DRAFT.trim()));
    assert!(!ctx.plan_session.recovery.model_selection_pending);
    assert_eq!(popup.await.expect("popup interaction"), 1);
    assert!(
        !events(&harness)
            .iter()
            .any(|event| matches!(event, ThreadEvent::PlanApprovalRequested(_)))
    );
}

#[tokio::test]
async fn planning_recovery_runtime_clarification_preserves_text_and_requires_explicit_research_choice() {
    for request_research in [false, true] {
        let mut backing = TestTurnProcessingBacking::new().await;
        backing.activate_planning_for_test();
        let harness = backing.enable_harness_emitter();
        let mut modal = RecoveryModalFixture::new();
        let popup = modal.answer_displayed_options(
            vec![
                vec![PopupAnswer::Option(1)],
                vec![
                    PopupAnswer::Text("Do not approve yet; the missing fact is the configured model endpoint."),
                    PopupAnswer::Option(usize::from(request_research)),
                ],
            ],
            false,
        );
        let mut ctx = backing.turn_processing_context();
        ctx.plan_session.recovery = exhausted_recovery_snapshot();
        ctx.handle = &modal.handle;
        ctx.session = &mut modal.session;
        ctx.renderer = &mut modal.renderer;
        let outcome = ctx
            .await_planning_recovery_input("draft needs clarification")
            .await
            .expect("runtime clarification response");
        assert!(matches!(outcome, TurnHandlerOutcome::Continue));
        assert_eq!(ctx.plan_session.recovery.cycle, 1);
        assert_eq!(ctx.plan_session.recovery.requests_used, 0);
        assert!(ctx.plan_session.recovery.research_closed);
        assert!(
            ctx.plan_session
                .recovery
                .latest_request
                .contains("Do not approve yet; the missing fact is the configured model endpoint.")
        );
        assert!(*ctx.auto_finish_planning_attempted, "clarification must not trigger plan approval");
        assert_eq!(ctx.plan_session.recovery.targeted_research.is_some(), request_research);
        assert_eq!(ctx.plan_session.recovery.evidence, ["retained public evidence"]);
        assert_eq!(popup.await.expect("clarification popup interaction"), 2);
        assert!(
            !events(&harness)
                .iter()
                .any(|event| matches!(event, ThreadEvent::PlanApprovalRequested(_)))
        );
    }
}

#[tokio::test]
async fn planning_recovery_runtime_model_answer_waits_for_explicit_picker_selection() {
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.activate_planning_for_test();
    let harness = backing.enable_harness_emitter();
    let mut modal = RecoveryModalFixture::new();
    let popup = modal.answer_displayed_options(vec![vec![PopupAnswer::Option(2)]], false);
    let mut ctx = backing.turn_processing_context();
    ctx.plan_session.recovery = PlanningRecoverySnapshot {
        research_closed: false,
        ..exhausted_recovery_snapshot()
    };
    ctx.handle = &modal.handle;
    ctx.session = &mut modal.session;
    ctx.renderer = &mut modal.renderer;
    let outcome = ctx
        .await_planning_recovery_input("provider returned no public content")
        .await
        .expect("model choice handoff");
    assert!(matches!(outcome, TurnHandlerOutcome::Break(TurnLoopResult::Blocked { .. })));
    assert_eq!(ctx.plan_session.recovery.outcome, PlanningOutcome::AwaitingInput);
    assert!(ctx.plan_session.recovery.model_selection_pending);
    assert!(ctx.plan_session.recovery.research_closed);
    assert_eq!(ctx.plan_session.recovery.requests_used, 3);
    assert_eq!(ctx.plan_session.recovery.cycle, 0);
    assert_eq!(popup.await.expect("model popup interaction"), 1);
    assert!(
        !events(&harness)
            .iter()
            .any(|event| matches!(event, ThreadEvent::PlanApprovalRequested(_)))
    );
}

#[tokio::test]
async fn planning_recovery_runtime_cancelled_or_unavailable_modal_stays_idle_without_showing_again() {
    for unavailable in [false, true] {
        let mut backing = TestTurnProcessingBacking::new().await;
        backing.activate_planning_for_test();
        let harness = backing.enable_harness_emitter();
        let mut modal = RecoveryModalFixture::new();
        if unavailable {
            drop(modal.events.take());
        } else {
            modal
                .events
                .as_ref()
                .expect("modal event sender")
                .send(InlineEvent::Transient(TransientEvent::Cancelled))
                .expect("cancel recovery modal");
        }
        let mut ctx = backing.turn_processing_context();
        ctx.plan_session.recovery = exhausted_recovery_snapshot();
        ctx.handle = &modal.handle;
        ctx.session = &mut modal.session;
        ctx.renderer = &mut modal.renderer;
        for _ in 0..2 {
            let outcome = ctx
                .await_planning_recovery_input("recovery exhausted")
                .await
                .expect("idle input handoff");
            assert!(matches!(outcome, TurnHandlerOutcome::Break(TurnLoopResult::Blocked { .. })));
            assert_eq!(ctx.plan_session.recovery.outcome, PlanningOutcome::AwaitingInput);
            assert_eq!(ctx.plan_session.recovery.requests_used, 3);
            assert_eq!(ctx.plan_session.recovery.cycle, 0);
            assert!(!ctx.plan_session.recovery.model_selection_pending);
        }
        assert_eq!(modal.wizard_count(), 1, "the same incident may present its input prompt only once");
        assert!(
            !events(&harness)
                .iter()
                .any(|event| matches!(event, ThreadEvent::PlanApprovalRequested(_)))
        );
    }
}
