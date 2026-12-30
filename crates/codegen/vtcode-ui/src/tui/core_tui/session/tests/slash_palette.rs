#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::super::*;
use super::helpers::*;

#[test]
fn busy_slash_palette_stop_submits_on_single_enter() {
    let mut session = session_with_slash_palette_commands();
    session.handle_command(app_types::InlineCommand::SetInputStatus {
        left: Some("Running command: cargo test".to_string()),
        right: None,
    });

    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
    ] {
        let event = session.process_key(key);
        assert!(event.is_none());
    }

    // Single-Enter ergonomics: Enter completes + submits in one keypress.
    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(event, Some(app_types::InlineEvent::Interrupt)));
    assert!(session.slash_palette.suggestions().is_empty(), "palette should dismiss after submit");
}

#[test]
fn slash_palette_enter_submits_immediate_command() {
    let mut session = session_with_slash_palette_commands();

    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
    ] {
        let event = session.process_key(key);
        assert!(event.is_none());
    }

    // Single-Enter ergonomics: Enter completes + submits in one keypress.
    let submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(submit, Some(app_types::InlineEvent::Submit(value)) if value.trim() == "/new"));
    assert!(session.slash_palette.suggestions().is_empty(), "palette should dismiss after submit");
}

#[test]
fn slash_palette_enter_submits_arg_capable_command() {
    let mut session = session_with_slash_palette_commands();

    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
    ] {
        let event = session.process_key(key);
        assert!(event.is_none());
    }

    // Single-Enter ergonomics: Enter completes + submits in one keypress,
    // even for arg-capable commands (backend handles defaults/pickers).
    let submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(submit, Some(app_types::InlineEvent::Submit(value)) if value.trim() == "/review"));
    assert!(session.slash_palette.suggestions().is_empty());
}

#[test]
fn slash_palette_tab_completes_without_submitting() {
    let mut session = session_with_slash_palette_commands();

    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
    ] {
        let event = session.process_key(key);
        assert!(event.is_none());
    }

    let accept = session.process_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(accept.is_none(), "Tab should accept, not submit");
    assert_eq!(session.core.input_manager.content(), "/new ");
    assert!(session.slash_palette.suggestions().is_empty());
}

#[test]
fn slash_palette_shift_enter_inserts_newline_without_submitting() {
    let mut session = session_with_slash_palette_commands();

    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
    ] {
        let event = session.process_key(key);
        assert!(event.is_none());
    }
    assert!(!session.slash_palette.suggestions().is_empty());

    // Modified Enter must not complete-and-submit: it falls through to the
    // multiline newline path with the palette untouched.
    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    assert!(event.is_none(), "Shift+Enter should insert newline, not submit");
    assert!(session.core.input_manager.content().contains('\n'), "Shift+Enter should insert a newline");
}

#[test]
fn slash_palette_tab_completed_input_remains_editable_and_cancellable() {
    let mut session = session_with_slash_palette_commands();

    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
    ] {
        let _ = session.process_key(key);
    }
    // Tab is the complete-without-run path: it populates the composer and
    // dismisses the palette so the user can edit args before submitting.
    let accept = session.process_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(accept.is_none());
    assert_eq!(session.core.input_manager.content(), "/new ");

    // User can modify the accepted input before sending.
    let _ = session.process_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(session.core.input_manager.content(), "/new x");

    // User can cancel the accepted input with double-Esc.
    let first = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(first.is_none());
    assert_eq!(session.core.input_manager.content(), "/new x");
    let cancel = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(cancel.is_none());
    assert_eq!(session.core.input_manager.content(), "");
}

#[test]
fn control_m_submits_model_command_without_clearing_draft() {
    let mut session = app_session_with_input("draft prompt", "draft prompt".len());

    let event = session.process_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL));

    assert!(
        matches!(event, Some(app_types::InlineEvent::Submit(value)) if value == "/model"),
        "ctrl+m should open the model picker via /model"
    );
    assert_eq!(session.core.input_manager.content(), "draft prompt");
}

#[test]
fn app_question_mark_opens_visible_help_overlay() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    let event = session.process_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));

    assert!(event.is_none());
    assert!(session.has_active_overlay());
    let modal = session.modal_state().expect("help modal should be visible");
    assert_eq!(modal.title, "Keyboard Shortcuts");
    assert!(modal.is_help_modal, "should be a help modal");

    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    assert!(
        lines.iter().any(|line| line.contains("Keyboard Shortcuts")),
        "help overlay should render in the app session"
    );
}

