#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::super::*;
use super::helpers::*;

#[test]
fn wizard_multistep_submit_keeps_modal_open_until_last_step() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    let steps = vec![
        request_user_input_step("q1", "Scope"),
        request_user_input_step("q2", "Priority"),
    ];

    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Questions".to_string(),
            steps,
            current_step: 0,
            search: None,
            mode: WizardModalMode::MultiStep,
        })),
    });
    assert!(session.wizard_overlay().is_some());

    let first_submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(first_submit.is_none());
    assert!(session.wizard_overlay().is_some(), "wizard should remain open after intermediate step completion");
    assert_eq!(session.wizard_overlay().map(|wizard| wizard.current_step), Some(1));

    let final_submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        final_submit,
        Some(InlineEvent::Overlay(OverlayEvent::Submitted(
            OverlaySubmission::Wizard(selections)
        ))) if selections.len() == 2
    ));
    assert!(session.wizard_overlay().is_none(), "wizard should close after final submission");
}

#[test]
fn wizard_multistep_defaulted_enter_advances_and_returns_default_answer() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    let steps = vec![
        request_user_input_custom_step("q1", "Cadence", "10m"),
        request_user_input_step("q2", "Priority"),
    ];

    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Questions".to_string(),
            steps,
            current_step: 0,
            search: None,
            mode: WizardModalMode::MultiStep,
        })),
    });
    assert!(session.wizard_overlay().is_some());

    let first_submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(first_submit.is_none());
    assert!(session.wizard_overlay().is_some());
    assert_eq!(session.wizard_overlay().map(|wizard| wizard.current_step), Some(1));

    let final_submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match final_submit {
        Some(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(selections)))) => {
            assert_eq!(selections.len(), 2);
            match &selections[0] {
                InlineListSelection::RequestUserInputAnswer { other, .. } => {
                    assert_eq!(other.as_deref(), Some("10m"));
                }
                other => panic!("unexpected first selection: {other:?}"),
            }
        }
        other => panic!("Expected final wizard submission, got {other:?}"),
    }
    assert!(session.wizard_overlay().is_none());
}

#[test]
fn wizard_search_paste_updates_filter_in_session_handle_event() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    let (tx, _rx) = mpsc::unbounded_channel();

    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Question".to_string(),
            steps: vec![WizardStep {
                multi_select: false,
                title: "Choose".to_string(),
                question: "Pick one".to_string(),
                items: vec![
                    InlineListItem {
                        title: "Scope".to_string(),
                        subtitle: None,
                        badge: None,
                        indent: 0,
                        selection: Some(InlineListSelection::SlashCommand("scope".to_string())),
                        search_value: Some("scope".to_string()),
                        ..Default::default()
                    },
                    InlineListItem {
                        title: "Priority".to_string(),
                        subtitle: None,
                        badge: None,
                        indent: 0,
                        selection: Some(InlineListSelection::SlashCommand("priority".to_string())),
                        search_value: Some("priority".to_string()),
                        ..Default::default()
                    },
                ],
                completed: false,
                answer: None,
                allow_freeform: false,
                freeform_label: None,
                freeform_placeholder: None,
                mask_input: false,
                freeform_default: None,
            }],
            current_step: 0,
            search: Some(InlineListSearchConfig {
                label: "Filter".to_string(),
                placeholder: None,
                fuzzy: false,
            }),
            mode: WizardModalMode::MultiStep,
        })),
    });

    session.handle_event(CrosstermEvent::Paste("prio".to_string()), &tx, None);

    let wizard = session.wizard_overlay().expect("wizard should stay open");
    assert_eq!(wizard.search.as_ref().map(|search| search.query.as_str()), Some("prio"));
    assert_eq!(wizard.steps[0].list.visible_indices, vec![1]);
}

#[test]
fn wizard_tabbed_submit_closes_modal_immediately() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    let steps = vec![request_user_input_step("q1", "Single choice")];

    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Question".to_string(),
            steps,
            current_step: 0,
            search: None,
            mode: WizardModalMode::TabbedList,
        })),
    });
    assert!(session.wizard_overlay().is_some());

    let submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        submit,
        Some(InlineEvent::Overlay(OverlayEvent::Submitted(
            OverlaySubmission::Wizard(selections)
        ))) if selections.len() == 1
    ));
    assert!(session.wizard_overlay().is_none());
}

