//! Clickable shortcut hints: one registry owns hit-testing, hover, and dispatch.

use super::focus_input::open_drawer;
use super::*;
use crate::tui::core_tui::app::types::{
    DiffOverlayRequest, DiffPreviewMode, EventDisposition, InlineListItem, InlineListSelection, ListOverlayRequest,
};
use crate::tui::core_tui::runner::TuiSessionDriver;
use crate::tui::core_tui::session::cta::CtaCommand;
use crate::tui::core_tui::types::{GoalTrackerRow, GoalTrackerTone, LocalAgentStatus, TaskTrackerRow, TaskTrackerTone};
use crossterm::event::MouseButton;
use ratatui::{backend::TestBackend, style::Modifier};
use std::sync::Mutex;
use tokio::sync::mpsc::unbounded_channel;
use vtcode_commons::ui_protocol::{ProgressOperation, ProgressPhase, ProgressUpdate};

const WIDTH: u16 = 110;
const HEIGHT: u16 = 32;

fn draw(session: &mut Session) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).expect("test terminal");
    terminal.draw(|frame| session.render(frame)).expect("render");
    terminal
}

/// Screen cell of the last occurrence of `needle` (the composer sits below the header).
fn locate(terminal: &Terminal<TestBackend>, needle: &str) -> (u16, u16) {
    let rendered = rendered_buffer_text(terminal);
    rendered
        .lines()
        .enumerate()
        .filter_map(|(row, line)| line.rfind(needle).map(|byte| (line[..byte].chars().count() as u16, row as u16)))
        .last()
        .unwrap_or_else(|| panic!("`{needle}` must be on screen:\n{rendered}"))
}

/// Events the host callback saw. The callback backgrounds a command while a
/// turn runs, so a click that skipped it would look dead until the turn ends.
fn mouse(session: &mut Session, kind: MouseEventKind, (column, row): (u16, u16)) -> Vec<InlineEvent> {
    let (events, mut received) = unbounded_channel();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let callback = move |event: &InlineEvent| {
        log.lock().expect("event log").push(event.clone());
        EventDisposition::Forward
    };
    let event = CrosstermEvent::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE });
    session.handle_event(event, &events, Some(&callback));
    let seen = std::mem::take(&mut *seen.lock().expect("event log"));
    let sent = std::iter::from_fn(|| received.try_recv().ok()).count();
    assert_eq!(sent, seen.len(), "every event goes through both the callback and the channel");
    seen
}

/// A queued copy of an event that the callback already ran would run it again
/// once the turn ends.
#[test]
fn an_event_the_callback_consumed_is_not_queued() {
    let mut session = build_session();
    run_foreground_command(&mut session);
    let at = locate(&draw(&mut session), "Ctrl+B background");
    let event = CrosstermEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: at.0,
        row: at.1,
        modifiers: KeyModifiers::NONE,
    });
    let (events, mut received) = unbounded_channel();

    session.handle_event(event.clone(), &events, Some(&|_: &InlineEvent| EventDisposition::Consumed));
    assert!(received.try_recv().is_err(), "a consumed event must not wait for the input loop");

    session.handle_event(event, &events, Some(&|_: &InlineEvent| EventDisposition::Forward));
    assert!(matches!(received.try_recv(), Ok(InlineEvent::BackgroundOperation)));
}

pub(super) fn click(session: &mut Session, at: (u16, u16)) -> Vec<InlineEvent> {
    let mut events = mouse(session, MouseEventKind::Down(MouseButton::Left), at);
    events.extend(mouse(session, MouseEventKind::Up(MouseButton::Left), at));
    events
}

fn run_foreground_command(session: &mut Session) {
    session.core.active_pty_sessions = Some(Arc::new(AtomicUsize::new(1)));
    session.handle_core_command(CoreInlineCommand::UpdateProgress(ProgressUpdate::Begin {
        operation: ProgressOperation::start(),
        phase: ProgressPhase::RunningTools,
    }));
}

fn use_accent_theme(session: &mut Session) {
    session.handle_command(InlineCommand::SetTheme {
        theme: InlineTheme {
            primary: Some(anstyle::AnsiColor::Cyan.into()),
            ..InlineTheme::default()
        },
    });
}

#[test]
fn background_hint_click_backgrounds_the_live_command() {
    let mut session = build_session();
    run_foreground_command(&mut session);
    let terminal = draw(&mut session);
    let at = locate(&terminal, "Ctrl+B background");

    let events = click(&mut session, at);

    assert!(
        matches!(events.as_slice(), [InlineEvent::BackgroundOperation]),
        "click must behave like Ctrl+B, got {events:?}"
    );
    assert!(!session.local_agents_visible(), "a live command wins over the drawer");
}

/// Regions of the tool rows that open capture `id`, top to bottom.
pub(super) fn review_rows(session: &Session, id: u64) -> Vec<Rect> {
    session.core.cta.areas(|command| command == CtaCommand::OpenReview(id))
}