#[test]
fn app_help_command_opens_same_visible_help_overlay() {
    let mut session = app_session_with_input("/help", "/help".len());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    assert!(event.is_none());
    assert!(session.core.input_manager.content().is_empty());
    assert!(session.has_active_overlay());
    let modal = session.modal_state().expect("help modal should be visible");
    assert_eq!(modal.title, "Keyboard Shortcuts");
    assert!(modal.is_help_modal, "should be a help modal");

    let lines = rendered_app_session_lines(&mut session, 32);
    assert!(lines.iter().any(|line| line.contains("Keyboard Shortcuts")), "help overlay should render the title");
}

#[test]
fn slash_palette_hides_entries_for_unmatched_keyword() {
    let mut session = session_with_slash_palette_commands();

    let _ = session.process_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    assert!(
        !session.slash_palette.suggestions().is_empty(),
        "slash palette should show entries after typing '/'"
    );

    for key in [
        KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
    ] {
        let event = session.process_key(key);
        assert!(event.is_none());
    }

    assert!(
        session.slash_palette.suggestions().is_empty(),
        "slash palette should hide entries for unmatched /zzzz"
    );
}

#[test]
fn slash_trigger_auto_shows_inline_lists() {
    let mut session = session_with_slash_palette_commands();
    let _ = session.process_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::CONTROL));
    assert!(!session.inline_lists_visible());

    let _ = session.process_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    assert!(session.inline_lists_visible());
}

#[test]
fn slash_palette_hides_base_input_while_open() {
    let mut session = session_with_slash_palette_commands();

    let _ = session.process_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    assert!(session.slash_palette_visible());

    let lines = rendered_app_session_lines(&mut session, 20);

    // The slash palette owns the input region: the base composer and its status
    // line must not render, leaving a single visible input (the palette's own
    // search field) and a single cursor.
    assert!(session.core.input_area().is_none(), "base input should not render while slash palette is open");
    assert!(session.core.bottom_panel_area().is_some(), "slash panel should occupy the input region");
    assert!(lines.iter().any(|line| line.contains('>')), "slash search field should render");
}

#[test]
fn slash_panel_renders_search_field_above_results() {
    let mut session = session_with_slash_palette_commands();
    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
    ] {
        let _ = session.process_key(key);
    }

    let lines = rendered_app_session_lines(&mut session, 20);
    let search_index = lines
        .iter()
        .position(|line| line.contains('>'))
        .expect("search field should render");
    let item_index = lines
        .iter()
        .position(|line| line.contains("/review"))
        .expect("slash result should render");

    assert!(search_index < item_index);
    // Layout oracle: the exact frame text, not just field-above-result order.
    assert_frame_snapshot!(&lines.join("\n"), @r###"
VT Code (VERSION)






> re
────────────────────────────────────────────────────────────────────────────────────────────────────
┃ /review  Review current diff









↑↓ Navigate · Enter run · Tab complete · Esc dismiss
"###);
}

#[test]
fn selected_slash_row_accents_the_name_and_keeps_its_description_muted() {
    let mut session = session_with_slash_palette_commands();
    for key in ['/', 'r', 'e', 'v'] {
        let _ = session.process_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
    }
    let mut terminal = Terminal::new(TestBackend::new(VIEW_WIDTH, 20)).expect("test terminal");
    terminal.draw(|frame| session.render(frame)).expect("render slash palette");
    let panel = session.core.bottom_panel_area().expect("panel area");
    let buffer = terminal.backend().buffer();
    let row = panel.y + 2;
    let line: String = (0..VIEW_WIDTH).map(|x| buffer[(x, row)].symbol()).collect();
    let column = |needle: &str| line[..line.find(needle).expect("text on the selected row")].chars().count() as u16;

    let name = buffer[(column("/review"), row)].style();
    let description = buffer[(column("Review current"), row)].style();
    assert!(name.add_modifier.contains(Modifier::BOLD));
    assert!(!description.add_modifier.contains(Modifier::BOLD), "{line}");
    assert_eq!(description.fg, session.core.styles.muted_text_style().fg);
}

