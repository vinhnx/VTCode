use super::*;
use async_trait::async_trait;
use tokio::sync::{Notify, mpsc};
use vtcode_tui_runtime::interfaces::ui::UiSession;
use vtcode_ui::tui::app::{
    ContentPart, InlineCommand, InlineListItem, ListOverlayRequest, SubmittedInput, new_host_session,
};

struct FailingDeferralSession {
    handle: InlineHandle,
    event: Option<InlineEvent>,
}

#[async_trait]
impl UiSession for FailingDeferralSession {
    fn inline_handle(&self) -> &InlineHandle {
        &self.handle
    }

    fn defer_event(&self, _event: InlineEvent) -> Result<()> {
        Err(anyhow::anyhow!("deferred input queue is full"))
    }

    async fn next_event(&mut self) -> Option<InlineEvent> {
        self.event.take()
    }

    async fn next_live_event(&mut self) -> Option<InlineEvent> {
        self.next_event().await
    }
}

#[tokio::test]
async fn failed_input_deferral_still_closes_the_overlay() {
    for event in [
        InlineEvent::WebmcpSubmit("/exit".into()),
        InlineEvent::Submit("draft".into()),
    ] {
        let (command_sender, mut command_receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(command_sender);
        handle.show_list_modal("test".into(), Vec::new(), Vec::<InlineListItem>::new(), None, None);
        let mut session = FailingDeferralSession { handle: handle.clone(), event: Some(event) };
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(Notify::new());

        let result =
            wait_for_overlay_submission(&handle, &mut session, &ctrl_c_state, &ctrl_c_notify, |_| None::<()>).await;

        assert!(result.is_err());
        assert!(matches!(command_receiver.recv().await, Some(InlineCommand::ShowTransient { .. })));
        assert!(matches!(command_receiver.recv().await, Some(InlineCommand::CloseTransient)));
        assert!(matches!(command_receiver.recv().await, Some(InlineCommand::ForceRedraw)));
    }
}

#[tokio::test]
async fn startup_overlay_preserves_early_host_submissions_until_the_question_is_answered() {
    use vtcode_ui::tui::app::InlineListSelection;
    let mut host = new_host_session();
    let handle = host.session.handle.clone();
    let direct = SubmittedInput::new("first request", vec![ContentPart::Text { text: "attached source".into() }]);
    let queued = SubmittedInput::new("follow up", Vec::new()).batchable();
    host.input.send(InlineEvent::Submit(direct.clone())).expect("direct submission");
    host.input
        .send(InlineEvent::QueueSubmit(queued.clone()))
        .expect("queued submission");
    host.input.send(InlineEvent::ClearQueue).expect("queue clear");
    host.input
        .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
            InlineListSelection::ToolApproval(true),
        ))))
        .expect("answer");
    let result = show_overlay_and_wait(
        &handle,
        &mut host.session,
        TransientRequest::List(ListOverlayRequest {
            title: "Startup question".into(),
            lines: Vec::new(),
            footer_hint: None,
            items: Vec::new(),
            selected: None,
            search: None,
            hotkeys: Vec::new(),
            status: None,
            plan_markdown: None,
        }),
        &Arc::new(CtrlCState::new()),
        &Arc::new(Notify::new()),
        |answer| match answer {
            TransientSubmission::Selection(InlineListSelection::ToolApproval(value)) => Some(value),
            _ => None,
        },
    )
    .await
    .expect("overlay result");
    assert!(matches!(result, OverlayWaitOutcome::Submitted(true)));
    assert!(matches!(host.session.next_event().await, Some(InlineEvent::Submit(input)) if input == direct));
    assert!(matches!(host.session.next_event().await, Some(InlineEvent::QueueSubmit(input)) if input == queued));
    assert!(matches!(host.session.next_event().await, Some(InlineEvent::ClearQueue)));
    assert!(!handle.has_deferred_event());
}