fn hover(session: &mut Session, at: (u16, u16)) -> Terminal<TestBackend> {
    mouse(session, MouseEventKind::Moved, at);
    draw(session)
}

#[test]
fn background_hint_click_toggles_the_drawer_when_nothing_runs() {
    let mut session = build_session();
    session.core.cta.set_enabled(true);
    session.core.cta.register(Rect::new(0, 0, 4, 1), CtaCommand::BackgroundOrDrawer);

    assert!(click(&mut session, (1, 0)).is_empty(), "the drawer opens without asking the run loop");
    assert!(session.local_agents_visible());
}

#[test]
fn a_click_anywhere_on_a_tool_row_opens_its_capture() {
    for (id, column_of) in [
        (41, (|row| row.x) as fn(Rect) -> u16),
        (42, |row| row.x + row.width / 2),
        (43, |row| row.right() - 1),
    ] {
        let mut session = build_session();
        for id in 41..=43 {
            add_compact_activity(&mut session, id, &format!("printf {id}"));
        }
        draw(&mut session);
        let row = review_rows(&session, id)[0];

        click(&mut session, (column_of(row), row.y));

        let opened = draw(&mut session);
        session.close_tool_output_viewer();
        let (width, height) = (session.core.transcript_width, session.core.transcript_rows);
        session.open_tool_output_viewer(width, height, Some(id));
        // Buffers include styles, so the tinted landing row has to match too.
        assert_eq!(opened.backend().buffer(), draw(&mut session).backend().buffer(), "capture {id}");
    }
}

#[test]
fn rows_around_a_tool_row_do_not_open_it() {
    let mut session = build_session();
    session.core.push_line(InlineMessageKind::Agent, vec![text_segment("before")]);
    add_compact_activity(&mut session, 42, "printf body");
    session.core.push_line(InlineMessageKind::Agent, vec![text_segment("after")]);
    draw(&mut session);
    let row = review_rows(&session, 42)[0];

    for y in [row.y - 1, row.y + 1] {
        click(&mut session, (row.x, y));
        assert!(session.tool_output_viewer_state().is_none(), "row {y}");
    }
}

#[test]
fn a_wrapped_tool_row_is_one_target() {
    let mut session = build_session();
    use_accent_theme(&mut session);
    add_compact_activity(&mut session, 45, &"printf narrow ".repeat(6));
    session.core.lines[0].segments = vec![text_segment("• Ran printf ".repeat(20))];
    session.core.mark_line_dirty(0);
    session.core.invalidate_transcript_cache();
    draw(&mut session);

    let rows = review_rows(&session, 45);

    assert!(rows.len() > 1, "{rows:?}");
    let terminal = hover(&mut session, (rows[0].x + 1, rows[0].y));
    let accent = session.core.styles.hover_style().fg;
    for row in rows {
        let buffer = terminal.backend().buffer();
        // Continuation rows are indented, and blank margins stay plain.
        for x in row.x..row.right() {
            let cell = &buffer[(x, row.y)];
            if !cell.symbol().trim().is_empty() {
                assert!(cell.modifier.contains(Modifier::UNDERLINED), "({x}, {}) must highlight", row.y);
                // The host paints rows in greys of its own, so hover sets the
                // colour outright instead of mapping a known grey.
                assert_eq!(Some(cell.fg), accent, "({x}, {})", row.y);
            }
        }
        assert!(!buffer[(row.x, row.y)].modifier.contains(Modifier::UNDERLINED), "the margin stays plain");
    }
}

#[test]
fn dragging_across_a_tool_row_selects_instead_of_opening() {
    let mut session = build_session();
    add_compact_activity(&mut session, 42, "printf drag");
    draw(&mut session);
    let row = review_rows(&session, 42)[0];

    mouse(&mut session, MouseEventKind::Down(MouseButton::Left), (row.x, row.y));
    mouse(&mut session, MouseEventKind::Drag(MouseButton::Left), (row.x + 6, row.y));
    assert!(session.core.mouse_selection.is_selecting);
    mouse(&mut session, MouseEventKind::Up(MouseButton::Left), (row.x + 6, row.y));

    assert!(session.tool_output_viewer_state().is_none());
    assert!(session.core.mouse_selection.has_selection);
}

#[test]
fn hidden_review_hints_leave_tool_rows_plain() {
    let mut session = build_session();
    session.core.appearance.show_transcript_review_hints = false;
    add_compact_activity(&mut session, 42, "printf plain");
    draw(&mut session);
    assert!(review_rows(&session, 42).is_empty());
}

#[test]
fn nothing_is_clickable_without_mouse_capture() {
    let mut session = build_session();
    session.core.fullscreen.interaction.mouse_capture = false;
    add_compact_activity(&mut session, 42, "printf plain");
    run_foreground_command(&mut session);
    draw(&mut session);
    assert!(session.core.cta.areas(|_| true).is_empty());
}

