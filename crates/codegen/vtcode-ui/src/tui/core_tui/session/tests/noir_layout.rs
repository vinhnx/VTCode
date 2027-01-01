//! Layout rules of the terminal: what the header gives up first, whole-word
//! hints, one prompt marker, and labels that do not depend on color.

use super::super::*;
use super::helpers::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn header_session() -> AppSession {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.hide_header = true;
    session.header_context.version = "9.9.9".to_owned();
    session.header_context.provider = "openai".to_owned();
    session.header_context.model = "gpt-5".to_owned();
    session.header_context.reasoning = "high".to_owned();
    session.set_workspace_root(Some("/tmp/parser-lab".into()));
    session
}

fn compact_header(session: &mut AppSession, width: u16) -> String {
    session.apply_transcript_width(width);
    session.invalidate_header_cache();
    let header = session.header_lines()[0].to_string();
    assert!(text_utils::display_width(&header) <= usize::from(width), "{width}: {header:?}");
    header
}

fn rows(session: &AppSession, width: u16) -> Vec<String> {
    session.reflow_transcript_lines(width).iter().map(Line::to_string).collect()
}

fn segment(text: &str) -> InlineSegment {
    InlineSegment {
        text: text.to_owned(),
        style: Arc::new(InlineTextStyle::default()),
    }
}

#[test]
fn compact_header_names_the_workspace_and_stays_quiet_in_the_normal_mode() {
    let mut session = header_session();
    session.header_context.workspace_trust = "Trust: tools policy".to_owned();
    let header = compact_header(&mut session, 100);
    assert!(header.contains("VT Code (9.9.9)  parser-lab"), "{header}");
    assert!(header.ends_with("high"), "ordinary sessions show no badge: {header}");
}

#[test]
fn compact_header_gives_up_version_then_workspace_then_brand() {
    let mut session = header_session();
    session.header_context.workspace_trust = "Trust: full auto".to_owned();
    let seen = [100, 58, 46, 32].map(|width| {
        let header = compact_header(&mut session, width);
        assert!(header.contains("Gpt-5"), "{width}: {header}");
        assert!(header.contains("Full-auto"), "{width}: {header}");
        ["9.9.9", "parser-lab", "VT Code"].map(|part| header.contains(part))
    });
    assert_eq!(
        seen,
        [
            [true, true, true],
            [false, true, true],
            [false, false, true],
            [false, false, false]
        ]
    );
}

#[test]
fn compact_header_keeps_the_safety_state_when_the_model_no_longer_fits() {
    let mut session = header_session();
    session.header_context.workspace_trust = "Trust: full auto".to_owned();
    for width in [16, 20, 24] {
        let header = compact_header(&mut session, width);
        assert!(header.ends_with("Full-auto"), "{width}: {header}");
    }
}

#[test]
fn placeholder_drops_whole_hints_instead_of_cutting_words() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let full = vtcode_config::constants::ui::CHAT_INPUT_PLACEHOLDER_BOOTSTRAP;
    session.placeholder = Some(full.to_owned());
    for width in [20_u16, 40, 60, 80, 200] {
        let shown = session.build_input_render_uncached(width, 1).text.lines[0].to_string();
        assert!(text_utils::display_width(&shown) <= usize::from(width), "{width}: {shown}");
        let rest = full.strip_prefix(shown.as_str()).expect("placeholder is a prefix");
        assert!(rest.is_empty() || rest.starts_with(' '), "{width}: cut inside a word: {shown:?}");
        if width >= 40 {
            assert!(rest.is_empty() || rest.starts_with(" • "), "{width}: cut inside a hint: {shown:?}");
        }
    }
}