#[tokio::test]
async fn startup_overlay_defers_an_early_steer_instead_of_dropping_it() {
    use vtcode_ui::tui::app::InlineListSelection;
    let mut host = new_host_session();
    let handle = host.session.handle.clone();
    let steer = SubmittedInput::new("steer while busy", Vec::new());
    host.input.send(InlineEvent::Steer(steer.clone())).expect("steer submission");
    host.input
        .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
            InlineListSelection::ToolApproval(true),
        ))))
        .expect("answer");
    show_overlay_and_wait(
        &handle,
        &mut host.session,
        TransientRequest::List(ListOverlayRequest {
            title: "Startup question".into(),
            lines: Vec::new(),
            footer_hint: None,
            items: Vec::new(),
            selected: None,
            search: None,
            hotkeys: Vec::new(),
            status: None,
            plan_markdown: None,
        }),
        &Arc::new(CtrlCState::new()),
        &Arc::new(Notify::new()),
        |answer| match answer {
            TransientSubmission::Selection(InlineListSelection::ToolApproval(value)) => Some(value),
            _ => None,
        },
    )
    .await
    .expect("overlay result");
    assert!(
        matches!(host.session.next_event().await, Some(InlineEvent::Steer(input)) if input == steer),
        "a steer submitted before the overlay must be replayed, not silently dropped"
    );
}

#[tokio::test]
async fn an_agent_switch_asked_for_mid_turn_survives_a_prompt() {
    use vtcode_ui::tui::app::InlineListSelection;
    let mut host = new_host_session();
    let handle = host.session.handle.clone();
    host.input.send(InlineEvent::CyclePrimaryAgent).expect("agent switch");
    host.input
        .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
            InlineListSelection::ToolApproval(true),
        ))))
        .expect("answer");
    show_overlay_and_wait(
        &handle,
        &mut host.session,
        TransientRequest::List(ListOverlayRequest {
            title: "Startup question".into(),
            lines: Vec::new(),
            footer_hint: None,
            items: Vec::new(),
            selected: None,
            search: None,
            hotkeys: Vec::new(),
            status: None,
            plan_markdown: None,
        }),
        &Arc::new(CtrlCState::new()),
        &Arc::new(Notify::new()),
        |answer| match answer {
            TransientSubmission::Selection(InlineListSelection::ToolApproval(value)) => Some(value),
            _ => None,
        },
    )
    .await
    .expect("overlay result");
    assert!(matches!(host.session.next_event().await, Some(InlineEvent::CyclePrimaryAgent)));
}

#[tokio::test]
async fn high_frequency_overlay_events_do_not_flood_info_logs() {
    use std::io;
    use std::sync::{Arc, Mutex};
    use tracing::instrument::WithSubscriber;
    use vtcode_ui::tui::app::InlineListSelection;

    #[derive(Clone, Default)]
    struct LogBuffer(Arc<Mutex<Vec<u8>>>);

    impl io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("capture log bytes").extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    let mut host = new_host_session();
    let handle = host.session.handle.clone();
    for _ in 0..64 {
        host.input
            .send(InlineEvent::ProcessLatestQueued)
            .expect("queue passive UI event");
    }
    host.input
        .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
            InlineListSelection::ToolApproval(true),
        ))))
        .expect("queue approval");

    let logs = LogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .without_time()
        .with_ansi(false)
        .with_writer(logs.clone())
        .finish();
    let outcome = wait_for_overlay_submission(
        &handle,
        &mut host.session,
        &Arc::new(CtrlCState::new()),
        &Arc::new(Notify::new()),
        |_| Some(()),
    )
    .with_subscriber(subscriber)
    .await
    .expect("overlay result");

    assert!(matches!(outcome, OverlayWaitOutcome::Submitted(())));
    let output = String::from_utf8(logs.0.lock().expect("read captured logs").clone()).expect("UTF-8 logs");
    assert_eq!(output.matches("submitted event").count(), 1, "only the terminal outcome belongs at INFO");
    assert!(!output.contains("waiting for event"), "per-poll diagnostics must be DEBUG: {output}");
    assert!(!output.contains("event received"), "per-event diagnostics must be DEBUG: {output}");
    assert!(!output.contains("other event"), "ignored passive events must be DEBUG: {output}");
}

#[tokio::test]
async fn cancelling_startup_question_preserves_the_early_submission() {
    let mut host = new_host_session();
    let handle = host.session.handle.clone();
    handle.show_list_modal("Startup question".into(), Vec::new(), Vec::new(), None, None);
    host.input
        .send(InlineEvent::Submit("first request".into()))
        .expect("submission");
    host.input.send(InlineEvent::Cancel).expect("cancel question");
    let result = wait_for_overlay_submission(
        &handle,
        &mut host.session,
        &Arc::new(CtrlCState::new()),
        &Arc::new(Notify::new()),
        |_| None::<()>,
    )
    .await
    .expect("overlay result");
    assert!(matches!(result, OverlayWaitOutcome::Cancelled));
    assert!(
        matches!(host.session.next_event().await, Some(InlineEvent::Submit(input)) if input.text == "first request")
    );
}