#[test]
fn hover_brightens_only_the_hint_under_the_pointer() {
    let mut session = build_session();
    use_accent_theme(&mut session);
    run_foreground_command(&mut session);
    let before = draw(&mut session);
    let at = locate(&before, "Ctrl+B background");
    let width = "Ctrl+B background".len() as u16;

    let after = hover(&mut session, at);

    let accent = session.core.styles.hover_style();
    let (before, after) = (before.backend().buffer(), after.backend().buffer());
    for x in at.0..at.0 + width {
        let cell = &after[(x, at.1)];
        assert_eq!(Some(cell.fg), accent.fg, "column {x}");
        assert!(cell.modifier.contains(Modifier::BOLD | Modifier::UNDERLINED));
        assert!(!cell.modifier.contains(Modifier::DIM));
    }
    for x in [at.0 - 1, at.0 + width] {
        assert_eq!(before[(x, at.1)].modifier, after[(x, at.1)].modifier, "column {x} is outside");
    }
}

#[test]
fn hover_redraws_only_when_the_target_changes() {
    let mut session = build_session();
    add_compact_activity(&mut session, 42, "printf hover");
    draw(&mut session);
    let row = review_rows(&session, 42)[0];
    let _ = session.take_redraw();

    mouse(&mut session, MouseEventKind::Moved, (row.x + 1, row.y));
    assert!(session.take_redraw(), "entering a target repaints");
    mouse(&mut session, MouseEventKind::Moved, (row.x + 9, row.y));
    assert!(!session.take_redraw(), "moving inside it does not");
    session.handle_event(CrosstermEvent::FocusLost, &unbounded_channel().0, None);
    assert!(session.take_redraw(), "losing focus clears the highlight");
}

#[test]
fn a_modal_blocks_the_hints_beneath_it() {
    let mut session = build_session();
    add_compact_activity(&mut session, 42, "printf beneath");
    draw(&mut session);
    assert!(!review_rows(&session, 42).is_empty());

    session.show_help_modal();
    draw(&mut session);

    assert!(review_rows(&session, 42).is_empty());
}

#[test]
fn jump_hint_click_keeps_the_draft() {
    let mut session = build_session();
    for index in 0..80 {
        session
            .core
            .push_line(InlineMessageKind::Agent, vec![text_segment(format!("line {index}"))]);
    }
    session.core.input_manager.set_content("draft".to_string());
    draw(&mut session);
    session.core.scroll_page_up();
    draw(&mut session);
    assert!(session.core.scroll_manager.offset() > 0);
    let jump = CtaCommand::Action(Action::JumpToLastChange);
    let at = session.core.cta.areas(|command| command == jump)[0];

    let events = click(&mut session, (at.x, at.y));

    assert!(matches!(events.as_slice(), [InlineEvent::JumpToLastChange]), "{events:?}");
    assert_eq!(session.core.input_manager.content(), "draft");
    assert_eq!(session.core.scroll_manager.offset(), 0);
}

#[test]
fn help_shows_the_users_binding_and_runs_the_row() {
    let mut bindings = HashMap::new();
    bindings.insert("open_transcript_review".to_string(), vec!["ctrl+y".to_string()]);
    let mut session = build_session();
    session.core.set_bindings(BindingStore::new(bindings));
    add_compact_activity(&mut session, 42, "printf help");
    session.show_help_modal();
    let terminal = draw(&mut session);
    let rendered = rendered_buffer_text(&terminal);
    assert!(rendered.contains("tool row opens details"), "{rendered}");
    assert!(!rendered.contains("Ctrl+T"), "{rendered}");

    let at = locate(&terminal, "Ctrl+Y");
    click(&mut session, at);

    assert!(session.modal_state().is_none(), "help closes first");
    assert!(session.tool_output_viewer_state().is_some());
}

#[test]
fn help_close_hint_closes_help() {
    let mut session = build_session();
    session.show_help_modal();
    let terminal = draw(&mut session);
    let at = locate(&terminal, "Esc close");
    click(&mut session, at);
    assert!(session.modal_state().is_none());
}

#[test]
fn a_release_outside_the_pressed_hint_runs_nothing() {
    let mut session = build_session();
    session.show_help_modal();
    let terminal = draw(&mut session);
    let at = locate(&terminal, "Esc close");
    mouse(&mut session, MouseEventKind::Down(MouseButton::Left), at);
    mouse(&mut session, MouseEventKind::Up(MouseButton::Left), (at.0, at.1 - 1));
    assert!(session.modal_state().is_some());
}

fn show_edit_approval(session: &mut Session) {
    session.show_diff_overlay(DiffOverlayRequest {
        file_path: "src/main.rs".to_string(),
        before: "fn old() {}\n".to_string(),
        after: "fn new() {}\n".to_string(),
        hunks: Vec::new(),
        current_hunk: 0,
        mode: DiffPreviewMode::EditApproval,
        unified: None,
    });
}

