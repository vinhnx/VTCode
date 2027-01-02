use tokio::sync::mpsc;
use vtcode_commons::ui_protocol::ActivityState;

use super::{InlineCommand, InlineHandle, SubmittedInput};
use crate::tui::core_tui::types::ContentPart;

#[test]
fn lifecycle_commands_preserve_order_and_identity() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    handle.suspend_event_loop();
    handle.resume_event_loop();
    handle.clear_input_queue();
    handle.stop_event_stream();
    handle.start_event_stream();
    handle.clear_inline_prompt_suggestion();
    handle.clear_input();
    handle.force_redraw();
    handle.clear_screen();
    handle.shutdown();
    let mut names = Vec::new();
    while let Ok(command) = receiver.try_recv() {
        names.push(match command {
            InlineCommand::SuspendEventLoop => "suspend",
            InlineCommand::ResumeEventLoop => "resume",
            InlineCommand::ClearInputQueue => "queue",
            InlineCommand::StopEventStream => "stop",
            InlineCommand::StartEventStream => "start",
            InlineCommand::ClearInlinePromptSuggestion => "suggestion",
            InlineCommand::ClearInput => "input",
            InlineCommand::ForceRedraw => "redraw",
            InlineCommand::ClearScreen => "screen",
            InlineCommand::Shutdown => "shutdown",
            _ => panic!("unexpected lifecycle command"),
        });
    }
    assert_eq!(
        names,
        [
            "suspend",
            "resume",
            "queue",
            "stop",
            "start",
            "suggestion",
            "input",
            "redraw",
            "screen",
            "shutdown"
        ]
    );
}

#[test]
fn program_resume_updates_preserve_type_and_payload() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    handle.program_resume(vtcode_commons::program_resume::ProgramResumeUpdate::Configure { enabled: true });
    handle.program_resume(vtcode_commons::program_resume::ProgramResumeUpdate::SetTarget {
        argv: vec!["vtcode".to_string(), "--resume".to_string(), "session-1".to_string()],
        cwd: Some("/tmp/ws".to_string()),
    });
    handle.program_resume(vtcode_commons::program_resume::ProgramResumeUpdate::Clear);
    assert!(matches!(
        receiver.try_recv().unwrap(),
        InlineCommand::ProgramResume(vtcode_commons::program_resume::ProgramResumeUpdate::Configure { enabled: true })
    ));
    match receiver.try_recv().unwrap() {
        InlineCommand::ProgramResume(vtcode_commons::program_resume::ProgramResumeUpdate::SetTarget { argv, cwd }) => {
            assert_eq!(argv, ["vtcode", "--resume", "session-1"].map(str::to_string));
            assert_eq!(cwd.as_deref(), Some("/tmp/ws"));
        }
        _ => panic!("expected resume target"),
    }
    assert!(matches!(
        receiver.try_recv().unwrap(),
        InlineCommand::ProgramResume(vtcode_commons::program_resume::ProgramResumeUpdate::Clear)
    ));
    assert!(receiver.try_recv().is_err());
}

#[test]
fn configured_status_preserves_custom_text_and_explicit_clear() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    handle.set_configured_input_status(Some("Running custom dashboard".into()), Some("configured right".into()));
    handle.set_configured_input_status(None, None);
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetConfiguredInputStatus { left: Some(left), right: Some(right) } if left == "Running custom dashboard" && right == "configured right")
    );
    assert!(matches!(
        receiver.try_recv().unwrap(),
        InlineCommand::SetConfiguredInputStatus { left: None, right: None }
    ));
    assert!(receiver.try_recv().is_err());
}

#[test]
fn optional_status_and_queued_entries_remain_distinct() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    handle.set_input_status(Some("left".into()), None);
    handle.set_input_status(None, Some("right".into()));
    handle.set_primary_agent(Some("agent".into()), Some("blue".into()));
    handle.set_goal_tracker(None);
    let queued = |label: &str| crate::tui::queue::QueueEntrySnapshot {
        kind: crate::tui::queue::QueueEntryKind::Queued,
        id: format!("test-{label}"),
        label: label.to_string(),
    };
    handle.set_queued_inputs(vec![queued("queued-first"), queued("queued-second")]);
    handle.set_activity_state(ActivityState::Blocked);
    handle.set_reasoning_stage(Some("checking".into()));
    handle.set_placeholder(Some("hint".into()));
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetInputStatus { left: Some(left), right: None } if left == "left")
    );
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetInputStatus { left: None, right: Some(right) } if right == "right")
    );
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetPrimaryAgent { name: Some(name), color: Some(color) } if name == "agent" && color == "blue")
    );
    assert!(matches!(receiver.try_recv().unwrap(), InlineCommand::SetGoalTracker(None)));
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetQueuedInputs { entries } if entries == [queued("queued-first"), queued("queued-second")])
    );
    assert!(matches!(receiver.try_recv().unwrap(), InlineCommand::SetActivityState(ActivityState::Blocked)));
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetReasoningStage(Some(stage)) if stage == "checking")
    );
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetPlaceholder { hint: Some(hint), style: None } if hint == "hint")
    );
    assert!(receiver.try_recv().is_err());
}

#[test]
fn restoring_a_draft_preserves_attachments_and_batching_metadata() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let input = SubmittedInput::new(" original ", vec![ContentPart::image("image-data", "image/png")]).batchable();
    handle.restore_input_draft(input);
    match receiver.try_recv().unwrap() {
        InlineCommand::RestoreInputDraft(input) => {
            assert_eq!(input.text, " original ");
            assert!(input.batchable);
            assert_eq!(input.attachments.len(), 1);
            assert!(
                matches!(&input.attachments[0], ContentPart::Image { data, media_type } if data.as_ref() == "image-data" && media_type == "image/png")
            );
        }
        _ => panic!("expected draft restoration"),
    }
    assert!(receiver.try_recv().is_err());
}
#[test]
fn message_labels_record_their_display_width() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    handle.set_message_labels(Some("界".into()), Some("user".into()));
    assert_eq!(handle.agent_label_frame_width(), 3);
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetMessageLabels { agent: Some(agent), user: Some(user) } if agent == "界" && user == "user")
    );
    handle.set_message_labels(Some(String::new()), None);
    assert_eq!(handle.agent_label_frame_width(), 0);
    assert!(
        matches!(receiver.try_recv().unwrap(), InlineCommand::SetMessageLabels { agent: Some(agent), user: None } if agent.is_empty())
    );
}

#[test]
fn toggles_preserve_both_boolean_values() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    for enabled in [false, true] {
        handle.set_skip_confirmations(enabled);
        handle.set_color_scheme_auto(enabled);
        assert!(matches!(receiver.try_recv().unwrap(), InlineCommand::SetSkipConfirmations(value) if value == enabled));
        assert!(
            matches!(receiver.try_recv().unwrap(), InlineCommand::SetColorSchemeAuto { enabled: value } if value == enabled)
        );
    }
    assert!(receiver.try_recv().is_err());
}
