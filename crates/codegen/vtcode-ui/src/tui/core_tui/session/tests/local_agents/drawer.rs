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
    assert!(lines.iter().any(|line| line.contains("Background")), "inline panel should render, got: {lines:?}");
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
        Some(app_types::InlineEvent::WatchBackgroundTranscript(Some(target))) if target.id == "agent-2"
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
    assert!(!hint(&mut session).contains("Ctrl+X stop"), "the key edits the draft now");

    let end = session.process_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
    assert!(end.is_none());
    assert_eq!(session.core.input_manager.cursor(), "draft command".len());
    assert!(!session.local_agents_is_expanded());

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
    assert!(hint(&mut session).contains("Ctrl+X stop"));
    let stop = session.process_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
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

    let open = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        open,
        Some(app_types::InlineEvent::WatchBackgroundTranscript(Some(target)))
            if target.id == "exec-42" && target.kind == app_types::LocalAgentKind::ExecSession
    ));
}
fn open_panel_with(entries: Vec<LocalAgentEntry>) -> AppSession {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries });
    session.handle_command(app_types::InlineCommand::ShowTransient {
        request: Box::new(app_types::TransientRequest::LocalAgents(app_types::LocalAgentsTransientRequest {
            visible: Some(true),
        })),
    });
    session
}

/// What a key sends, in short: a submitted command, or a session action.
fn sent(session: &mut AppSession, key: char) -> Option<String> {
    match session.process_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL)) {
        Some(app_types::InlineEvent::Submit(value)) => Some(value.text.to_string()),
        Some(app_types::InlineEvent::ExecSessionAction { id, action }) => Some(format!("{action:?} {id}")),
        None => None,
        other => panic!("unexpected event: {other:?}"),
    }
}

/// The first press asks work to stop, the next one forces it, and a press on
/// finished work removes it. The former stop key does the same.
#[test]
fn ctrl_x_stops_then_forces_then_removes() {
    use crate::tui::core_tui::types::LocalAgentStatus::{Completed, Exited, Running, Stopped};
    use app_types::LocalAgentKind::{Background, Delegated, ExecSession};

    for key in ['x', 'k'] {
        for (kind, done, stop, force, remove) in [
            (Delegated, Completed, "/agent close t1", "/agent close t1", Some("/agent close t1")),
            (Background, Stopped, "/subprocesses stop t1", "/subprocesses cancel t1", None),
            (
                ExecSession,
                Exited { code: Some(143) },
                "GracefulTerminate t1",
                "ForceTerminateOrClose t1",
                Some("ForceTerminateOrClose t1"),
            ),
        ] {
            let mut entry = sample_local_agent_entry_with_id("t1", "task", kind);
            entry.status = Running;
            let mut session = open_panel_with(vec![entry.clone()]);
            let screen = |session: &mut AppSession| rendered_app_session_lines(session, 24).join("\n");
            assert!(screen(&mut session).contains("Ctrl+X stop"), "{kind:?}");

            assert_eq!(sent(&mut session, key).as_deref(), Some(stop), "{kind:?}");
            assert!(screen(&mut session).contains("task · stopping"), "{kind:?}");
            // A refresh that still shows the row running keeps the request.
            session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![entry.clone()] });
            assert_eq!(screen(&mut session).contains("Ctrl+X force stop"), kind != Delegated, "{kind:?}");
            assert_eq!(sent(&mut session, key).as_deref(), Some(force), "{kind:?}");

            entry.status = done;
            session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![entry] });
            assert_eq!(screen(&mut session).contains("Ctrl+X remove"), remove.is_some(), "{kind:?}");
            assert_eq!(sent(&mut session, key).as_deref(), remove, "{kind:?}");
            assert!(session.local_agents_visible(), "{kind:?}: the panel stays open");
        }
    }
}
#[test]
fn ctrl_r_types_into_a_command_and_ctrl_p_moves_up() {
    let mut session = open_panel_with(vec![
        sample_local_agent_entry_with_id("exec-1", "cargo test", app_types::LocalAgentKind::ExecSession),
        sample_local_agent_entry_with_id("exec-2", "cargo bench", app_types::LocalAgentKind::ExecSession),
    ]);
    let _ = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(sent(&mut session, 'r').as_deref(), Some("Focus exec-2"));
    assert_eq!(sent(&mut session, 'p'), None);
    assert_eq!(sent(&mut session, 'r').as_deref(), Some("Focus exec-1"));
}
#[test]
fn entries_are_grouped_with_live_work_first_and_headings_are_skipped() {
    use crate::tui::core_tui::types::LocalAgentStatus;
    use app_types::LocalAgentKind::{Background, Delegated, ExecSession};

    let entry = |id: &str, kind, status| {
        let mut entry = sample_local_agent_entry_with_id(id, id, kind);
        entry.status = status;
        entry
    };
    let mut session = open_panel_with(vec![
        entry("build", ExecSession, LocalAgentStatus::Running),
        entry("old-agent", Delegated, LocalAgentStatus::Failed),
        entry("worker", Background, LocalAgentStatus::Running),
    ]);
    let lines = rendered_app_session_lines(&mut session, 30);
    let row = |text: &str| {
        lines
            .iter()
            .position(|line| line.contains(text))
            .unwrap_or_else(|| panic!("{text} missing: {lines:?}"))
    };
    let order = [
        row("Subagents · 1 running · 1 failed"),
        row("worker · running"),
        row("old-agent · failed"),
        row("Commands · 1 running"),
        row("build · running"),
    ];
    assert!(order.is_sorted(), "{order:?} in {lines:?}");

    let mut visited = Vec::new();
    for _ in 0..3 {
        let _ = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        visited.push(match session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)) {
            Some(app_types::InlineEvent::WatchBackgroundTranscript(Some(target))) => target.id,
            other => panic!("{other:?}"),
        });
        let _ = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    }
    assert_eq!(visited, ["old-agent", "build", "worker"]);
}
#[test]
fn a_long_label_does_not_hide_the_state_of_its_row() {
    let label = "worker: ".to_string() + &"inspect the parser ".repeat(12);
    let mut session = open_panel_with(vec![sample_local_agent_entry_with_id(
        "agent-1",
        &label,
        app_types::LocalAgentKind::Delegated,
    )]);
    let lines = rendered_app_session_lines(&mut session, 20);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("worker: inspect") && line.contains("… · running")),
        "{lines:?}"
    );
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
        lines.iter().any(|line| line.contains("No background work yet")),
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
fn a_group_without_entries_shows_no_heading() {
    for (kind, shown, hidden) in [
        (app_types::LocalAgentKind::Background, "Subagents", "Commands"),
        (app_types::LocalAgentKind::ExecSession, "Commands", "Subagents"),
    ] {
        let mut session = open_panel_with(vec![sample_local_agent_entry(kind)]);
        let screen = rendered_app_session_lines(&mut session, 24).join("\n");
        assert!(screen.contains(shown), "{kind:?}: {screen}");
        assert!(!screen.contains(hidden), "{kind:?}: {screen}");
    }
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
