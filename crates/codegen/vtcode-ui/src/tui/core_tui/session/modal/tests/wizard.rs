use super::*;

#[test]
fn wizard_tabbed_list_allows_tab_switching_without_completion() {
    let steps = vec![
        WizardStep {
            multi_select: false,
            title: "Tab A".to_owned(),
            question: "Pick A".to_owned(),
            items: vec![InlineListItem {
                title: "A1".to_owned(),
                selection: Some(InlineListSelection::AskUserChoice {
                    tab_id: "a".to_owned(),
                    choice_id: "a1".to_owned(),
                    text: None,
                }),
                ..base_item("A1")
            }],
            completed: false,
            answer: None,
            allow_freeform: false,
            freeform_label: None,
            freeform_placeholder: None,
            mask_input: false,
            freeform_default: None,
        },
        WizardStep {
            multi_select: false,
            title: "Tab B".to_owned(),
            question: "Pick B".to_owned(),
            items: vec![InlineListItem {
                title: "B1".to_owned(),
                selection: Some(InlineListSelection::AskUserChoice {
                    tab_id: "b".to_owned(),
                    choice_id: "b1".to_owned(),
                    text: None,
                }),
                ..base_item("B1")
            }],
            completed: false,
            answer: None,
            allow_freeform: false,
            freeform_label: None,
            freeform_placeholder: None,
            mask_input: false,
            freeform_default: None,
        },
    ];

    let mut wizard = WizardModalState::new("Pick".to_owned(), steps, 0, None, WizardModalMode::TabbedList);

    assert_eq!(wizard.current_step, 0);

    let result = wizard.handle_key_event(&make_key(KeyCode::Right), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(wizard.current_step, 1);

    let result = wizard.handle_key_event(&make_key(KeyCode::Left), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(wizard.current_step, 0);
}
#[test]
fn wizard_tabbed_list_enter_submits_single_selection() {
    let steps = vec![WizardStep {
        multi_select: false,
        title: "Tab".to_owned(),
        question: "Pick".to_owned(),
        items: vec![InlineListItem {
            title: "Choice".to_owned(),
            selection: Some(InlineListSelection::AskUserChoice {
                tab_id: "tab".to_owned(),
                choice_id: "choice".to_owned(),
                text: None,
            }),
            ..base_item("Choice")
        }],
        completed: false,
        answer: None,
        allow_freeform: false,
        freeform_label: None,
        freeform_placeholder: None,
        mask_input: false,
        freeform_default: None,
    }];

    let mut wizard = WizardModalState::new("Pick".to_owned(), steps, 0, None, WizardModalMode::TabbedList);

    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());

    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => {
            assert_eq!(selections.len(), 1);
            assert!(matches!(selections[0], InlineListSelection::AskUserChoice { .. }));
        }
        other => panic!("Expected submit, got: {other:?}"),
    }
}
#[test]
fn wizard_tabbed_list_mouse_click_submits_on_first_click() {
    let steps = vec![WizardStep {
        multi_select: false,
        title: "Tab".to_owned(),
        question: "Pick".to_owned(),
        items: vec![
            InlineListItem {
                title: "Choice A".to_owned(),
                selection: Some(InlineListSelection::AskUserChoice {
                    tab_id: "tab".to_owned(),
                    choice_id: "choice_a".to_owned(),
                    text: None,
                }),
                ..base_item("Choice A")
            },
            InlineListItem {
                title: "Choice B".to_owned(),
                selection: Some(InlineListSelection::AskUserChoice {
                    tab_id: "tab".to_owned(),
                    choice_id: "choice_b".to_owned(),
                    text: None,
                }),
                ..base_item("Choice B")
            },
        ],
        completed: false,
        answer: None,
        allow_freeform: false,
        freeform_label: None,
        freeform_placeholder: None,
        mask_input: false,
        freeform_default: None,
    }];

    let mut wizard = WizardModalState::new("Pick".to_owned(), steps, 0, None, WizardModalMode::TabbedList);

    let result = wizard.handle_mouse_click(1);
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => {
            assert_eq!(selections.len(), 1);
            match &selections[0] {
                InlineListSelection::AskUserChoice { choice_id, .. } => {
                    assert_eq!(choice_id, "choice_b");
                }
                other => panic!("unexpected selection: {other:?}"),
            }
        }
        other => panic!("Expected submit, got: {other:?}"),
    }
}
#[test]
fn wizard_tabbed_list_mouse_click_activates_custom_note_editor() {
    let steps = vec![WizardStep {
        multi_select: false,
        title: "Tab".to_owned(),
        question: "Pick".to_owned(),
        items: vec![
            InlineListItem {
                title: "Choice A".to_owned(),
                selection: Some(InlineListSelection::AskUserChoice {
                    tab_id: "tab".to_owned(),
                    choice_id: "choice_a".to_owned(),
                    text: None,
                }),
                ..base_item("Choice A")
            },
            InlineListItem {
                title: "Other".to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "tab".to_owned(),
                    selected: vec![],
                    other: Some(String::new()),
                }),
                ..base_item("Other")
            },
        ],
        completed: false,
        answer: None,
        allow_freeform: true,
        freeform_label: Some("Other".to_owned()),
        freeform_placeholder: Some("Type your response...".to_owned()),
        mask_input: false,
        freeform_default: None,
    }];

    let mut wizard = WizardModalState::new("Pick".to_owned(), steps, 0, None, WizardModalMode::TabbedList);

    let result = wizard.handle_mouse_click(1);
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert!(wizard.steps[0].notes_active);
    assert_eq!(wizard.steps[0].list.list_state.selected(), Some(1));
}
#[test]
fn wizard_multistep_ctrl_n_advances_without_completion() {
    let steps = vec![
        WizardStep {
            multi_select: false,
            title: "Q1".to_owned(),
            question: "Pick".to_owned(),
            items: vec![InlineListItem {
                title: "Choice".to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "q1".to_owned(),
                    selected: vec!["Choice".to_owned()],
                    other: None,
                }),
                ..base_item("Choice")
            }],
            completed: false,
            answer: None,
            allow_freeform: false,
            freeform_label: None,
            freeform_placeholder: None,
            mask_input: false,
            freeform_default: None,
        },
        WizardStep {
            multi_select: false,
            title: "Q2".to_owned(),
            question: "Pick".to_owned(),
            items: vec![InlineListItem {
                title: "Choice".to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "q2".to_owned(),
                    selected: vec!["Choice".to_owned()],
                    other: None,
                }),
                ..base_item("Choice")
            }],
            completed: false,
            answer: None,
            allow_freeform: false,
            freeform_label: None,
            freeform_placeholder: None,
            mask_input: false,
            freeform_default: None,
        },
    ];

    let mut wizard = WizardModalState::new("Pick".to_owned(), steps, 0, None, WizardModalMode::MultiStep);

    let result = wizard.handle_key_event(
        &make_key_with_modifiers(KeyCode::Char('n'), KeyModifiers::CONTROL),
        ModalKeyModifiers { control: true, alt: false, command: false },
    );
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(wizard.current_step, 1);
    assert!(!wizard.steps[0].completed);
}
#[test]
fn wizard_inline_custom_note_sets_other_answer_and_submits_on_enter() {
    let steps = vec![WizardStep {
        multi_select: false,
        title: "Q1".to_owned(),
        question: "Pick".to_owned(),
        items: vec![
            InlineListItem {
                title: "Option A".to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "q1".to_owned(),
                    selected: vec!["Option A".to_owned()],
                    other: None,
                }),
                ..base_item("Option A")
            },
            InlineListItem {
                title: "Custom note".to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "q1".to_owned(),
                    selected: vec![],
                    other: Some(String::new()),
                }),
                ..base_item("Custom note")
            },
        ],
        completed: false,
        answer: None,
        allow_freeform: true,
        freeform_label: Some("Custom note".to_string()),
        freeform_placeholder: Some("Type your response...".to_string()),
        mask_input: false,
        freeform_default: None,
    }];

    let mut wizard = WizardModalState::new("Pick".to_owned(), steps, 0, None, WizardModalMode::MultiStep);

    let result = wizard.handle_key_event(&make_key(KeyCode::Down), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));

    let result = wizard.handle_key_event(&make_key(KeyCode::Char('m')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    let result = wizard.handle_key_event(&make_key(KeyCode::Char('e')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));

    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => {
            assert_eq!(selections.len(), 1);
            match &selections[0] {
                InlineListSelection::RequestUserInputAnswer { other, .. } => {
                    assert_eq!(other.as_deref(), Some("me"));
                }
                other => panic!("unexpected selection: {other:?}"),
            }
        }
        other => panic!("Expected submit, got: {other:?}"),
    }
}
#[test]
fn wizard_inline_custom_note_uses_default_on_empty_enter() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![single_custom_note_step(Some("10m"))],
        0,
        None,
        WizardModalMode::MultiStep,
    );

    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => {
            assert_eq!(selections.len(), 1);
            match &selections[0] {
                InlineListSelection::RequestUserInputAnswer { other, .. } => {
                    assert_eq!(other.as_deref(), Some("10m"));
                }
                other => panic!("unexpected selection: {other:?}"),
            }
        }
        other => panic!("Expected submit, got: {other:?}"),
    }
}
#[test]
fn wizard_inline_custom_note_accepts_empty_string_default_on_enter() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![single_custom_note_step(Some(""))],
        0,
        None,
        WizardModalMode::MultiStep,
    );

    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => {
            assert_eq!(selections.len(), 1);
            match &selections[0] {
                InlineListSelection::RequestUserInputAnswer { other, .. } => {
                    assert_eq!(other.as_deref(), Some(""));
                }
                other => panic!("unexpected selection: {other:?}"),
            }
        }
        other => panic!("Expected submit, got: {other:?}"),
    }
}
#[test]
fn wizard_inline_custom_note_without_default_still_requires_input() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![single_custom_note_step(None)],
        0,
        None,
        WizardModalMode::MultiStep,
    );

    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert!(wizard.notes_active());
}
#[test]
fn wizard_inline_custom_note_typed_text_overrides_default() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![single_custom_note_step(Some("10m"))],
        0,
        None,
        WizardModalMode::MultiStep,
    );

    let _ = wizard.handle_key_event(&make_key(KeyCode::Char('2')), ModalKeyModifiers::default());
    let _ = wizard.handle_key_event(&make_key(KeyCode::Char('0')), ModalKeyModifiers::default());
    let _ = wizard.handle_key_event(&make_key(KeyCode::Char('m')), ModalKeyModifiers::default());

    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => match &selections[0] {
            InlineListSelection::RequestUserInputAnswer { other, .. } => {
                assert_eq!(other.as_deref(), Some("20m"));
            }
            other => panic!("unexpected selection: {other:?}"),
        },
        other => panic!("Expected submit, got: {other:?}"),
    }
}
#[test]
fn wizard_multistep_mouse_click_uses_default_submission_path() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![single_custom_note_step(Some("10m"))],
        0,
        None,
        WizardModalMode::MultiStep,
    );

    let result = wizard.handle_mouse_click(0);
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => match &selections[0] {
            InlineListSelection::RequestUserInputAnswer { other, .. } => {
                assert_eq!(other.as_deref(), Some("10m"));
            }
            other => panic!("unexpected selection: {other:?}"),
        },
        other => panic!("Expected submit, got: {other:?}"),
    }
}
#[test]
fn wizard_multistep_numeric_select_submits() {
    let steps = vec![WizardStep {
        multi_select: false,
        title: "Q1".to_owned(),
        question: "Pick".to_owned(),
        items: vec![
            InlineListItem {
                title: "Choice A".to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "q1".to_owned(),
                    selected: vec!["Choice A".to_owned()],
                    other: None,
                }),
                ..base_item("Choice A")
            },
            InlineListItem {
                title: "Choice B".to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "q1".to_owned(),
                    selected: vec!["Choice B".to_owned()],
                    other: None,
                }),
                ..base_item("Choice B")
            },
        ],
        completed: false,
        answer: None,
        allow_freeform: false,
        freeform_label: None,
        freeform_placeholder: None,
        mask_input: false,
        freeform_default: None,
    }];

    let mut wizard = WizardModalState::new("Pick".to_owned(), steps, 0, None, WizardModalMode::MultiStep);

    let result = wizard.handle_key_event(&make_key(KeyCode::Char('2')), ModalKeyModifiers::default());
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => {
            assert_eq!(selections.len(), 1);
            match &selections[0] {
                InlineListSelection::RequestUserInputAnswer { selected, .. } => {
                    assert_eq!(selected, &vec!["Choice B".to_owned()]);
                }
                other => panic!("unexpected selection: {other:?}"),
            }
        }
        other => panic!("Expected submit, got: {other:?}"),
    }
}