#[test]
fn diff_hints_do_what_their_keys_do() {
    for (label, code, modifiers) in [
        ("Enter Apply", KeyCode::Enter, KeyModifiers::NONE),
        ("Esc Reject", KeyCode::Esc, KeyModifiers::NONE),
        ("S-Tab", KeyCode::BackTab, KeyModifiers::SHIFT),
        ("2-Sess", KeyCode::Char('2'), KeyModifiers::NONE),
        ("4-Auto", KeyCode::Char('4'), KeyModifiers::NONE),
    ] {
        let mut keyed = build_session();
        show_edit_approval(&mut keyed);
        let expected = keyed.process_key(KeyEvent::new(code, modifiers));

        let mut clicked = build_session();
        show_edit_approval(&mut clicked);
        clicked.core.cta.settle_prompt();
        let terminal = draw(&mut clicked);
        let events = click(&mut clicked, locate(&terminal, label));

        assert_eq!(format!("{events:?}"), format!("{:?}", Vec::from_iter(expected)), "{label}");
        assert_eq!(rendered_buffer_text(&draw(&mut clicked)), rendered_buffer_text(&draw(&mut keyed)), "{label}");
    }
}

#[test]
fn drawer_hint_acts_on_the_agent_and_keeps_the_draft() {
    let mut session = build_session();
    open_drawer(&mut session);
    session.open_local_agents_drawer(false);
    session.core.input_manager.set_content("draft".to_string());
    let terminal = draw(&mut session);
    let at = locate(&terminal, "Enter open");

    let events = click(&mut session, at);

    assert!(!events.iter().any(|event| matches!(event, InlineEvent::Submit(_))), "{events:?}");
    assert_eq!(session.core.input_manager.content(), "draft");
}

#[test]
fn slash_palette_hint_dismisses_the_palette() {
    let mut session = build_session();
    session.handle_command(InlineCommand::SetSlashCommands {
        commands: vec![SlashCommandItem::new("help", "Show help")],
    });
    for character in "/hel".chars() {
        let _ = session.process_key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE));
    }
    let terminal = draw(&mut session);
    let at = locate(&terminal, "Esc dismiss");

    click(&mut session, at);

    assert!(!session.slash_palette_visible());
}

#[test]
fn a_spooled_output_path_opens_by_click_even_when_it_wraps() {
    let spool = tempfile::NamedTempFile::new().expect("spool file");
    let path = vtcode_commons::canonicalize(spool.path())
        .expect("spool path")
        .display()
        .to_string();
    for padding in [
        "",
        " with a long preamble that pushes the path over the edge of the row",
    ] {
        let mut session = build_session();
        session.core.push_line(
            InlineMessageKind::Info,
            vec![text_segment(format!(
                "Output too large (9 bytes){padding}, spooled to: {path}"
            ))],
        );
        let terminal = draw(&mut session);
        let at = locate(&terminal, &path[..12]);
        assert!(session.core.is_transcript_link_at(at.0, at.1), "`{path}` must be a link");
        let hovered = hover(&mut session, at);
        assert!(hovered.backend().buffer()[at].modifier.contains(Modifier::BOLD), "the path highlights");
    }
}

#[test]
fn queue_edit_hint_takes_the_queued_prompt_back() {
    let mut session = build_session();
    session.handle_command(InlineCommand::SetQueuedInputs {
        entries: vec![crate::tui::queue::QueueEntrySnapshot {
            id: "q1".to_string(),
            label: "queued prompt".to_string(),
            kind: crate::tui::queue::QueueEntryKind::Steer,
        }],
    });
    draw(&mut session);
    let edit = CtaCommand::Action(Action::EditQueue);
    let at = session.core.cta.areas(|command| command == edit)[0];

    let events = click(&mut session, (at.x, at.y));

    assert!(matches!(events.as_slice(), [InlineEvent::EditQueue { .. }]), "{events:?}");
    assert_eq!(session.core.input_manager.content(), "queued prompt");
}

#[test]
fn task_row_toggles_the_task_panel_and_the_panel_closes_itself() {
    let mut session = build_session();
    session.handle_core_command(CoreInlineCommand::SetTaskTracker(Some(TaskTrackerRow {
        tone: TaskTrackerTone::Active,
        status: "2/5 done".to_string(),
        progress: Vec::new(),
        detail: String::new(),
    })));
    let terminal = draw(&mut session);
    let at = locate(&terminal, "2/5 done");
    assert!(!session.show_task_panel);

    assert!(click(&mut session, at).is_empty());
    assert!(session.show_task_panel);

    let terminal = draw(&mut session);
    let at = locate(&terminal, "Alt+G hide");
    click(&mut session, at);
    assert!(!session.show_task_panel);
}