#[test]
fn user_prompt_opens_with_one_marker_and_hangs_the_rest() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.push_line(InlineMessageKind::User, vec![segment("add a test for repeated spaces in the parser")]);
    session.push_line(InlineMessageKind::User, vec![segment("second line\nthird line")]);
    let rows = rows(&session, 24);
    let text = rows
        .iter()
        .filter(|row| !row.trim().is_empty() && !row.contains('─'))
        .collect::<Vec<_>>();
    assert!(text.len() >= 5, "{rows:?}");
    assert!(text[0].starts_with(">\u{a0}add"), "{rows:?}");
    for row in &text[1..] {
        assert!(row.starts_with("\u{a0}\u{a0}"), "{rows:?}");
        assert!(text_utils::display_width(row) <= 24, "{rows:?}");
    }
}

#[test]
fn errors_and_warnings_are_labeled_once() {
    for (kind, message, expected) in [
        (InlineMessageKind::Error, "cargo clippy exited with 101", "Error: cargo clippy exited with 101"),
        (InlineMessageKind::Error, "error: no such file", "error: no such file"),
        (InlineMessageKind::Warning, "context is nearly full", "Warning: context is nearly full"),
        (InlineMessageKind::Warning, "Warning - low disk", "Warning - low disk"),
        (InlineMessageKind::Info, "session saved", "session saved"),
    ] {
        let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
        session.push_line(kind, vec![segment(message)]);
        session.push_line(kind, vec![segment("details follow")]);
        let rows = rows(&session, 80);
        assert_eq!(rows[0], expected);
        assert_eq!(rows[1], "details follow", "only the first line of a group is labeled");
    }
}

#[test]
fn assistant_prose_stops_at_a_readable_width_but_layout_does_not() {
    for (preformatted, capped) in [(false, true), (true, false)] {
        let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
        let mut line = segment(&"word ".repeat(60));
        Arc::make_mut(&mut line.style).preformatted = preformatted;
        session.push_line(InlineMessageKind::Agent, vec![line]);
        let widest = rows(&session, 200)
            .iter()
            .map(|row| text_utils::display_width(row))
            .max()
            .unwrap_or(0);
        assert_eq!(widest <= ui::PROSE_MAX_WIDTH, capped, "{widest}");
    }
}

#[test]
fn every_help_row_is_reachable_on_a_small_terminal() {
    let mut session = AppSession::new(InlineTheme::default(), None, 24);
    let _ = session.process_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    let first = rendered_app_session_lines(&mut session, 24).join("\n");
    assert!(first.contains("run / steer busy turn"), "{first}");
    assert!(first.contains("Up/Down scroll"), "{first}");

    let mut seen = first;
    for _ in 0..60 {
        let _ = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        seen.push_str(&rendered_app_session_lines(&mut session, 24).join("\n"));
    }
    for label in [
        "queue for next turn",
        "Commands and views",
        "focus input",
        "Editing",
        "case change",
    ] {
        assert!(seen.contains(label), "{label} never became visible");
    }
    assert!(session.has_active_overlay(), "scrolling must not close help");

    // The offset is clamped, so one step up from the end moves the page.
    let end = rendered_app_session_lines(&mut session, 24);
    let _ = session.process_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_ne!(end, rendered_app_session_lines(&mut session, 24));
}

#[test]
fn slash_palette_aligns_descriptions() {
    let mut session = session_with_slash_palette_commands();
    let _ = session.process_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    let expected = session
        .slash_palette
        .suggestions()
        .iter()
        .map(|suggestion| match suggestion {
            crate::tui::core_tui::app::session::slash_palette::SlashPaletteSuggestion::Static(command) => {
                (command.name.to_string(), command.description.to_string())
            }
        })
        .collect::<Vec<_>>();
    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    let columns = lines
        .iter()
        .filter_map(|line| {
            let (_, description) = expected
                .iter()
                .find(|(name, _)| line.contains(&format!("/{name} ")) && line.contains(' '))?;
            let opening: String = description.chars().take(8).collect();
            line.find(&opening).map(|byte| text_utils::display_width(&line[..byte]))
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(columns.len(), 1, "descriptions share one column: {columns:?}\n{}", lines.join("\n"));
}