#[test]
fn wizard_multi_select_keeps_focus_independent_and_returns_checked_options_with_note() {
    let items = ["Alpha", "Beta", "Gamma"]
        .into_iter()
        .map(|label| {
            InlineListItem::new(
                label,
                Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "features".into(),
                    selected: vec![label.into()],
                    other: None,
                }),
            )
        })
        .collect();
    let mut wizard = WizardModalState::new(
        "Choose".into(),
        vec![WizardStep {
            multi_select: true,
            title: "Features".into(),
            question: "Choose features?".into(),
            items,
            completed: false,
            answer: None,
            allow_freeform: true,
            freeform_label: None,
            freeform_placeholder: None,
            mask_input: false,
            freeform_default: None,
        }],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    assert!(matches!(
        wizard.handle_key_event(&KeyEvent::from(KeyCode::Enter), ModalKeyModifiers::default()),
        ModalListKeyResult::HandledNoRedraw
    ));
    let modifiers = ModalKeyModifiers::default();
    wizard.handle_key_event(&KeyEvent::from(KeyCode::Char(' ')), modifiers);
    wizard.handle_key_event(&KeyEvent::from(KeyCode::Down), modifiers);
    wizard.handle_key_event(&KeyEvent::from(KeyCode::Down), modifiers);
    wizard.handle_key_event(&KeyEvent::from(KeyCode::Char(' ')), modifiers);
    wizard.handle_key_event(&KeyEvent::from(KeyCode::Up), modifiers);
    wizard.steps[0].notes = "Also Delta".into();
    let mut submitted = wizard.clone();
    assert!(matches!(submitted.handle_key_event(&KeyEvent::from(KeyCode::Enter), modifiers),
    ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(answers))))
    if answers == vec![InlineListSelection::RequestUserInputAnswer {
        question_id: "features".into(), selected: vec!["Alpha".into(), "Gamma".into()], other: Some("Also Delta".into()),
    }]));
    wizard.handle_key_event(&KeyEvent::from(KeyCode::Down), modifiers);
    wizard.handle_key_event(&KeyEvent::from(KeyCode::Char(' ')), modifiers);
    assert!(matches!(wizard.handle_key_event(&KeyEvent::from(KeyCode::Enter), modifiers),
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(answers))))
        if matches!(answers.first(), Some(InlineListSelection::RequestUserInputAnswer { selected, .. }) if selected == &["Alpha"])));
}