#[tokio::test]
async fn program_status_wait_restores_on_denial_cancellation_and_failed_deferral() {
    use vtcode_commons::program_status::{InteractionKind, ProgramStatusUpdate};
    use vtcode_ui::tui::app::{InlineListSelection, ListOverlayRequest};
    take_attention_events();
    let events = [
        InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
            InlineListSelection::ToolApproval(false),
        ))),
        InlineEvent::Cancel,
        InlineEvent::WebmcpSubmit("deferred".into()),
    ];
    for (index, event) in events.into_iter().enumerate() {
        take_attention_events();
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let mut session = FailingDeferralSession { handle: handle.clone(), event: Some(event) };
        let request = TransientRequest::List(ListOverlayRequest {
            title: "Approval".into(),
            lines: vec![],
            footer_hint: None,
            items: vec![],
            selected: None,
            search: None,
            hotkeys: vec![],
            status: None,
            plan_markdown: None,
        });
        let result = show_permission_and_wait(
            &handle,
            &mut session,
            request,
            &Arc::new(CtrlCState::new()),
            &Arc::new(Notify::new()),
            |submission| match submission {
                TransientSubmission::Selection(InlineListSelection::ToolApproval(approved)) => Some(approved),
                _ => None,
            },
        )
        .await;
        match index {
            0 => assert!(matches!(result, Ok(OverlayWaitOutcome::Submitted(false)))),
            1 => assert!(matches!(result, Ok(OverlayWaitOutcome::Cancelled))),
            _ => assert!(result.is_err()),
        }
        let mut updates = Vec::new();
        while let Ok(command) = receiver.try_recv() {
            if let InlineCommand::ProgramStatus(update) = command {
                updates.push(update);
            }
        }
        let attention = take_attention_events();
        assert_eq!(attention.len(), 1, "each visible permission wait notifies exactly once");
        assert!(matches!(
            attention.first(),
            Some(NotificationEvent::PermissionPrompt { title, .. }) if title == "VT Code approval required"
        ));
        let token = match updates[0] {
            ProgramStatusUpdate::Wait { token, kind } => {
                assert_eq!(kind, InteractionKind::Permission);
                token
            }
            _ => panic!("expected owned wait"),
        };
        assert_eq!(
            updates,
            vec![
                ProgramStatusUpdate::Wait { token, kind: InteractionKind::Permission },
                ProgramStatusUpdate::Resume { token }
            ]
        );
    }
}

#[tokio::test]
async fn question_waits_notify_once_but_generic_overlays_do_not() {
    use vtcode_ui::tui::app::{InlineListSelection, ListOverlayRequest};

    let request = TransientRequest::List(ListOverlayRequest {
        title: "Choose a recovery option".into(),
        lines: Vec::new(),
        footer_hint: None,
        items: Vec::new(),
        selected: None,
        search: None,
        hotkeys: Vec::new(),
        status: None,
        plan_markdown: None,
    });
    for question_wait in [true, false] {
        take_attention_events();
        let (sender, _receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let mut session = FailingDeferralSession {
            handle: handle.clone(),
            event: Some(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
                InlineListSelection::ToolApproval(true),
            )))),
        };
        let result = if question_wait {
            show_question_and_wait(
                &handle,
                &mut session,
                request.clone(),
                &Arc::new(CtrlCState::new()),
                &Arc::new(Notify::new()),
                |_| Some(()),
            )
            .await
        } else {
            show_overlay_and_wait(
                &handle,
                &mut session,
                request.clone(),
                &Arc::new(CtrlCState::new()),
                &Arc::new(Notify::new()),
                |_| Some(()),
            )
            .await
        };
        assert!(matches!(result, Ok(OverlayWaitOutcome::Submitted(()))));
        let attention = take_attention_events();
        if question_wait {
            assert_eq!(attention.len(), 1);
            assert!(matches!(
                attention.first(),
                Some(NotificationEvent::HumanInTheLoop { prompt, .. })
                    if prompt == "Choose a recovery option"
            ));
        } else {
            assert!(attention.is_empty(), "navigation overlays must not notify");
        }
    }
}

