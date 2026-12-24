//! Submissions that end without a turn: slash commands and refused prompts.

use super::turn_queue::submit_response;
use super::*;
use crate::desktop::view::{QueuedSubmission, SubmissionDraft};

fn settled(output: &str, restore_draft: bool) -> BackendEvent {
    BackendEvent::TurnStatus(json!({
        "sessionId": "session",
        "turnId": "command",
        "status": "completed",
        "settled": true,
        "output": output,
        "warning": restore_draft,
        "restoreDraft": restore_draft,
    }))
}

fn submit(view: &mut DesktopView) {
    view.selected_session_id = Some("session".into());
    view.running = true;
    view.turn_lifecycle.active_turn_id = Some("command".into());
    view.submissions.pending_submission = Some(SubmissionDraft {
        prompt: "/status".into(),
        attachments: Vec::new(),
        echo_id: "echo".into(),
        delivery_uncertain: false,
    });
}

#[gpui_kit::test]
fn a_command_without_a_turn_ends_and_shows_its_output(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        submit(view);
        view.handle_backend_event(settled("Model: x", false), cx);
        assert!(!view.running, "nothing else reports the end of a command");
        assert!(view.turn_lifecycle.active_turn_id.is_none());
        assert_eq!(view.turn_lifecycle.finished_turn_id.as_deref(), Some("command"));
        assert!(view.submissions.pending_submission.is_none());
        assert!(view.submissions.retained_submission.is_none());
        assert_eq!(view.transcript.len(), 1);
        assert_eq!(view.transcript.get(0).unwrap().text.to_string(), "Model: x");
    });
}

#[gpui_kit::test]
fn a_refused_prompt_returns_as_a_draft(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        submit(view);
        view.handle_backend_event(settled("The selected model does not support image input.", true), cx);
        assert!(!view.running);
        let draft = view.submissions.retained_submission.as_ref().expect("the draft comes back");
        assert_eq!(draft.prompt, "/status");
        assert!(!draft.delivery_uncertain);
    });
}

fn image_draft(prompt: &str, path: &str) -> SubmissionDraft {
    SubmissionDraft {
        prompt: prompt.into(),
        attachments: vec![vtcode_desktop_protocol::TurnAttachment { path: path.into(), text: String::new() }],
        echo_id: format!("echo-{prompt}"),
        delivery_uncertain: false,
    }
}

fn restored(view: &DesktopView) -> (&str, Vec<&str>) {
    let draft = view.submissions.retained_submission.as_ref().expect("the draft comes back");
    (&draft.prompt, draft.attachments.iter().map(|attachment| attachment.path.as_str()).collect())
}

/// The acknowledgement normally arrives before the runloop looks at the prompt.
#[gpui_kit::test]
fn a_prompt_refused_after_its_acknowledgement_returns_with_its_image(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        submit(view);
        let draft = image_draft("look", "shot.png");
        view.push_submission_echo(&draft);
        view.submissions.pending_submission = Some(draft);
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                json!({ "sessionId": "session", "turnId": "command", "queued": false }),
            ),
            cx,
        );
        assert!(view.submissions.pending_submission.is_none());
        view.handle_backend_event(settled("no image input", true), cx);
        assert_eq!(restored(view), ("look", vec!["shot.png"]));
        assert_eq!(view.transcript.len(), 1, "only the warning stays in the transcript");
    });
}

/// Queued prompts never pass through the immediate slot. A second refusal
/// joins the first draft instead of replacing it.
#[gpui_kit::test]
fn queued_prompts_refused_after_dispatch_all_return(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".into());
        for (prompt, path) in [("one", "a.png"), ("two", "b.png")] {
            let mut row = QueuedSubmission::from_draft(image_draft(prompt, path), true);
            row.entry_id = Some(prompt.into());
            view.prompt_queue.queued_submissions.push(row);
        }
        for (prompt, depth) in [("one", 1), ("two", 0)] {
            view.handle_backend_event(
                BackendEvent::TurnStatus(json!({ "sessionId": "session", "turnId": prompt, "status": "running" })),
                cx,
            );
            view.apply_queue_status(
                serde_json::from_value(json!({
                    "sessionId": "session",
                    "queueDepth": depth,
                    "previews": [],
                    "dispatchedEntryIds": [prompt],
                }))
                .expect("queue status"),
            );
            view.handle_backend_event(
                BackendEvent::TurnStatus(json!({
                    "sessionId": "session", "turnId": prompt, "status": "completed",
                    "settled": true, "output": "", "restoreDraft": true,
                })),
                cx,
            );
        }
        assert_eq!(restored(view), ("one\n\ntwo", vec!["a.png", "b.png"]));
        assert_eq!(view.transcript.len(), 0, "refused prompts leave the transcript");
    });
}

/// A later refusal must not bring back a prompt whose turn ran.
#[gpui_kit::test]
fn a_started_turn_releases_its_draft(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        submit(view);
        view.submissions.accept_pending();
        assert!(view.submissions.accepted_submission.is_some());
        view.handle_thread_event(vtcode_desktop_protocol::ThreadEventNotification {
            session_id: "session".into(),
            turn_id: Some("command".into()),
            event: vtcode_exec_events::VersionedThreadEvent::new(vtcode_exec_events::ThreadEvent::TurnStarted(
                Default::default(),
            )),
        });
        assert!(view.submissions.accepted_submission.is_none());
        view.handle_backend_event(settled("", true), cx);
        assert!(view.submissions.retained_submission.is_none());
    });
}

#[gpui_kit::test]
fn context_usage_follows_the_selected_session(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let usage = |session: &str, used_tokens| {
        BackendEvent::ContextUsage(vtcode_desktop_protocol::ContextUsageChanged {
            session_id: session.into(),
            used_tokens,
            limit_tokens: 200_000,
        })
    };
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".into());
        view.handle_backend_event(usage("other", 180_000), cx);
        assert_eq!(view.context_percent(), None);
        view.handle_backend_event(usage("session", 50_000), cx);
        assert_eq!(view.context_percent(), Some(25));
        view.handle_backend_event(usage("session", 0), cx);
        assert_eq!(view.context_percent(), None, "an empty thread shows no share");
    });
}

#[gpui_kit::test]
fn shared_configuration_silences_desktop_notifications(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        assert!(!view.notifications_disabled_in_config(), "older services do not report the setting");
        let mut configuration = runtime_options_config();
        for (enabled, silenced) in [(Some(true), false), (Some(false), true), (None, false)] {
            configuration.shared_ui = Some(vtcode_desktop_protocol::SharedUiPreferences {
                theme: "ansi".into(),
                communication_style: "balanced".into(),
                notifications_enabled: enabled,
                shortcuts: Default::default(),
                shortcut_warnings: Vec::new(),
            });
            view.configuration = Some(configuration.clone());
            assert_eq!(view.notifications_disabled_in_config(), silenced);
        }
    });
}