#[test]
fn wizard_multi_select_custom_note_click_opens_editor_without_toggling_choices() {
    let mut step = single_custom_note_step(None);
    step.multi_select = true;
    let custom_index = step.items.iter().position(|item| {
        matches!(item.selection.as_ref(), Some(InlineListSelection::RequestUserInputAnswer { selected, other: Some(_), .. }) if selected.is_empty())
    }).unwrap();
    let mut wizard = WizardModalState::new("Choose".into(), vec![step], 0, None, WizardModalMode::MultiStep);
    assert!(matches!(wizard.handle_mouse_click(custom_index), ModalListKeyResult::Redraw));
    assert!(wizard.steps[0].notes_active);
    assert!(wizard.steps[0].checked_indices.is_empty());
    wizard.handle_key_event(&make_key(KeyCode::Char('Z')), ModalKeyModifiers::default());
    assert!(matches!(wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default()),
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(answers))))
        if matches!(answers.first(), Some(InlineListSelection::RequestUserInputAnswer { selected, other, .. }) if selected.is_empty() && other.as_deref() == Some("Z"))));
}

fn freeform_answer_step(labels: &[&str], multi_select: bool) -> WizardStep {
    WizardStep {
        multi_select,
        title: "Q1".to_owned(),
        question: "Pick".to_owned(),
        items: labels
            .iter()
            .map(|label| InlineListItem {
                title: (*label).to_owned(),
                selection: Some(InlineListSelection::RequestUserInputAnswer {
                    question_id: "q1".to_owned(),
                    selected: vec![(*label).to_owned()],
                    other: None,
                }),
                ..base_item(label)
            })
            .collect(),
        completed: false,
        answer: None,
        allow_freeform: true,
        freeform_label: Some("Custom note".to_owned()),
        freeform_placeholder: Some("Type your response...".to_owned()),
        mask_input: false,
        freeform_default: None,
    }
}

