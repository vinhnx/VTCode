use super::*;

#[test]
fn down_opens_local_agents_drawer_when_input_is_empty() {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
    });
    session.close_transient();

    let event = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));

    assert!(event.is_none());
    assert!(session.local_agents_visible());
}
#[test]
fn new_local_agent_auto_opens_drawer() {
    let mut session = app_session_with_input("", 0);

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
    });

    assert!(session.local_agents_visible());
}
#[test]
fn local_agents_window_captures_keys_but_keeps_status_line() {
    let mut session = app_session_with_input("draft command", "draft command".len());

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
    });
    let _ = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));

    assert!(session.local_agents_visible());
    assert!(!session.core.input_enabled());
    assert!(!session.core.build_input_widget_data(VIEW_WIDTH, 1).cursor_should_be_visible);

    let lines = rendered_app_session_lines(&mut session, 20);
    // Inline bottom-dock: the input/status region stays painted above the
    // panel so the background indicator remains clickable.
    assert!(session.core.input_area().is_some());
    assert!(session.core.bottom_panel_area().is_some());
    assert!(lines.iter().any(|line| line.contains("Local Agents")), "inline panel should render, got: {lines:?}");
}
#[test]
fn closing_local_agents_drawer_restores_input_and_draft() {
    let mut session = app_session_with_input("draft command", "draft command".len());

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
    });
    let _ = rendered_app_session_lines(&mut session, 20);

    let event = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    assert!(event.is_none());
    assert!(!session.local_agents_visible());
    assert!(session.core.input_enabled());
    assert!(session.core.build_input_widget_data(VIEW_WIDTH, 1).cursor_should_be_visible);
    assert_eq!(session.core.input_manager.content(), "draft command");

    let lines = rendered_app_session_lines(&mut session, 20);
    assert!(session.core.input_area().is_some());
    assert!(
        lines.iter().any(|line| line.contains("draft command")),
        "composer should re-render its preserved draft"
    );
}
#[test]
fn local_agents_drawer_navigation_works_with_existing_draft() {
    let mut session = app_session_with_input("draft command", "draft command".len());

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![
            sample_local_agent_entry_with_id("agent-1", "rust-engineer", app_types::LocalAgentKind::Delegated),
            sample_local_agent_entry_with_id("agent-2", "qa-reviewer", app_types::LocalAgentKind::Delegated),
        ],
    });

    let down = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(down.is_none());

    let enter = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        enter,
        Some(app_types::InlineEvent::WatchSubagentTranscript(Some(id))) if id == "agent-2"
    ));
    assert_eq!(session.core.input_manager.content(), "draft command");
}
#[test]
fn panel_shortcuts_leave_an_edited_draft_to_the_composer() {
    let mut session = app_session_with_input("draft command", "draft".len());
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![
            sample_local_agent_entry_with_id("agent-1", "rust-engineer", app_types::LocalAgentKind::Delegated),
            sample_local_agent_entry_with_id("agent-2", "qa-reviewer", app_types::LocalAgentKind::Delegated),
        ],
    });
    assert!(session.local_agents_visible());
    let hint = |session: &mut AppSession| rendered_app_session_lines(session, 20).join("\n");
    assert!(!hint(&mut session).contains("Ctrl+K stop"), "the key edits the draft now");

    let end = session.process_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
    assert!(end.is_none());
    assert_eq!(session.core.input_manager.cursor(), "draft command".len());
    assert!(!hint(&mut session).contains("expanded"));

    session.core.input_manager.set_cursor("draft".len());
    let delete = session.process_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    assert!(delete.is_none(), "no agent may be stopped: {delete:?}");
    assert_eq!(session.core.input_manager.content(), "draft");

    for key in ['x', 'n', 'p'] {
        let event = session.process_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL));
        assert!(!matches!(event, Some(app_types::InlineEvent::Submit(_))), "Ctrl+{key}: {event:?}");
        assert!(session.core.input_enabled(), "Ctrl+{key} must not move the focus");
    }

    // Choosing a row hands the shortcuts to the panel.
    let _ = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(hint(&mut session).contains("Ctrl+K stop"));
    let stop = session.process_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    assert!(matches!(stop, Some(app_types::InlineEvent::Submit(_))), "{stop:?}");
}
#[test]
fn new_background_local_agent_does_not_auto_open_drawer() {
    let mut session = app_session_with_input("", 0);

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Background)],
    });

    assert!(!session.local_agents_visible());
}
#[test]
fn exec_session_entry_does_not_auto_open_drawer() {
    let mut session = app_session_with_input("", 0);

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::ExecSession)],
    });

    assert!(!session.local_agents_visible());
}
#[test]
fn mixed_local_agents_keep_exec_session_selection_when_snapshot_changes() {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![
            sample_local_agent_entry_with_id("agent-1", "rust-engineer", app_types::LocalAgentKind::Delegated),
            sample_local_agent_entry_with_id("managed-1", "managed-worker", app_types::LocalAgentKind::Background),
            sample_local_agent_entry_with_id("exec-42", "cargo test", app_types::LocalAgentKind::ExecSession),
        ],
    });
    session.handle_command(app_types::InlineCommand::ShowTransient {
        request: Box::new(app_types::TransientRequest::LocalAgents(app_types::LocalAgentsTransientRequest {
            visible: Some(true),
        })),
    });

    for _ in 0..2 {
        assert!(session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)).is_none());
    }

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![
            sample_local_agent_entry_with_id("agent-1", "rust-engineer", app_types::LocalAgentKind::Delegated),
            sample_local_agent_entry_with_id("managed-1", "managed-worker", app_types::LocalAgentKind::Background),
            {
                let mut entry = sample_local_agent_entry_with_id(
                    "exec-42",
                    "cargo test --locked",
                    app_types::LocalAgentKind::ExecSession,
                );
                entry.status = crate::tui::core_tui::types::LocalAgentStatus::Exited { code: Some(0) };
                entry.preview = "finished".to_string();
                entry
            },
        ],
    });

    let inspect = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        inspect,
        Some(app_types::InlineEvent::ExecSessionAction { id, action })
            if id == "exec-42" && action == app_types::ExecSessionAction::Inspect
    ));
}
#[test]
fn exec_session_drawer_actions_route_to_runloop_events() {
    for (key, expected_action) in [
        (KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), app_types::ExecSessionAction::Inspect),
        (
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
            app_types::ExecSessionAction::GracefulTerminate,
        ),
        (
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
            app_types::ExecSessionAction::ForceTerminateOrClose,
        ),
        (KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL), app_types::ExecSessionAction::Focus),
        (KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL), app_types::ExecSessionAction::Preview),
    ] {
        let mut session = app_session_with_input("", 0);
        session.handle_command(app_types::InlineCommand::SetLocalAgents {
            entries: vec![sample_local_agent_entry_with_id(
                "exec-42",
                "cargo test",
                app_types::LocalAgentKind::ExecSession,
            )],
        });
        session.handle_command(app_types::InlineCommand::ShowTransient {
            request: Box::new(app_types::TransientRequest::LocalAgents(app_types::LocalAgentsTransientRequest {
                visible: Some(true),
            })),
        });

        let event = session.process_key(key);
        assert!(matches!(
            event,
            Some(app_types::InlineEvent::ExecSessionAction { id, action })
                if id == "exec-42" && action == expected_action
        ));
    }
}
#[test]
fn ctrl_r_still_opens_history_picker_for_non_exec_local_agents() {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
    });

    let event = session.process_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));

    assert!(event.is_none());
    assert!(session.history_picker_state.active);
}
#[test]
fn auto_opened_local_agents_window_closes_when_delegated_work_finishes() {
    let mut running = sample_local_agent_entry_with_id("a1", "running-agent", app_types::LocalAgentKind::Delegated);
    running.status = crate::tui::core_tui::types::LocalAgentStatus::Running;
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![running.clone()] });
    assert!(session.local_agents_visible());

    let mut done = running;
    done.status = crate::tui::core_tui::types::LocalAgentStatus::Completed;
    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![done] });
    assert!(!session.local_agents_visible(), "auto-opened window should close once live delegated work finishes");
}
#[test]
fn auto_opened_local_agents_drawer_closes_after_last_delegated_entry_is_removed() {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
    });

    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![] });

    assert!(!session.local_agents_visible());
}
#[test]
fn manually_opened_empty_local_agents_drawer_stays_open() {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::ShowTransient {
        request: Box::new(app_types::TransientRequest::LocalAgents(app_types::LocalAgentsTransientRequest {
            visible: Some(true),
        })),
    });
    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![] });

    assert!(session.local_agents_visible());

    let lines = rendered_app_session_lines(&mut session, 20);
    assert!(
        lines.iter().any(|line| line.contains("No local agents yet")),
        "drawer should remain visible and show the empty state"
    );
}
#[test]
fn settled_child_dismisses_the_auto_opened_panel_even_while_the_turn_runs() {
    // A finished or failed child dismisses the auto-opened panel at once,
    // even when the parent turn runs on (it may do minutes of other work
    // after consuming the result). A later spawn reopens the panel.
    for settled in [
        crate::tui::core_tui::types::LocalAgentStatus::Completed,
        crate::tui::core_tui::types::LocalAgentStatus::Failed,
    ] {
        let mut running = sample_local_agent_entry_with_id("a1", "explorer", app_types::LocalAgentKind::Delegated);
        running.status = crate::tui::core_tui::types::LocalAgentStatus::Running;
        let mut done = running.clone();
        done.status = settled;
        let mut session = app_session_with_input("", 0);
        set_app_session_busy_status(&mut session);
        session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![running] });
        assert!(session.local_agents_visible());

        session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![done] });
        assert!(
            !session.local_agents_visible(),
            "settled child dismisses the auto-opened panel without waiting for the turn"
        );
    }
}
#[test]
fn auto_open_blocked_by_a_palette_opens_once_the_palette_closes() {
    let mut session = app_session_with_input("", 0);
    let _ = session.process_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert!(session.history_picker_state.active, "premise: a blocking transient is open");

    let mut running = sample_local_agent_entry_with_id("a1", "explorer", app_types::LocalAgentKind::Delegated);
    running.status = crate::tui::core_tui::types::LocalAgentStatus::Running;
    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![running] });
    assert!(!session.local_agents_visible(), "auto-open must not steal the open picker");

    session.close_transient();
    assert!(session.local_agents_visible(), "the blocked auto-open is retried when the picker closes");
}
#[test]
fn blocked_auto_open_is_dropped_when_the_child_already_finished() {
    let mut session = app_session_with_input("", 0);
    let _ = session.process_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    let mut done = sample_local_agent_entry_with_id("a1", "explorer", app_types::LocalAgentKind::Delegated);
    done.status = crate::tui::core_tui::types::LocalAgentStatus::Completed;
    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![done] });

    session.close_transient();
    assert!(!session.local_agents_visible(), "no live child, no late auto-open");
}
#[test]
fn panel_title_names_local_agents_only_when_delegated_children_are_listed() {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Background)],
    });
    session.handle_command(app_types::InlineCommand::ShowTransient {
        request: Box::new(app_types::TransientRequest::LocalAgents(app_types::LocalAgentsTransientRequest {
            visible: Some(true),
        })),
    });
    let lines = rendered_app_session_lines(&mut session, 20);
    assert!(lines.iter().any(|line| line.contains("Background")), "background only: {lines:?}");
    assert!(!lines.iter().any(|line| line.contains("Local Agents")), "background only: {lines:?}");

    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![
            sample_local_agent_entry(app_types::LocalAgentKind::Background),
            sample_local_agent_entry_with_id("a1", "explorer", app_types::LocalAgentKind::Delegated),
        ],
    });
    let lines = rendered_app_session_lines(&mut session, 20);
    assert!(lines.iter().any(|line| line.contains("Local Agents")), "with a child: {lines:?}");
    assert!(lines.iter().any(|line| line.contains("1 local agent")), "with a child: {lines:?}");
}

/// A new agent opens the panel by itself. It must not take over a message the
/// user types to the main agent, during its turn or after.
#[test]
fn typed_message_is_sent_while_the_auto_opened_panel_shows() {
    for (turn_active, text) in [(true, "look at b.rs too"), (false, "next task"), (true, "/quit")] {
        let mut session = app_session_with_input("", 0);
        session.core.turn_active = turn_active;
        session.handle_command(app_types::InlineCommand::SetLocalAgents {
            entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
        });
        assert!(session.local_agents_visible());
        // Navigating first proves that typing takes the focus back.
        let _ = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        for ch in text.chars() {
            let _ = session.process_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert!(session.core.input_enabled(), "the composer owns the cursor while typing");

        let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        match (turn_active, text, &event) {
            (_, "/quit", Some(app_types::InlineEvent::Exit)) => {}
            (true, _, Some(app_types::InlineEvent::Steer(value))) if value.text == text => {}
            (false, _, Some(app_types::InlineEvent::Submit(value))) if value.text == text => {}
            other => panic!("{text:?} was not sent: {other:?}"),
        }
        assert_eq!(session.core.input_manager.content(), "");
    }
}