#[test]
fn slash_palette_uses_full_width_panel_background_and_divider() {
    let theme = InlineTheme {
        foreground: Some(AnsiColorEnum::Rgb(RgbColor(0xEE, 0xEE, 0xEE))),
        background: Some(AnsiColorEnum::Rgb(RgbColor(0x2B, 0x2D, 0x33))),
        primary: Some(AnsiColorEnum::Rgb(RgbColor(0x88, 0x99, 0xFF))),
        ..InlineTheme::default()
    };
    let mut session = AppSession::new_with_logs(
        theme,
        None,
        20,
        true,
        None,
        vec![
            app_types::SlashCommandItem::new("new", "Start a new session"),
            app_types::SlashCommandItem::new("review", "Review current diff"),
        ],
        "Agent TUI".to_string(),
    );

    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
    ] {
        let _ = session.process_key(key);
    }

    let backend = TestBackend::new(VIEW_WIDTH, 20);
    let mut terminal = Terminal::new(backend).expect("failed to create test terminal");
    terminal
        .draw(|frame| session.render(frame))
        .expect("failed to render slash palette");

    let lines = rendered_app_session_lines(&mut session, 20);
    // The "Slash Commands" title row was removed to reduce clutter; the first
    // panel row is now the navigation hint, which must still carry the panel
    // background across the full width.
    let info_row = lines.iter().position(|line| line.contains("Navigate")).expect("slash info row");
    let divider_row_index = lines
        .iter()
        .position(|line| is_horizontal_rule(line))
        .expect("slash divider row");
    let panel_area = session.core.bottom_panel_area().expect("panel area");
    let buffer = terminal.backend().buffer();
    let info_left = buffer.cell((panel_area.x, info_row as u16)).expect("info left cell");
    let info_right = buffer
        .cell((panel_area.x + panel_area.width.saturating_sub(1), info_row as u16))
        .expect("info right cell");
    let divider_row = (0..panel_area.width)
        .filter_map(|x| buffer.cell((panel_area.x + x, divider_row_index as u16)))
        .map(|cell| cell.symbol().to_string())
        .collect::<String>()
        .trim_end()
        .to_string();

    assert_eq!(info_left.style().bg, Some(Color::Rgb(0x2B, 0x2D, 0x33)));
    assert_eq!(info_right.style().bg, Some(Color::Rgb(0x2B, 0x2D, 0x33)));
    assert_eq!(divider_row, ui::INLINE_BLOCK_HORIZONTAL.repeat(panel_area.width as usize));
}

#[test]
fn slash_panel_height_stays_fixed_for_short_results() {
    let mut short_session = session_with_slash_palette_commands();
    for key in [
        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
    ] {
        let _ = short_session.process_key(key);
    }

    let _ = rendered_app_session_lines(&mut short_session, 20);
    let short_height = short_session.core.bottom_panel_area().expect("short slash panel area").height;

    let mut full_session = session_with_slash_palette_commands();
    let _ = full_session.process_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    let _ = rendered_app_session_lines(&mut full_session, 20);
    let full_height = full_session.core.bottom_panel_area().expect("full slash panel area").height;

    assert_eq!(short_height, full_height, "slash panel height should stay fixed regardless of result count");
}

#[test]
fn typed_quit_is_not_replaced_by_the_closest_command() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.slash_palette.set_commands(vec![app_types::SlashCommandItem::new(
        "doctor",
        "Run the setup checkup (usage: /doctor [--quick|--full])",
    )]);
    for ch in "/quit".chars() {
        let _ = session.process_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }

    let submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&submit, Some(app_types::InlineEvent::Submit(value)) if value.trim() == "/quit"),
        "{submit:?}"
    );
}

#[test]
fn typed_alias_runs_itself_and_highlights_its_command() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.slash_palette.set_commands(vec![
        app_types::SlashCommandItem::new("login", "Sign in to a provider"),
        app_types::SlashCommandItem::new("config", "Browse settings").with_aliases(&["settings", "log"]),
    ]);
    // `log` is also the start of `login`.
    for ch in "/Log".chars() {
        let _ = session.process_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert_eq!(session.slash_palette.selected_command().map(|command| command.name.as_str()), Some("config"));

    let submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&submit, Some(app_types::InlineEvent::Submit(value)) if value.trim() == "/Log"),
        "{submit:?}"
    );
}

#[test]
fn a_row_chosen_after_typing_an_alias_wins_over_the_alias() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.slash_palette.set_commands(vec![
        app_types::SlashCommandItem::new("login", "Sign in to a provider"),
        app_types::SlashCommandItem::new("config", "Browse settings").with_aliases(&["log"]),
    ]);
    for ch in "/log".chars() {
        let _ = session.process_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    let _ = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));

    let submit = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&submit, Some(app_types::InlineEvent::Submit(value)) if value.trim() == "/login"),
        "{submit:?}"
    );
}