#[test]
fn wizard_freeform_typing_starts_notes_and_submits_with_highlighted_answer() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(&["Choice A", "Choice B"], false)],
        0,
        None,
        WizardModalMode::MultiStep,
    );

    for ch in ['t', 'h', 'e'] {
        let result = wizard.handle_key_event(&make_key(KeyCode::Char(ch)), ModalKeyModifiers::default());
        assert!(matches!(result, ModalListKeyResult::Redraw));
    }
    assert!(wizard.steps[0].notes_active);
    assert_eq!(wizard.steps[0].notes, "the");

    let result = wizard.handle_key_event(&make_key(KeyCode::Enter), ModalKeyModifiers::default());
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => {
            assert_eq!(selections.len(), 1);
            match &selections[0] {
                InlineListSelection::RequestUserInputAnswer { selected, other, .. } => {
                    assert_eq!(selected, &vec!["Choice A".to_owned()]);
                    assert_eq!(other.as_deref(), Some("the"));
                }
                other => panic!("unexpected selection: {other:?}"),
            }
        }
        other => panic!("Expected submit, got: {other:?}"),
    }
}

#[test]
fn wizard_freeform_space_types_for_single_select_but_toggles_multi_select() {
    let mut single = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(&["Choice A", "Choice B"], false)],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    let result = single.handle_key_event(&make_key(KeyCode::Char(' ')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert!(single.steps[0].notes_active);
    let result = single.handle_key_event(&make_key(KeyCode::Char('x')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(single.steps[0].notes, " x");

    let mut multi = WizardModalState::new(
        "Choose".to_owned(),
        vec![freeform_answer_step(&["Alpha", "Beta"], true)],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    let result = multi.handle_key_event(&make_key(KeyCode::Char(' ')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert!(!multi.steps[0].notes_active);
    assert_eq!(multi.steps[0].checked_indices, vec![0]);
    let result = multi.handle_key_event(&make_key(KeyCode::Char('q')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(multi.steps[0].notes, "q");
}

#[test]
fn wizard_digits_submit_when_shortcuts_available_but_type_when_crowded() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(&["Choice A", "Choice B"], false)],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    let result = wizard.handle_key_event(&make_key(KeyCode::Char('2')), ModalKeyModifiers::default());
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => match &selections[0] {
            InlineListSelection::RequestUserInputAnswer { selected, other, .. } => {
                assert_eq!(selected, &vec!["Choice B".to_owned()]);
                assert_eq!(other, &None);
            }
            other => panic!("unexpected selection: {other:?}"),
        },
        other => panic!("Expected submit, got: {other:?}"),
    }

    let mut crowded = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(
            &["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8", "C9", "C10"],
            false,
        )],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    assert!(!crowded.numbered_shortcuts());
    let result = crowded.handle_key_event(&make_key(KeyCode::Char('2')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(crowded.steps[0].notes, "2");
    assert!(!crowded.steps[0].completed);
}

#[test]
fn wizard_typing_stays_unbound_without_freeform_or_note_support() {
    let mut strict_step = freeform_answer_step(&["Choice A", "Choice B"], false);
    strict_step.allow_freeform = false;
    let mut strict = WizardModalState::new("Pick".to_owned(), vec![strict_step], 0, None, WizardModalMode::MultiStep);
    let result = strict.handle_key_event(&make_key(KeyCode::Char('x')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::NotHandled));

    let mut model_step = wizard_step_with_options(2);
    model_step.allow_freeform = true;
    for (index, item) in model_step.items.iter_mut().enumerate() {
        item.selection = Some(InlineListSelection::Model(index));
    }
    let mut model = WizardModalState::new("Pick".to_owned(), vec![model_step], 0, None, WizardModalMode::MultiStep);
    let result = model.handle_key_event(&make_key(KeyCode::Char('x')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::NotHandled));
}

#[test]
fn wizard_search_consumes_typing_before_freeform_notes() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(&["Choice A", "Choice B"], false)],
        0,
        Some(InlineListSearchConfig {
            label: "Filter".to_owned(),
            placeholder: None,
            fuzzy: false,
        }),
        WizardModalMode::MultiStep,
    );
    let result = wizard.handle_key_event(&make_key(KeyCode::Char('x')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(wizard.search.as_ref().map(|search| search.query.as_str()), Some("x"));
    assert!(!wizard.steps[0].notes_active);
    assert!(wizard.steps[0].notes.is_empty());
}

#[test]
fn wizard_freeform_control_bytes_keep_dedicated_paths() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(&["Choice A", "Choice B"], false)],
        0,
        None,
        WizardModalMode::MultiStep,
    );

    // Raw ETX (a Ctrl+C byte that bypassed terminal normalization) must
    // interrupt, never land in the notes editor.
    let result = wizard.handle_key_event(&make_key(KeyCode::Char('\u{3}')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Cancel(InlineEvent::Interrupt)));
    assert!(wizard.steps[0].notes.is_empty());

    // Tab/CR bytes fall through exactly as before freeform typing existed.
    for code in [KeyCode::Char('\t'), KeyCode::Char('\r')] {
        let result = wizard.handle_key_event(&make_key(code), ModalKeyModifiers::default());
        assert!(matches!(result, ModalListKeyResult::NotHandled));
    }
    assert!(!wizard.steps[0].notes_active);
    assert!(wizard.steps[0].notes.is_empty());

    // Asymmetric control: a printable char still starts the editor.
    let result = wizard.handle_key_event(&make_key(KeyCode::Char('x')), ModalKeyModifiers::default());
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert_eq!(wizard.steps[0].notes, "x");
}

#[test]
fn wizard_multistep_mouse_click_submits_non_selected_row_on_first_click() {
    let mut wizard = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(&["Choice A", "Choice B", "Choice C"], false)],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    assert_eq!(wizard.steps[0].list.list_state.selected(), Some(0));

    let result = wizard.handle_mouse_click(2);
    match result {
        ModalListKeyResult::Submit(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Wizard(
            selections,
        )))) => match &selections[0] {
            InlineListSelection::RequestUserInputAnswer { selected, .. } => {
                assert_eq!(selected, &vec!["Choice C".to_owned()]);
            }
            other => panic!("unexpected selection: {other:?}"),
        },
        other => panic!("Expected submit on first click, got: {other:?}"),
    }
}