#[test]
fn header_agents_hint_toggles_the_drawer() {
    let mut session = build_session();
    open_drawer(&mut session);
    session.close_local_agents_drawer(true);
    let terminal = draw(&mut session);
    let rendered = rendered_buffer_text(&terminal);
    let (row, column) = rendered
        .lines()
        .enumerate()
        .find_map(|(row, line)| line.find("Alt+S").map(|byte| (row, line[..byte].chars().count())))
        .expect("agents hint");

    click(&mut session, (column as u16, row as u16));

    assert!(session.local_agents_visible());
}

#[test]
fn modal_footer_hint_cancels_the_list() {
    let mut session = build_session();
    session.show_transient(TransientRequest::List(ListOverlayRequest {
        title: "Pick".to_string(),
        lines: Vec::new(),
        footer_hint: Some("Enter to choose, Esc to reject".to_string()),
        items: vec![InlineListItem {
            title: "Option A".to_string(),
            selection: Some(InlineListSelection::SlashCommand("a".to_string())),
            ..Default::default()
        }],
        selected: None,
        search: None,
        hotkeys: Vec::new(),
        status: None,
        plan_markdown: None,
    }));
    let terminal = draw(&mut session);
    let at = locate(&terminal, "Esc to reject");
    session.core.cta.settle_prompt();

    let events = click(&mut session, at);

    assert!(matches!(events.as_slice(), [InlineEvent::Transient(TransientEvent::Cancelled)]), "{events:?}");
    assert!(session.modal_state().is_none());
}

#[test]
fn header_background_count_toggles_the_drawer() {
    let mut session = build_session();
    session.core.background_activity_count = 1;
    let terminal = draw(&mut session);
    let header = rendered_buffer_text(&terminal);
    let first = header.lines().next().expect("header row");
    let column = first[..first.find("1 background").expect("badge")].chars().count() as u16;

    assert!(click(&mut session, (column, 0)).is_empty());

    assert!(session.local_agents_visible());
}

/// Output streams in while the button is down, so the row under the pointer
/// changes between press and release.
#[test]
fn a_tool_row_click_survives_streaming_output() {
    let mut session = build_session();
    add_compact_activity(&mut session, 42, "printf stream");
    draw(&mut session);
    let row = review_rows(&session, 42)[0];
    let at = (row.x + 4, row.y);

    mouse(&mut session, MouseEventKind::Down(MouseButton::Left), at);
    for index in 0..60 {
        session
            .core
            .push_line(InlineMessageKind::Agent, vec![text_segment(format!("streamed {index}"))]);
    }
    draw(&mut session);
    assert!(review_rows(&session, 42).iter().all(|moved| moved.y != row.y), "the row must have moved");
    mouse(&mut session, MouseEventKind::Up(MouseButton::Left), at);

    assert!(session.tool_output_viewer_state().is_some(), "the click opens the row that was pressed");
}

#[test]
fn a_dialog_that_opens_mid_click_wins_over_the_tool_row() {
    let mut session = build_session();
    add_compact_activity(&mut session, 42, "printf covered");
    draw(&mut session);
    let row = review_rows(&session, 42)[0];
    let at = (row.x + 4, row.y);

    mouse(&mut session, MouseEventKind::Down(MouseButton::Left), at);
    show_edit_approval(&mut session);
    draw(&mut session);
    let events = mouse(&mut session, MouseEventKind::Up(MouseButton::Left), at);

    assert!(events.is_empty(), "{events:?}");
    assert!(session.tool_output_viewer_state().is_none());
    assert!(session.diff_preview_state().is_some());
}

#[test]
fn clear_screen_in_help_waits_for_the_release() {
    let mut session = build_session();
    session.process_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    let mut terminal = draw(&mut session);
    for _ in 0..12 {
        if rendered_buffer_text(&terminal).contains("clear screen") {
            break;
        }
        session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        terminal = draw(&mut session);
    }
    let at = locate(&terminal, "clear screen");

    assert!(mouse(&mut session, MouseEventKind::Down(MouseButton::Left), at).is_empty());
    let events = mouse(&mut session, MouseEventKind::Up(MouseButton::Left), at);

    assert!(matches!(events.as_slice(), [InlineEvent::Submit(_)]), "{events:?}");
}

fn show_command_approval(session: &mut Session) {
    session.show_transient(TransientRequest::List(ListOverlayRequest {
        title: "Run this command?".to_string(),
        lines: Vec::new(),
        footer_hint: Some("Enter to select, Esc to deny".to_string()),
        items: vec![InlineListItem {
            title: "Approve once".to_string(),
            selection: Some(InlineListSelection::SlashCommand("approve".to_string())),
            ..Default::default()
        }],
        selected: Some(InlineListSelection::SlashCommand("approve".to_string())),
        search: None,
        hotkeys: Vec::new(),
        status: None,
        plan_markdown: None,
    }));
}

