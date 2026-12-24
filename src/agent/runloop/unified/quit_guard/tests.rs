use super::*;
use vtcode_ui::tui::app::TransientRequest;

fn list_request(assessment: &QuitAssessment) -> ListOverlayRequest {
    match quit_confirm_request(assessment) {
        TransientRequest::List(request) => request,
        other => panic!("expected list overlay, got {other:?}"),
    }
}

#[test]
fn idle_assessment_needs_no_confirmation() {
    assert!(!QuitAssessment::Known(QuitWorkSummary::default()).needs_confirmation());
}

#[test]
fn each_work_kind_needs_confirmation() {
    for summary in [
        QuitWorkSummary { active_turn: true, ..Default::default() },
        QuitWorkSummary { delegated_agents: 1, ..Default::default() },
        QuitWorkSummary { background_agents: 2, ..Default::default() },
        QuitWorkSummary { exec_sessions: 1, ..Default::default() },
        QuitWorkSummary { queued_inputs: 1, ..Default::default() },
    ] {
        assert!(QuitAssessment::Known(summary).needs_confirmation(), "{summary:?}");
    }
    assert!(QuitAssessment::Unknown { reason: "probe failed".into() }.needs_confirmation());
}

#[test]
fn dialog_defaults_to_stay_and_names_every_kind() {
    let assessment = QuitAssessment::Known(QuitWorkSummary {
        active_turn: true,
        delegated_agents: 2,
        background_agents: 1,
        exec_sessions: 65,
        exec_truncated: true,
        queued_inputs: 3,
    });
    let request = list_request(&assessment);
    assert_eq!(
        request.selected,
        Some(InlineListSelection::ConfigAction(QUIT_STAY_ACTION.into())),
        "safe default must be Stay"
    );
    let body = request.lines.join("\n");
    assert!(body.contains("active turn"), "{body}");
    assert!(body.contains("2 delegated agents"), "{body}");
    assert!(body.contains("1 background agent"), "{body}");
    assert!(body.contains("64+ command sessions"), "{body}");
    assert!(body.contains("3 queued inputs will be discarded"), "{body}");
    assert!(body.contains("may be lost"), "{body}");
}

#[test]
fn dialog_reports_large_non_exec_counts_without_false_cap() {
    let queued = vtcode_ui::tui::queue::MAX_QUEUED_INPUTS;
    let assessment = QuitAssessment::Known(QuitWorkSummary {
        delegated_agents: QUIT_EXEC_PROBE_CAP + 1,
        background_agents: QUIT_EXEC_PROBE_CAP + 2,
        queued_inputs: queued,
        ..Default::default()
    });
    let body = list_request(&assessment).lines.join("\n");
    assert!(body.contains("65 delegated agents"), "{body}");
    assert!(body.contains("66 background agents"), "{body}");
    assert!(body.contains(&format!("{queued} queued inputs")), "{body}");
}

#[test]
fn unknown_dialog_warns_instead_of_claiming_idle() {
    let request = list_request(&QuitAssessment::Unknown { reason: "boom".into() });
    let body = request.lines.join("\n");
    assert!(body.contains("could not confirm"), "{body}");
}

#[test]
fn gate_request_confirm_stay_and_stale_generation() {
    let state = CtrlCState::new();
    let QuitIntent::Requested { generation } = state.request_quit_intent() else {
        panic!("first intent must be a fresh request");
    };
    assert!(state.is_quit_pending());
    assert!(!state.is_exit_requested(), "pending intent must not latch exit");
    assert_eq!(state.request_quit_intent(), QuitIntent::AlreadyPending { generation }, "repeated intents coalesce");
    assert!(state.cancel_quit(generation), "Stay releases the intent");
    assert!(!state.is_quit_requested());
    assert!(!state.confirm_quit(generation), "stale generation cannot commit after Stay");
    assert!(!state.is_exit_requested());

    let QuitIntent::Requested { generation: next } = state.request_quit_intent() else {
        panic!("requit must be a fresh request");
    };
    assert_ne!(next, generation, "generations are never reused");
    assert!(state.confirm_quit(next));
    assert!(state.is_exit_requested(), "confirmation is the commit point");
}