#[test]
fn wizard_notes_paste_appends_to_custom_note_editor() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    let (tx, _rx) = mpsc::unbounded_channel();

    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Question".to_string(),
            steps: vec![WizardStep {
                multi_select: false,
                title: "Choose".to_string(),
                question: "Pick one".to_string(),
                items: vec![InlineListItem {
                    title: "Other".to_string(),
                    subtitle: None,
                    badge: None,
                    indent: 0,
                    selection: Some(InlineListSelection::RequestUserInputAnswer {
                        question_id: "q".to_string(),
                        selected: Vec::new(),
                        other: Some(String::new()),
                    }),
                    search_value: Some("other".to_string()),
                    ..Default::default()
                }],
                completed: false,
                answer: None,
                allow_freeform: true,
                freeform_label: Some("Other".to_string()),
                freeform_placeholder: Some("Type here...".to_string()),
                mask_input: false,
                freeform_default: None,
            }],
            current_step: 0,
            search: None,
            mode: WizardModalMode::MultiStep,
        })),
    });

    // The first item is the custom-note answer, so notes start active.
    assert!(session.wizard_overlay().is_some_and(|wizard| wizard.notes_active()));

    session.handle_event(CrosstermEvent::Paste("hello".to_string()), &tx, None);

    let wizard = session.wizard_overlay().expect("wizard should stay open after notes paste");
    let step = wizard.steps.get(wizard.current_step).expect("current step should exist");
    assert_eq!(step.notes.as_str(), "hello");

    // Pasted newlines are stripped, mirroring search-field paste behavior.
    session.handle_event(CrosstermEvent::Paste("a\nb\rc".to_string()), &tx, None);
    let wizard = session.wizard_overlay().expect("wizard should stay open after second paste");
    let step = wizard.steps.get(wizard.current_step).expect("current step should exist");
    assert_eq!(step.notes.as_str(), "helloabc");
}

#[test]
fn wizard_typed_text_submits_as_freeform_note_with_highlighted_answer() {
    // Session-level funnel check (both key funnels share WizardModalState):
    // typing while the cursor sits on a regular option must start the notes
    // editor instead of dying behind the modal, and Enter must submit the
    // highlighted answer carrying the typed text as `other`.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Diagram".to_string(),
            steps: vec![request_user_input_step("diagram_style", "Mindmap")],
            current_step: 0,
            search: None,
            mode: WizardModalMode::MultiStep,
        })),
    });
    assert!(session.wizard_overlay().is_some());

    // Core-funnel twin of the app-funnel shortcut gate: bound composer
    // actions that emit Submit (Ctrl+M → OpenModelPicker) are consumed while
    // the wizard owns input, in both funnels.
    let ctrl_m = session.process_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL));
    assert!(ctrl_m.is_none(), "Ctrl+M must not emit during the wizard, got {ctrl_m:?}");
    assert!(session.wizard_overlay().is_some(), "Ctrl+M must not disturb the wizard");

    for ch in "chart too complex".chars() {
        let event = session.process_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        assert!(event.is_none(), "typing into the wizard must not emit composer events, got {event:?}");
    }
    let wizard = session.wizard_overlay().expect("wizard open while typing");
    let step = &wizard.steps[wizard.current_step];
    assert!(step.notes_active, "typing must activate the notes editor");
    assert_eq!(step.notes, "chart too complex");

    let submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match submit {
        Some(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(selections)))) => {
            assert_eq!(selections.len(), 1);
            match &selections[0] {
                InlineListSelection::RequestUserInputAnswer { question_id, selected, other } => {
                    assert_eq!(question_id, "diagram_style");
                    assert_eq!(selected, &vec!["Mindmap".to_string()]);
                    assert_eq!(other.as_deref(), Some("chart too complex"));
                }
                other => panic!("unexpected selection: {other:?}"),
            }
        }
        other => panic!("expected wizard submission, got {other:?}"),
    }
    assert!(session.wizard_overlay().is_none(), "wizard closes after submission");
}