#[tokio::test]
async fn wizard_waits_notify_once_with_the_wizard_title() {
    use super::super::wizard_modal::{WizardModalOutcome, show_wizard_modal_and_wait};
    use vtcode_ui::tui::app::{InlineListSelection, WizardModalMode, WizardStep};

    take_attention_events();
    let mut host = new_host_session();
    host.input
        .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Wizard(Vec::<
            InlineListSelection,
        >::new()))))
        .expect("wizard answer");
    let step = WizardStep {
        multi_select: false,
        title: "Input".into(),
        question: "Private question body".into(),
        items: Vec::new(),
        completed: false,
        answer: None,
        allow_freeform: true,
        freeform_label: None,
        freeform_placeholder: None,
        mask_input: false,
        freeform_default: None,
    };
    let handle = host.session.handle.clone();
    let result = show_wizard_modal_and_wait(
        &handle,
        &mut host.session,
        "Request user input".into(),
        vec![step],
        0,
        None,
        WizardModalMode::MultiStep,
        &Arc::new(CtrlCState::new()),
        &Arc::new(Notify::new()),
    )
    .await
    .expect("wizard result");

    assert!(matches!(result, WizardModalOutcome::Submitted(selections) if selections.is_empty()));
    let attention = take_attention_events();
    assert_eq!(attention.len(), 1);
    assert!(matches!(
        attention.first(),
        Some(NotificationEvent::HumanInTheLoop { prompt, .. }) if prompt == "Request user input"
    ));
}

/// Regression (session 20261202T043557Z): a submission that arrives while
/// a `request_user_input` wizard waits must not be lost or treated as the
/// answer. It is deferred, the wizard answer wins the wait, and the
/// deferred submission replays as the next input after the overlay
/// closes — asymmetric texts ("queued text" vs "wizard answer") pin both
/// directions of the handoff.
#[tokio::test]
async fn wizard_wait_defers_early_submission_until_the_answer() {
    use super::super::wizard_modal::{WizardModalOutcome, show_wizard_modal_and_wait};
    use vtcode_ui::tui::app::{InlineListSelection, WizardModalMode, WizardStep};

    let mut host = new_host_session();
    let queued = SubmittedInput::new("the chart are too complex", Vec::new());
    host.input.send(InlineEvent::Submit(queued.clone())).expect("queued submission");
    host.input
        .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Wizard(vec![
            InlineListSelection::RequestUserInputAnswer {
                question_id: "diagram_style".to_string(),
                selected: vec!["Mindmap".to_string()],
                other: Some("chart too complex".to_string()),
            },
        ]))))
        .expect("wizard answer");
    let step = WizardStep {
        multi_select: false,
        title: "Diagram".into(),
        question: "Which style?".into(),
        items: Vec::new(),
        completed: false,
        answer: None,
        allow_freeform: true,
        freeform_label: Some("Custom note".into()),
        freeform_placeholder: None,
        mask_input: false,
        freeform_default: None,
    };
    let handle = host.session.handle.clone();
    let result = show_wizard_modal_and_wait(
        &handle,
        &mut host.session,
        "Diagram".into(),
        vec![step],
        0,
        None,
        WizardModalMode::MultiStep,
        &Arc::new(CtrlCState::new()),
        &Arc::new(Notify::new()),
    )
    .await
    .expect("wizard result");

    assert!(
        matches!(result, WizardModalOutcome::Submitted(selections) if selections.len() == 1),
        "the wizard answer must win the wait",
    );
    assert!(
        matches!(host.session.next_event().await, Some(InlineEvent::Submit(input)) if input == queued),
        "the deferred submission must replay after the wizard closes",
    );
    assert!(!handle.has_deferred_event());
}

#[test]
fn attention_events_use_sanitized_titles_without_prompt_contents() {
    use vtcode_ui::tui::app::ListOverlayRequest;

    let request = TransientRequest::List(ListOverlayRequest {
        title: "Review\u{1b}[2J changes".to_string(),
        lines: vec!["secret token and command arguments".to_string()],
        footer_hint: None,
        items: Vec::new(),
        selected: None,
        search: None,
        hotkeys: Vec::new(),
        status: None,
        plan_markdown: None,
    });

    let permission = OverlayAttention::Permission.event(&request);
    let NotificationEvent::PermissionPrompt { title, message } = permission else {
        panic!("permission attention must use the permission event");
    };
    assert_eq!(title, "VT Code approval required");
    assert!(message.contains("Review\u{FFFD}[2J changes"));
    assert!(!message.contains("secret"));
    assert!(!message.contains('\u{1b}'));

    let question = OverlayAttention::Question.event(&request);
    let NotificationEvent::HumanInTheLoop { prompt, context } = question else {
        panic!("question attention must use the HITL event");
    };
    assert_eq!(prompt, "Review\u{FFFD}[2J changes");
    assert!(context.contains("Waiting"));
    assert!(!context.contains("secret"));
}