/// The first choice of an approval is preselected, so one click runs it. A
/// click that was on its way when the prompt appeared was meant for something
/// else.
#[test]
fn a_click_already_under_way_does_not_answer_a_new_prompt() {
    let shows = [
        (show_command_approval as fn(&mut Session), "Approve once"),
        (show_command_approval, "Enter to select"),
        (show_edit_approval, "Enter Apply"),
    ];
    for (show, label) in shows {
        let mut session = build_session();
        show(&mut session);
        let at = locate(&draw(&mut session), label);

        assert!(click(&mut session, at).is_empty(), "{label}: the prompt has only just appeared");
        assert!(session.has_active_overlay() || session.diff_preview_state().is_some(), "{label}");

        session.core.cta.settle_prompt();
        assert_eq!(click(&mut session, at).len(), 1, "{label}: the user has seen the prompt");
    }
}

/// The second half of a double click must not answer the next prompt in line.
#[test]
fn a_prompt_that_replaces_another_needs_its_own_click() {
    let mut session = build_session();
    show_command_approval(&mut session);
    session.core.cta.settle_prompt();
    let at = locate(&draw(&mut session), "Approve once");
    assert_eq!(click(&mut session, at).len(), 1);

    show_command_approval(&mut session);
    draw(&mut session);

    assert!(click(&mut session, at).is_empty());
}

fn stops_agent(events: &[InlineEvent]) -> bool {
    matches!(events, [InlineEvent::Submit(command)] if **command == *"/agent close agent-1")
}

#[test]
fn a_click_that_ends_live_work_asks_once_in_place() {
    let mut session = build_session();
    open_drawer(&mut session);
    session.open_local_agents_drawer(false);
    let at = locate(&draw(&mut session), "Ctrl+X stop");

    assert!(click(&mut session, at).is_empty(), "asks first");
    assert!(!session.has_active_overlay(), "no dialog takes the screen");
    let asked = draw(&mut session);
    assert!(rendered_buffer_text(&asked).contains("rust-engineer is still running"));
    assert!(click(&mut session, at).is_empty(), "a double click does not confirm");

    let confirm_at = locate(&draw(&mut session), "Ctrl+X stop it");
    let events = click(&mut session, confirm_at);
    assert!(stops_agent(&events), "{events:?}");
}

/// Each live row carries its own button, whichever row is selected.
#[test]
fn a_rows_own_button_stops_that_row_after_asking() {
    let mut session = build_session();
    open_drawer(&mut session);
    let mut other = session.local_agents_state.entries()[0].clone();
    other.id = "agent-2".to_string();
    other.display_label = "reviewer".to_string();
    let mut done = other.clone();
    done.id = "agent-3".to_string();
    done.display_label = "finished".to_string();
    done.status = LocalAgentStatus::Completed;
    let mut entries = session.local_agents_state.entries().to_vec();
    entries.extend([other, done]);
    session.handle_command(InlineCommand::SetLocalAgents { entries });
    session.open_local_agents_drawer(false);

    let screen = draw(&mut session);
    let text = rendered_buffer_text(&screen);
    assert_eq!(text.matches('■').count(), 2, "live rows only: {text}");
    let row = locate(&screen, "reviewer ·").1;
    let button = (locate(&screen, "■").0, row);
    assert!(text.contains("┃ rust-engineer"), "the other row is the selected one: {text}");

    assert!(click(&mut session, button).is_empty(), "asks first");
    assert!(rendered_buffer_text(&draw(&mut session)).contains("reviewer is still running"));
    assert!(click(&mut session, button).is_empty(), "a double click does not confirm");

    let confirm = locate(&draw(&mut session), "Ctrl+X stop it");
    let events = click(&mut session, confirm);
    assert!(
        matches!(events.as_slice(), [InlineEvent::Submit(command)] if **command == *"/agent close agent-2"),
        "{events:?}"
    );
}

#[test]
fn keeping_live_work_leaves_the_drawer_open() {
    let mut session = build_session();
    open_drawer(&mut session);
    session.open_local_agents_drawer(false);
    let stop = locate(&draw(&mut session), "Ctrl+X stop");
    click(&mut session, stop);
    let keep = locate(&draw(&mut session), "Esc keep");

    assert!(click(&mut session, keep).is_empty());

    assert!(session.local_agents_visible());
    assert!(rendered_buffer_text(&draw(&mut session)).contains("Enter open"));
}

/// A key names its action, so it needs no second step, and finished work has
/// nothing to lose.
#[test]
fn keys_and_finished_work_are_not_asked_about() {
    let mut session = build_session();
    open_drawer(&mut session);
    session.open_local_agents_drawer(false);
    let event = session.process_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    assert!(stops_agent(event.as_slice()), "{event:?}");

    let mut entries = session.local_agents_state.entries().to_vec();
    entries[0].status = LocalAgentStatus::Completed;
    session.handle_command(InlineCommand::SetLocalAgents { entries });
    session.open_local_agents_drawer(false);
    let close = locate(&draw(&mut session), "Ctrl+X remove");
    let events = click(&mut session, close);
    assert!(stops_agent(&events), "{events:?}");
}