#[test]
fn wizard_shows_queued_input_waiting_for_this_turn() {
    // A message queued before the picker opened dispatches only after the
    // current turn ends, but the turn blocks in the picker. The wizard must
    // surface that queued text is waiting (and that typing here answers now),
    // otherwise the queued answer looks ignored and the picker looks stuck.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.push_queued_input("the chart are too complex".to_string());
    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Diagram".to_string(),
            steps: vec![request_user_input_step("diagram_style", "Mindmap")],
            current_step: 0,
            search: None,
            mode: WizardModalMode::MultiStep,
        })),
    });
    assert!(session.wizard_overlay().is_some());

    // Tall frame: at fixture height the modal layout squeezes the info chunk.
    let rendered = rendered_session_lines(&mut session, 40).join("\n");
    // Pin the wizard's own hint line, not the queue row (which also contains
    // the text): without the hint the picker still looks stuck.
    assert!(
        rendered.contains("↳ queued: the chart are too complex — runs after this turn; type here to answer now"),
        "wizard must surface its queued-input hint, frame:\n{rendered}"
    );
    // The edit-key glyph is platform-dependent (⌥ on macOS, Alt elsewhere);
    // normalize it so one snapshot serves every host.
    // Its width moves the queue row's right edge, so the gap goes too.
    let hint = terminal_capabilities::queued_input_edit_hint();
    let rendered = rendered
        .lines()
        .map(|line| match line.split_once(hint) {
            Some((left, right)) => format!("{} <edit-key-hint>{right}", left.trim_end()),
            None => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_frame_snapshot!("wizard_queued_input_frame", rendered);

    // The queue itself is untouched: answering the picker must not consume it.
    assert_eq!(session.queued_input_labels(), vec!["the chart are too complex".to_string()]);
}

#[test]
fn wizard_queued_hint_neutralizes_terminal_controls() {
    // Queued entries can arrive over host sync, so the hint preview must not
    // carry raw escape/bidi controls into the modal's instruction lines.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.push_queued_input("\u{1b}[31m\u{202e}red\u{7}".to_string());
    session.handle_command(InlineCommand::ShowOverlay {
        request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
            title: "Diagram".to_string(),
            steps: vec![request_user_input_step("diagram_style", "Mindmap")],
            current_step: 0,
            search: None,
            mode: WizardModalMode::MultiStep,
        })),
    });

    let hint = session
        .wizard_overlay()
        .and_then(|wizard| wizard.queued_hint.clone())
        .expect("queued hint present");
    assert!(!hint.contains('\u{1b}'), "hint must not carry ESC: {hint:?}");
    assert!(!hint.contains('\u{202e}'), "hint must not carry bidi override: {hint:?}");
    assert!(hint.contains('\u{fffd}'), "controls must be neutralized visibly: {hint:?}");
    assert!(hint.contains("red"), "printable text survives sanitization: {hint:?}");
}

#[test]
fn wizard_masked_typing_and_paste_stay_out_of_both_render_paths() {
    for inline in [true, false] {
        let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut step = request_user_input_custom_step("credential", "Key", "");
        step.mask_input = true;
        if !inline {
            step.multi_select = true;
            step.items.push(InlineListItem::new(
                "Continue",
                Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "credential".to_string(),
                    selected: vec!["continue".to_string()],
                    other: None,
                }),
            ));
        }
        session.handle_command(InlineCommand::ShowOverlay {
            request: Box::new(OverlayRequest::Wizard(WizardOverlayRequest {
                title: "Secure entry".to_string(),
                steps: vec![step],
                current_step: 0,
                search: None,
                mode: WizardModalMode::TabbedList,
            })),
        });

        let fixture = "z9-β";
        session.handle_event(CrosstermEvent::Key(KeyEvent::from(KeyCode::Char('z'))), &tx, None);
        session.handle_event(CrosstermEvent::Paste("9-β".to_string()), &tx, None);
        if !inline {
            session.handle_event(CrosstermEvent::Key(KeyEvent::from(KeyCode::Down)), &tx, None);
        }

        let shown = rendered_session_lines(&mut session, VIEW_ROWS).join("\n");
        assert!(!shown.contains(fixture), "credential appeared in frame");
        assert!(shown.contains("Key ••••"), "missing mask with inline={inline}: {shown}");
        let wizard = session.wizard_overlay().expect("active wizard");
        let step = &wizard.steps[wizard.current_step];
        assert_eq!(modal::inline_editor_for_step(step).is_some(), inline);
        assert!(
            wizard
                .notes_line()
                .is_some_and(|line| !line.contains(fixture) && line.contains("••••"))
        );
        assert!(wizard.steps[wizard.current_step].notes == fixture);

        session.handle_event(CrosstermEvent::Key(KeyEvent::from(KeyCode::Esc)), &tx, None);
        assert!(session.wizard_overlay().is_none(), "Esc must close masked wizard in one press");
        assert!(
            (0..4)
                .filter_map(|_| rx.try_recv().ok())
                .any(|event| matches!(event, InlineEvent::Overlay(OverlayEvent::Cancelled)))
        );
    }
}