/// Desktop stop dual-delivers while the wait is parked: an out-of-band
/// stop signal plus a queued dismiss event. Whichever select branch wins,
/// the stop must win the outcome: `Interrupted` with the latch preserved,
/// never a reset that downgrades the stop into a plain denial and lets
/// the turn continue. Iterated because the pre-fix race resolves
/// per-iteration; post-fix every interleaving reports interruption.
#[tokio::test]
async fn stop_with_queued_dismiss_reports_interruption() {
    use std::time::Duration;

    for transient in [false, true] {
        for _ in 0..24 {
            let mut host = new_host_session();
            let handle = host.session.handle.clone();
            let ctrl_c_state = Arc::new(CtrlCState::new());
            let ctrl_c_notify = Arc::new(Notify::new());
            let input = host.input.clone();
            let deliver = async {
                tokio::time::sleep(Duration::from_millis(10)).await;
                crate::agent::runloop::unified::stop_requests::request_local_cancel(&ctrl_c_state, &ctrl_c_notify);
                let event = if transient {
                    InlineEvent::Transient(TransientEvent::Cancelled)
                } else {
                    InlineEvent::Cancel
                };
                input.send(event).expect("queue dismiss");
            };
            let (outcome, _) = tokio::join!(
                wait_for_overlay_submission(&handle, &mut host.session, &ctrl_c_state, &ctrl_c_notify, |_| {
                    None::<()>
                },),
                deliver,
            );
            assert!(
                matches!(outcome, Ok(OverlayWaitOutcome::Interrupted)),
                "a stop in flight must interrupt the wait, got {outcome:?}",
            );
            assert!(ctrl_c_state.is_cancel_requested(), "the dismiss must not reset a latched stop",);
        }
    }
}

/// Same stop-wins contract for an answer racing the stop: acting on the
/// approval (e.g. running the approved tool) after the user pressed stop
/// is wrong; the wait must report interruption instead.
#[tokio::test]
async fn stop_with_queued_answer_reports_interruption() {
    use std::time::Duration;
    use vtcode_ui::tui::app::InlineListSelection;

    for _ in 0..24 {
        let mut host = new_host_session();
        let handle = host.session.handle.clone();
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(Notify::new());
        let input = host.input.clone();
        let deliver = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            crate::agent::runloop::unified::stop_requests::request_local_cancel(&ctrl_c_state, &ctrl_c_notify);
            input
                .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
                    InlineListSelection::ToolApproval(true),
                ))))
                .expect("queue answer");
        };
        let (outcome, _) = tokio::join!(
            wait_for_overlay_submission(&handle, &mut host.session, &ctrl_c_state, &ctrl_c_notify, |answer| {
                match answer {
                    TransientSubmission::Selection(InlineListSelection::ToolApproval(value)) => Some(value),
                    _ => None,
                }
            },),
            deliver,
        );
        assert!(
            matches!(outcome, Ok(OverlayWaitOutcome::Interrupted)),
            "a stop in flight must interrupt the wait, got {outcome:?}",
        );
        assert!(ctrl_c_state.is_cancel_requested(), "the answer must not reset a latched stop",);
    }
}

/// Regression: a submit queued ahead of the approval answer must not spin
/// the overlay wait (the screenshot bug: "Waiting for approval" forever,
/// no actionable HITL, agent stopped).
///
/// `InlineSession::next_event` serves the deferred head whenever the transient
/// signal is inactive, which is the case once the UI has closed the answered
/// surface. The wait used to defer that event again and got the same one back
/// forever, never reading the answer behind it in the live channel.
///
/// Runs on a multi-thread runtime so the wait task can actually spin
/// against the delivery task on the broken code; the timeout turns that
/// spin into a fast failure instead of a hung test.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deferred_non_answer_event_does_not_spin_the_overlay_wait() {
    use std::time::Duration;
    use vtcode_ui::tui::app::InlineListSelection;

    let host = new_host_session();
    let handle = host.session.handle.clone();
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    // A non-answer submit already queued ahead of the approval answer.
    host.input
        .send(InlineEvent::Submit(SubmittedInput {
            text: "early host submit".to_string(),
            attachments: Vec::new(),
            batchable: false,
        }))
        .expect("queue non-answer submit");
    let input = host.input.clone();
    let deliver = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        input
            .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
                InlineListSelection::ToolApproval(true),
            ))))
            .expect("queue answer");
    });
    let mut session = host.session;
    let wait = tokio::spawn(async move {
        let outcome =
            wait_for_overlay_submission(&handle, &mut session, &ctrl_c_state, &ctrl_c_notify, |answer| match answer {
                TransientSubmission::Selection(InlineListSelection::ToolApproval(value)) => Some(value),
                _ => None,
            })
            .await;
        (outcome, session)
    });
    let (outcome, mut session) = tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .expect("the overlay wait must not spin on a deferred submit")
        .expect("wait task must not panic");
    deliver.await.expect("delivery task must not panic");
    assert!(
        matches!(outcome, Ok(OverlayWaitOutcome::Submitted(true))),
        "the wait must resolve with the approval answer, got {outcome:?}",
    );
    // The deferred submit survives for the idle loop: the wait consumed
    // it from the channel and must re-defer it before returning.
    let next = tokio::time::timeout(Duration::from_secs(5), session.next_event()).await;
    assert!(
        matches!(next, Ok(Some(InlineEvent::Submit(_)))),
        "the deferred submit must remain queued after the overlay closes, got {next:?}",
    );
}