fn track_goal(session: &mut Session, tone: GoalTrackerTone) {
    session.handle_command(InlineCommand::SetGoalTracker(Some(GoalTrackerRow {
        tone,
        status: "Status".into(),
        progress: vec!["17m".into()],
        detail: "Ship the release ".repeat(20),
        panel: vec!["1234 tokens · automatic turn 2/12".into(), "Ship the release".into()],
    })));
}

#[test]
fn the_goal_row_offers_the_step_its_state_allows() {
    for (tone, label) in [
        (GoalTrackerTone::Active, "pause"),
        (GoalTrackerTone::Paused, "resume"),
        (GoalTrackerTone::Blocked, "resume"),
        (GoalTrackerTone::Finished, "clear"),
        (GoalTrackerTone::Complete, "clear"),
    ] {
        for (busy, target, command) in [
            (false, label, format!("/goal {label}")),
            (true, label, format!("/goal {label}")),
        ] {
            let mut session = build_session();
            session.handle_command(InlineCommand::SetInput("my draft".into()));
            track_goal(&mut session, tone);
            if busy {
                session.handle_core_command(CoreInlineCommand::SetInputStatus {
                    left: Some("Running tool: code_search".into()),
                    right: None,
                });
            }
            let at = locate(&draw(&mut session), target);

            let events = click(&mut session, at);

            // Only the live channel is read while a turn runs.
            let ran = match events.as_slice() {
                [InlineEvent::GoalCommand(input)] if busy => &input.text,
                [InlineEvent::Submit(input)] if !busy => &input.text,
                other => panic!("{tone:?} {target} busy={busy}: {other:?}"),
            };
            assert_eq!(*ran, command, "{tone:?}");
            assert_eq!(session.core.input_manager.content(), "my draft");
        }
    }
}

#[test]
fn a_goal_row_click_toggles_the_panel_and_sends_nothing() {
    for busy in [false, true] {
        let mut session = build_session();
        session.handle_command(InlineCommand::SetInput("my draft".into()));
        track_goal(&mut session, GoalTrackerTone::Active);
        session.handle_core_command(CoreInlineCommand::SetTurnActive(busy));
        let lines = session.core.lines.len();

        for _ in 0..3 {
            let at = locate(&draw(&mut session), "Status");
            assert!(click(&mut session, at).is_empty(), "busy={busy}");
            let screen = rendered_buffer_text(&draw(&mut session));
            assert!(screen.contains("1234 tokens · automatic turn 2/12"), "busy={busy}:\n{screen}");

            let hide = locate(&draw(&mut session), "hide");
            assert!(click(&mut session, hide).is_empty());
            let screen = rendered_buffer_text(&draw(&mut session));
            assert!(!screen.contains("1234 tokens"), "busy={busy}:\n{screen}");
        }

        // The option is a click target of its own, apart from the toggle.
        let (column, row) = locate(&draw(&mut session), "pause");
        assert!(click(&mut session, (column - 1, row)).is_empty());
        assert_eq!(session.visible_transient_surface(), None, "the gap between the two does nothing");
        assert_eq!(click(&mut session, (column, row)).len(), 1);
        assert_eq!(session.visible_transient_surface(), None, "an option leaves the panel as it was");

        assert_eq!(session.core.lines.len(), lines, "the transcript stays as it was");
        assert_eq!(session.core.input_manager.content(), "my draft");
    }
}

#[test]
fn the_goal_panel_follows_its_goal() {
    let mut session = build_session();
    session.handle_command(InlineCommand::ShowTransient {
        request: Box::new(TransientRequest::ToggleGoalPanel),
    });
    assert_eq!(session.visible_transient_surface(), None, "no goal, no panel");

    track_goal(&mut session, GoalTrackerTone::Active);
    session.handle_command(InlineCommand::ShowTransient {
        request: Box::new(TransientRequest::ToggleGoalPanel),
    });
    session.process_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(session.core.input_manager.content(), "x", "typing still reaches the composer");
    session.handle_command(InlineCommand::CloseTransient);
    assert!(rendered_buffer_text(&draw(&mut session)).contains("1234 tokens"), "a host close keeps the panel");

    session.toggle_task_panel();
    assert!(!rendered_buffer_text(&draw(&mut session)).contains("1234 tokens"), "the newest panel is on top");
    session.toggle_task_panel();
    assert!(rendered_buffer_text(&draw(&mut session)).contains("1234 tokens"));

    session.handle_command(InlineCommand::SetGoalTracker(None));
    assert_eq!(session.visible_transient_surface(), None, "a cleared goal closes its panel");
    track_goal(&mut session, GoalTrackerTone::Active);
    assert_eq!(session.visible_transient_surface(), None, "a new goal does not reopen it");
}