#[test]
fn wizard_multistep_mouse_click_on_empty_custom_note_opens_editor() {
    let mut step = freeform_answer_step(&["Option A"], false);
    step.items.push(InlineListItem {
        title: "Custom note".to_owned(),
        selection: Some(InlineListSelection::RequestUserInputAnswer {
            question_id: "q1".to_owned(),
            selected: vec![],
            other: Some(String::new()),
        }),
        ..base_item("Custom note")
    });
    let mut wizard = WizardModalState::new("Pick".to_owned(), vec![step], 0, None, WizardModalMode::MultiStep);

    let result = wizard.handle_mouse_click(1);
    assert!(matches!(result, ModalListKeyResult::Redraw));
    assert!(wizard.steps[0].notes_active);
    assert!(!wizard.steps[0].completed);
}

#[test]
fn wizard_instructions_hide_next_question_hint_for_single_step() {
    let single = WizardModalState::new(
        "Pick".to_owned(),
        vec![freeform_answer_step(&["Choice A", "Choice B"], false)],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    assert_eq!(
        single.instruction_lines(),
        vec![
            "type to add notes | enter to submit answer".to_string(),
            "esc to interrupt".to_string()
        ]
    );

    let double = WizardModalState::new(
        "Pick".to_owned(),
        vec![
            freeform_answer_step(&["Choice A", "Choice B"], false),
            freeform_answer_step(&["Choice A", "Choice B"], false),
        ],
        0,
        None,
        WizardModalMode::MultiStep,
    );
    assert_eq!(
        double.instruction_lines(),
        vec![
            "type to add notes | enter to submit answer".to_string(),
            "ctrl + n next question | esc to interrupt".to_string()
        ]
    );

    let mut strict_step = freeform_answer_step(&["Choice A", "Choice B"], false);
    strict_step.allow_freeform = false;
    let strict = WizardModalState::new("Pick".to_owned(), vec![strict_step], 0, None, WizardModalMode::MultiStep);
    assert_eq!(
        strict.instruction_lines(),
        vec!["enter to submit answer".to_string(), "esc to interrupt".to_string()]
    );
}