/// Regression: input deferred before the prompt opened must never outrank the
/// answer. The UI closes the surface (releasing the transient signal) *before*
/// it emits the answer, so `next_event` prefers the deferred head at exactly
/// the moment the answer lands in the live channel. A deferred bridge prompt
/// then resolved the wait as `Deferred`, discarding the approval and leaving
/// it in the channel, where the next permission prompt would consume it and
/// approve a tool the user never saw.
#[tokio::test]
async fn deferred_input_never_outranks_or_leaks_the_answer() {
    use vtcode_ui::tui::app::InlineListSelection;
    for early in [
        InlineEvent::WebmcpSubmit("early".into()),
        InlineEvent::Exit,
        InlineEvent::QueueSubmit("early".into()),
    ] {
        let label = format!("{early:?}");
        let mut host = new_host_session();
        let handle = host.session.handle.clone();
        handle.defer_event(early).expect("defer early input");
        handle.show_list_modal("Approval".into(), Vec::new(), Vec::new(), None, None);
        // The UI's own order: close the answered surface, then emit the answer.
        handle.close_transient();
        host.input
            .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
                InlineListSelection::ToolApproval(true),
            ))))
            .expect("answer");

        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            wait_for_overlay_submission(
                &handle,
                &mut host.session,
                &Arc::new(CtrlCState::new()),
                &Arc::new(Notify::new()),
                |answer| match answer {
                    TransientSubmission::Selection(InlineListSelection::ToolApproval(value)) => Some(value),
                    _ => None,
                },
            ),
        )
        .await
        .expect("the answer must resolve the wait");

        assert!(matches!(outcome, Ok(OverlayWaitOutcome::Submitted(true))), "{label}: got {outcome:?}");
        assert!(host.session.events.try_recv().is_err(), "{label}: the answer must not leak to the next prompt");
        assert!(handle.has_deferred_event(), "{label}: early input must stay queued for the idle loop");
    }
}

/// Callers may bound the wait with a timeout, which drops the future midway.
/// Input typed while the prompt was open must already be back in the session
/// queue at that point, in the order it was entered.
#[tokio::test]
async fn abandoned_overlay_wait_keeps_deferred_input_in_order() {
    let mut host = new_host_session();
    let handle = host.session.handle.clone();
    handle
        .defer_event(InlineEvent::QueueSubmit("first".into()))
        .expect("defer early input");
    handle.show_list_modal("Conflict".into(), Vec::new(), Vec::new(), None, None);
    host.input
        .send(InlineEvent::QueueSubmit("second".into()))
        .expect("queue input during the prompt");

    let abandoned = tokio::time::timeout(
        std::time::Duration::from_millis(50),
        wait_for_overlay_submission(
            &handle,
            &mut host.session,
            &Arc::new(CtrlCState::new()),
            &Arc::new(Notify::new()),
            |_| None::<()>,
        ),
    )
    .await;
    assert!(abandoned.is_err(), "nothing answered the prompt");

    handle.close_transient();
    for expected in ["first", "second"] {
        let next = tokio::time::timeout(std::time::Duration::from_secs(5), host.session.next_event()).await;
        assert!(
            matches!(&next, Ok(Some(InlineEvent::QueueSubmit(input))) if input.text == expected),
            "expected {expected}, got {next:?}"
        );
    }
}