#[test]
fn the_goal_row_has_no_dead_button_without_mouse_capture() {
    let mut session = build_session();
    session.core.fullscreen.interaction.mouse_capture = false;
    track_goal(&mut session, GoalTrackerTone::Active);
    assert!(!rendered_buffer_text(&draw(&mut session)).contains("pause"));
}

#[test]
fn a_drawer_row_is_selected_first_and_opened_next() {
    let mut session = build_session();
    open_drawer(&mut session);
    let mut entries = session.local_agents_state.entries().to_vec();
    let mut second = entries[0].clone();
    second.id = "agent-2".into();
    second.display_label = "explorer".into();
    entries.push(second);
    session.handle_command(InlineCommand::SetLocalAgents { entries });
    session.handle_command(InlineCommand::SetInput("my draft".into()));
    session.open_local_agents_drawer(false);
    let at = locate(&draw(&mut session), "explorer · ");

    assert!(click(&mut session, at).is_empty(), "the first click selects");
    // The draft no longer owns the keys, so the hints of the row appear.
    assert!(rendered_buffer_text(&draw(&mut session)).contains("Ctrl+X stop"));

    let events = click(&mut session, at);
    assert!(
        matches!(events.as_slice(), [InlineEvent::WatchBackgroundTranscript(Some(target))] if target.id == "agent-2"),
        "{events:?}"
    );
}

#[test]
fn the_title_row_hint_expands_the_panel_once() {
    let mut session = build_session();
    open_drawer(&mut session);
    let expand = locate(&draw(&mut session), "Ctrl+E expand");
    assert!(click(&mut session, expand).is_empty());
    assert!(session.local_agents_is_expanded());
    let collapse = locate(&draw(&mut session), "Ctrl+E collapse");
    click(&mut session, collapse);
    assert!(!session.local_agents_is_expanded());
}

#[test]
fn a_click_on_another_row_switches_the_open_viewer_and_back_closes_it() {
    let mut session = build_session();
    open_drawer(&mut session);
    let mut entries = session.local_agents_state.entries().to_vec();
    let mut second = entries[0].clone();
    second.id = "agent-2".into();
    second.display_label = "explorer".into();
    entries.push(second);
    session.handle_command(InlineCommand::SetLocalAgents { entries });
    session.open_local_agents_drawer(false);
    session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let at = locate(&draw(&mut session), "explorer · ");
    let events = click(&mut session, at);
    assert!(
        matches!(events.as_slice(), [InlineEvent::WatchBackgroundTranscript(Some(target))] if target.id == "agent-2"),
        "{events:?}"
    );

    let back = locate(&draw(&mut session), "Esc back to main");
    let events = click(&mut session, back);
    assert!(matches!(events.as_slice(), [InlineEvent::WatchBackgroundTranscript(None)]), "{events:?}");
    assert!(session.local_agents_visible());
}

/// Text underlined on screen while the pointer rests elsewhere.
fn marked(terminal: &Terminal<TestBackend>) -> Vec<String> {
    let buffer = terminal.backend().buffer();
    let mut words = Vec::new();
    for row in buffer.area.rows() {
        let mut word = String::new();
        for position in row.positions() {
            let cell = &buffer[position];
            if cell.modifier.contains(Modifier::UNDERLINED) {
                word.push_str(cell.symbol());
            } else if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        }
        words.extend((!word.is_empty()).then_some(word));
    }
    words
}

#[test]
fn the_first_word_of_everything_clickable_is_underlined() {
    let mut session = build_session();
    session
        .core
        .push_line(InlineMessageKind::Agent, vec![text_segment("plain answer")]);
    add_compact_activity(&mut session, 42, "printf marked");
    session
        .core
        .push_line(InlineMessageKind::Agent, vec![text_segment("more prose")]);
    track_goal(&mut session, GoalTrackerTone::Active);
    run_foreground_command(&mut session);

    let marks = marked(&draw(&mut session));

    for word in ["Ran", "Goal", "pause", "Ctrl+B"] {
        assert!(marks.iter().any(|mark| mark == word), "{word} must be marked: {marks:?}");
    }
    assert!(marks.iter().all(|mark| !mark.contains(' ')), "one word each: {marks:?}");
    assert!(!marks.iter().any(|mark| ["plain", "more"].contains(&mark.as_str())), "{marks:?}");

    session.core.fullscreen.interaction.mouse_capture = false;
    assert!(marked(&draw(&mut session)).is_empty(), "nothing is clickable, so nothing is marked");
}

#[test]
fn a_wrapped_row_is_marked_once() {
    let mut session = build_session();
    add_compact_activity(&mut session, 45, "printf");
    session.core.lines[0].segments = vec![text_segment("• Ran printf ".repeat(20))];
    session.core.mark_line_dirty(0);
    session.core.invalidate_transcript_cache();

    let terminal = draw(&mut session);

    assert!(review_rows(&session, 45).len() > 1);
    assert_eq!(marked(&terminal).iter().filter(|mark| *mark == "Ran").count(), 1);
}