#[test]
fn force_quit_commits_from_pending() {
    let state = CtrlCState::new();
    let _ = state.request_quit_intent();
    state.force_quit();
    assert!(state.is_exit_requested());
    assert!(state.is_quit_confirmed());
    assert_eq!(state.request_quit_intent(), QuitIntent::AlreadyConfirmed);
}

#[tokio::test]
async fn assess_without_registry_is_known_idle() {
    let assessment = assess_quit_work(None, false, 0).await;
    assert_eq!(assessment, QuitAssessment::Known(QuitWorkSummary::default()));
    let queued = assess_quit_work(None, false, 2).await;
    assert!(queued.needs_confirmation(), "queued input alone must warn");
}

fn busy_assessment() -> QuitAssessment {
    QuitAssessment::Known(QuitWorkSummary { background_agents: 1, ..Default::default() })
}

/// The quit keypress stores a wake permit before its `Exit` event is
/// queued, and the driver takes the event first. That leftover permit must
/// not answer the dialog the same keypress opened.
#[tokio::test]
async fn leftover_keypress_permit_does_not_answer_the_quit_dialog() {
    for stay in [true, false] {
        let mut host = vtcode_ui::tui::app::new_host_session();
        let handle = host.session.handle.clone();
        let input = host.input.clone();
        let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
        let state = Arc::new(CtrlCState::new());
        let notify = Arc::new(Notify::new());
        let _ = state.request_quit_intent();
        notify.notify_one();

        let answer = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert!(state.is_quit_dialog_open(), "the dialog must still be waiting for an answer");
            assert!(!state.is_exit_requested(), "the leftover permit must not commit the quit");
            let action = if stay { QUIT_STAY_ACTION } else { QUIT_STOP_ACTION };
            input
                .send(InlineEvent::Transient(vtcode_ui::tui::app::TransientEvent::Submitted(
                    vtcode_ui::tui::app::TransientSubmission::Selection(InlineListSelection::ConfigAction(
                        action.into(),
                    )),
                )))
                .expect("answer the dialog");
        };
        let (decision, ()) = tokio::join!(
            run_quit_guard(&handle, &mut host.session, &mut renderer, &state, &notify, busy_assessment()),
            answer,
        );
        let expected = if stay { QuitDecision::Stay } else { QuitDecision::Quit };
        assert_eq!(decision.expect("guard decision"), expected);
        assert_eq!(state.is_exit_requested(), !stay);
        assert!(!state.is_quit_pending());
    }
}

#[tokio::test]
async fn second_quit_keypress_answers_the_open_dialog() {
    let mut host = vtcode_ui::tui::app::new_host_session();
    let handle = host.session.handle.clone();
    let input = host.input.clone();
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let press = async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        input.send(InlineEvent::Exit).expect("second keypress");
    };
    let (decision, ()) = tokio::join!(
        run_quit_guard(&handle, &mut host.session, &mut renderer, &state, &notify, busy_assessment()),
        press,
    );
    assert_eq!(decision.expect("guard decision"), QuitDecision::Quit);
    assert!(state.is_quit_confirmed());
}

#[test]
fn a_quit_that_closes_an_idle_prompt_reaches_the_interaction_loop() {
    let host = vtcode_ui::tui::app::new_host_session();
    let state = CtrlCState::new();
    let _ = state.request_quit_intent();
    redeliver_quit(&host.session.handle, &state);
    assert!(host.session.handle.has_deferred_event(), "the loop must still see the quit");
    assert!(state.is_quit_pending());
}

#[test]
fn an_undeliverable_quit_releases_the_gate() {
    let host = vtcode_ui::tui::app::new_host_session();
    let handle = &host.session.handle;
    while handle.defer_event(InlineEvent::Exit).is_ok() {}
    let state = CtrlCState::new();
    let _ = state.request_quit_intent();
    redeliver_quit(handle, &state);
    assert!(!state.is_quit_pending(), "a lost quit must not hold queued input forever");
}
