#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::super::*;
use super::helpers::*;

#[test]
fn diff_overlay_defaults_to_edit_approval_mode() {
    let preview = app_types::DiffPreviewState::new(
        "src/main.rs".to_string(),
        "before".to_string(),
        "after".to_string(),
        Vec::new(),
    );

    assert_eq!(preview.mode, app_types::DiffPreviewMode::EditApproval);
    assert_eq!(preview.hunk_count(), 1);
}

#[test]
fn diff_overlay_renders_side_by_side_when_configured() {
    use vtcode_commons::ui_protocol::DiffPreviewMode as DiffLayoutMode;

    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let mut appearance = session.core.appearance.clone();
    appearance.diff_preview_mode = DiffLayoutMode::SideBySide;
    session.handle_command(app_types::InlineCommand::SetAppearance { appearance });

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::EditApproval);
    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    let joined = lines.join("\n");

    assert!(joined.contains("side-by-side"), "header should mark side-by-side layout");
    assert!(joined.contains("Old"), "left column header should appear");
    assert!(joined.contains("New"), "right column header should appear");
}

#[test]
fn diff_overlay_renders_inline_by_default() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    show_diff_overlay(&mut session, app_types::DiffPreviewMode::EditApproval);
    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    let joined = lines.join("\n");

    assert!(!joined.contains("side-by-side"), "inline layout should not show the side-by-side badge");
}

#[test]
fn diff_overlay_header_keeps_counts_visible_for_long_paths() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let long_path = format!("src/{}", "very/long/directory/segment/".repeat(12) + "component.rs");
    session.show_diff_overlay(app_types::DiffOverlayRequest {
        file_path: long_path,
        before: "fn old() {}\n".to_string(),
        after: "fn new() {}\n".to_string(),
        hunks: Vec::new(),
        current_hunk: 0,
        mode: app_types::DiffPreviewMode::EditApproval,
        unified: None,
    });

    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    let header_line = lines
        .iter()
        .find(|line| line.contains("← Edit"))
        .expect("header line should render");
    assert!(header_line.contains("(+1 -1)"), "counts must stay visible: {header_line}");
}

#[test]
fn diff_overlay_edit_approval_keys_remain_unchanged() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::EditApproval);
    let apply = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        apply,
        Some(app_types::InlineEvent::Transient(app_types::TransientEvent::Submitted(
            app_types::TransientSubmission::DiffApply
        )))
    ));

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::EditApproval);
    let reload = session.process_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    assert!(reload.is_none());
    assert!(session.diff_preview_state().is_some());

    let reject = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(matches!(
        reject,
        Some(app_types::InlineEvent::Transient(app_types::TransientEvent::Submitted(
            app_types::TransientSubmission::DiffReject
        )))
    ));
}

#[test]
fn diff_overlay_scrolls_and_hunk_navigation_updates_cached_position() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let before = (0..20).map(|index| format!("old-{index}\n")).collect::<String>();
    let mut after_lines = (0..20).map(|index| format!("old-{index}\n")).collect::<Vec<_>>();
    after_lines[1] = "new-1\n".to_string();
    after_lines[18] = "new-18\n".to_string();
    session.show_diff_overlay(app_types::DiffOverlayRequest {
        file_path: "src/main.rs".to_string(),
        before,
        after: after_lines.concat(),
        hunks: Vec::new(),
        current_hunk: 0,
        mode: app_types::DiffPreviewMode::ReadonlyReview,
        unified: None,
    });

    let down = session.process_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(down.is_none());
    assert_eq!(session.diff_preview_state().map(|state| state.scroll_offset), Some(1));

    let tab = session.process_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(tab.is_none());
    let state = session.diff_preview_state().expect("preview remains open");
    assert_eq!(state.current_hunk, 1);
    assert!(state.scroll_offset > 1, "second hunk should move the cached viewport");

    let back = session.process_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
    assert!(back.is_none());
    let state = session.diff_preview_state().expect("preview remains open");
    assert_eq!(state.current_hunk, 0);
    assert_eq!(state.scroll_offset, 0);
}

#[test]
fn diff_overlay_keeps_large_preview_visible_after_scrolling() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let before = (0..2_100).map(|index| format!("old-{index}\n")).collect::<String>();
    let after = (0..2_100).map(|index| format!("new-{index}\n")).collect::<String>();
    session.show_diff_overlay(app_types::DiffOverlayRequest {
        file_path: "src/main.rs".to_string(),
        before,
        after,
        hunks: Vec::new(),
        current_hunk: 0,
        mode: app_types::DiffPreviewMode::ReadonlyReview,
        unified: None,
    });

    for index in 0..200 {
        let event = session.process_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        assert!(event.is_none(), "unexpected event at {index}: {event:?}");
    }

    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    assert!(!lines.iter().any(|line| line.contains("(no changes)")));
}

#[test]
fn diff_overlay_conflict_mode_maps_enter_reload_and_escape() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::FileConflict);
    let proceed = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        proceed,
        Some(app_types::InlineEvent::Transient(app_types::TransientEvent::Submitted(
            app_types::TransientSubmission::DiffProceed
        )))
    ));

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::FileConflict);
    let reload = session.process_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    assert!(matches!(
        reload,
        Some(app_types::InlineEvent::Transient(app_types::TransientEvent::Submitted(
            app_types::TransientSubmission::DiffReload
        )))
    ));

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::FileConflict);
    let abort = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(matches!(
        abort,
        Some(app_types::InlineEvent::Transient(app_types::TransientEvent::Submitted(
            app_types::TransientSubmission::DiffAbort
        )))
    ));
}

#[test]
fn diff_overlay_conflict_mode_ignores_trust_shortcuts() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::FileConflict);
    let event = session.process_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));

    assert!(event.is_none());
    assert!(matches!(
        session.diff_preview_state().map(|preview| preview.mode),
        Some(app_types::DiffPreviewMode::FileConflict)
    ));
}

#[test]
fn diff_overlay_readonly_review_maps_enter_and_escape_to_back() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::ReadonlyReview);
    let enter = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(
        enter,
        Some(app_types::InlineEvent::Transient(app_types::TransientEvent::Submitted(
            app_types::TransientSubmission::DiffAbort
        )))
    ));

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::ReadonlyReview);
    let escape = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(matches!(
        escape,
        Some(app_types::InlineEvent::Transient(app_types::TransientEvent::Submitted(
            app_types::TransientSubmission::DiffAbort
        )))
    ));
}

#[test]
fn diff_overlay_readonly_review_ignores_reload_shortcut() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::ReadonlyReview);
    let reload = session.process_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));

    assert!(reload.is_none());
    assert!(matches!(
        session.diff_preview_state().map(|preview| preview.mode),
        Some(app_types::DiffPreviewMode::ReadonlyReview)
    ));
}

#[test]
fn diff_overlay_opens_from_unified_preview_for_completed_edit_review() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let unified = "@@ -1,3 +1,3 @@\n fn main() {\n-    let old = 1;\n+    let new = 2;\n }\n";
    session.show_diff_overlay(app_types::DiffOverlayRequest {
        file_path: "src/main.rs".to_string(),
        before: String::new(),
        after: String::new(),
        hunks: Vec::new(),
        current_hunk: 0,
        mode: app_types::DiffPreviewMode::ReadonlyReview,
        unified: Some(unified.to_string()),
    });

    let state = session.diff_preview_state().expect("unified review overlay opens");
    assert_eq!(state.mode, app_types::DiffPreviewMode::ReadonlyReview);
    assert!(
        state.display_lines.iter().any(|line| line.text.contains("let new = 2")),
        "unified body must populate display lines: {:?}",
        state.display_lines
    );

    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    let joined = lines.join("\n");
    assert!(joined.contains("← Review"), "full-viewport review header should render");
    assert!(
        joined.contains("let new = 2"),
        "wrapped review body must show the unified addition text: {joined:?}"
    );
}

fn open_unified_review(session: &mut AppSession, file_path: &str, unified: &str) {
    session.show_diff_overlay(app_types::DiffOverlayRequest {
        file_path: file_path.to_string(),
        before: String::new(),
        after: String::new(),
        hunks: Vec::new(),
        current_hunk: 0,
        mode: app_types::DiffPreviewMode::ReadonlyReview,
        unified: Some(unified.to_string()),
    });
}

#[test]
fn diff_review_shows_commit_output_instead_of_an_empty_body() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let unified = "commit 0123abc\nAuthor: Dev <dev@example.com>\n\n    Rename a value\n\n\
                   diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n\
                   @@ -1,2 +1,2 @@\n fn main() {\n-old();\n+renamed();\n";
    open_unified_review(&mut session, "src/main.rs", unified);

    let joined = rendered_app_session_lines(&mut session, VIEW_ROWS).join("\n");
    assert!(joined.contains("renamed();"), "the change must be visible: {joined}");
    assert!(joined.contains("(+1 -1)"), "counts must match the body: {joined}");
}

#[test]
fn diff_review_names_every_file_and_steps_through_their_hunks() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let unified = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+A\n\
                   diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1 +1,2 @@\n-b\n+B\n+C\n";
    open_unified_review(&mut session, "src/a.rs", unified);

    let joined = rendered_app_session_lines(&mut session, VIEW_ROWS).join("\n");
    assert!(joined.contains("+++ b/src/b.rs"), "the second file must be named: {joined}");
    assert!(joined.contains("(+3 -2)"), "counts must cover both files: {joined}");

    let _ = session.process_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    let state = session.diff_preview_state().expect("review stays open");
    assert_eq!(state.current_hunk, 1);
    assert_eq!(state.display_lines[state.scroll_offset].text, "@@ -1 +1,2 @@");
}

/// Show `notice` as the newest transcript line and activate it.
fn open_notice(session: &mut AppSession, notice: &str) -> bool {
    session.core.push_line(InlineMessageKind::Tool, vec![make_segment(notice)]);
    session.open_diff_review_at_line(session.core.lines.len() - 1)
}

#[test]
fn diff_review_anchor_activation_opens_readonly_review() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let unified = "@@ -1,1 +1,1 @@\n-let old = 1;\n+let new = 2;\n";
    let notice = "… +5 lines — review full diff for src/main.rs".to_string();
    session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
        file_path: "src/main.rs".to_string(),
        unified: unified.to_string(),
        omitted_lines: 5,
        notice: notice.clone(),
    });

    assert!(open_notice(&mut session, &notice));
    let state = session.diff_preview_state().expect("review overlay opens from anchor");
    assert_eq!(state.mode, app_types::DiffPreviewMode::ReadonlyReview);
    assert!(
        state.display_lines.iter().any(|line| line.text.contains("let new = 2")),
        "activation must load unified body: {:?}",
        state.display_lines
    );
}

#[test]
fn diff_review_activation_prefers_specific_path_over_generic_label() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
        file_path: "diff".to_string(),
        unified: "@@ -1 +1 @@\n-generic\n+body\n".to_string(),
        omitted_lines: 3,
        notice: "… +3 lines — review full diff for diff".to_string(),
    });
    session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
        file_path: "src/main.rs".to_string(),
        unified: "@@ -1 +1 @@\n-old\n+let new = 2;\n".to_string(),
        omitted_lines: 5,
        notice: "… +5 lines — review full diff for src/main.rs".to_string(),
    });

    let notice = "… +5 lines — review full diff for src/main.rs".to_string();
    assert!(open_notice(&mut session, &notice));
    let state = session.diff_preview_state().expect("specific path activation");
    assert!(
        state.display_lines.iter().any(|line| line.text.contains("let new = 2")),
        "must open the path-matched payload, not the generic last anchor: {:?}",
        state.display_lines
    );
}

#[test]
fn diff_review_activation_refuses_ambiguous_notice_with_multiple_anchors() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
        file_path: "src/a.rs".to_string(),
        unified: "@@ -1 +1 @@\n-a\n+A\n".to_string(),
        omitted_lines: 2,
        notice: "… +2 lines — review full diff for src/a.rs".to_string(),
    });
    session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
        file_path: "src/b.rs".to_string(),
        unified: "@@ -1 +1 @@\n-b\n+B\n".to_string(),
        omitted_lines: 4,
        notice: "… +4 lines — review full diff for src/b.rs".to_string(),
    });

    // Path-less streams-style omission copy must not open an arbitrary body.
    assert!(!open_notice(&mut session, "... 4 lines omitted ... — review full diff"));
    assert!(session.diff_preview_state().is_none());
}

#[test]
fn remaining_inline_rows_counts_wrapped_laid_out_rows() {
    use ratatui::layout::Rect;

    let before = (0..5)
        .map(|index| format!("old-{index} {}\n", "x".repeat(80)))
        .collect::<String>();
    let after = (0..5)
        .map(|index| format!("new-{index} {}\n", "y".repeat(80)))
        .collect::<String>();
    let preview = app_types::DiffPreviewState::new_with_mode(
        "src/main.rs".to_string(),
        before,
        after,
        Vec::new(),
        app_types::DiffPreviewMode::ReadonlyReview,
    );
    let content = Rect::new(0, 0, 40, 6);
    let remaining = crate::tui::core_tui::app::session::diff_preview::remaining_inline_rows_for_test(&preview, content);
    // Long lines wrap under a short viewport, so laid-out remaining exceeds
    // a logical-line undercount.
    assert!(
        remaining >= preview.display_lines.len(),
        "wrap-aware remaining should not undercount logical lines: {remaining} vs {}",
        preview.display_lines.len()
    );
}

#[test]
fn diff_preview_suspends_task_panel_and_restores_it_on_close() {
    let mut session = AppSession::new(InlineTheme::default(), None, 30);
    session.task_panel_lines = vec!["Queued task".to_string()];
    session.set_task_panel_visible(true);

    let backend = TestBackend::new(VIEW_WIDTH, 30);
    let mut terminal = Terminal::new(backend).expect("failed to create test terminal");
    terminal
        .draw(|frame| session.render(frame))
        .expect("failed to render task panel");
    assert!(session.core.bottom_panel_area().is_some());

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::ReadonlyReview);
    assert!(!session.core.input_enabled());
    assert!(!session.core.build_input_widget_data(VIEW_WIDTH, 1).cursor_should_be_visible);

    terminal
        .draw(|frame| session.render(frame))
        .expect("failed to render diff preview");
    assert!(
        session.core.bottom_panel_area().is_none(),
        "floating diff preview should hide the lower bottom panel"
    );

    session.close_diff_overlay();
    assert!(session.core.input_enabled());
    assert!(session.core.build_input_widget_data(VIEW_WIDTH, 1).cursor_should_be_visible);

    let lines = rendered_app_session_lines(&mut session, 30);
    assert!(
        lines.iter().any(|line| line.contains("Queued task")),
        "task panel should resume after closing diff preview"
    );
}

#[test]
fn diff_overlay_resize_preserves_the_transcript_scroll_anchor() {
    let mut session = AppSession::new(InlineTheme::default(), None, 30);
    for index in 0..80 {
        session.core.push_line(
            InlineMessageKind::Agent,
            vec![make_segment(&format!(
                "history-{index} with enough text to wrap differently when the terminal becomes narrow"
            ))],
        );
    }

    let backend = TestBackend::new(80, 30);
    let mut terminal = Terminal::new(backend).expect("wide test terminal");
    terminal.draw(|frame| session.render(frame)).expect("render wide transcript");
    session.core.scroll_page_up();
    session.core.scroll_page_up();
    let before = session.core.transcript_scroll_anchor().expect("history anchor before overlay");

    show_diff_overlay(&mut session, app_types::DiffPreviewMode::ReadonlyReview);
    let backend = TestBackend::new(56, 20);
    let mut terminal = Terminal::new(backend).expect("narrow test terminal");
    terminal
        .draw(|frame| session.render(frame))
        .expect("render narrow diff overlay");
    session.close_diff_overlay();

    let backend = TestBackend::new(80, 30);
    let mut terminal = Terminal::new(backend).expect("restored test terminal");
    terminal
        .draw(|frame| session.render(frame))
        .expect("render restored transcript");
    let after = session.core.transcript_scroll_anchor().expect("history anchor after overlay");

    assert_eq!(after, before);
}

#[test]
fn diff_review_opens_again_and_never_swaps_files() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    let notice = |file: &str| format!("… +2 lines — review full diff for {file}");
    for (file, unified) in [
        ("src/a.rs", "@@ -1 +1 @@\n-a\n+first\n"),
        ("src/b.rs", "@@ -1 +1 @@\n-b\n+second\n"),
    ] {
        session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
            file_path: file.to_string(),
            unified: unified.to_string(),
            omitted_lines: 2,
            notice: notice(file),
        });
    }

    for _ in 0..2 {
        assert!(open_notice(&mut session, &notice("src/a.rs")));
        let state = session.diff_preview_state().expect("review opens");
        assert!(state.display_lines.iter().any(|line| line.text == "first"), "{:?}", state.display_lines);
        session.close_diff_overlay();
    }
}

#[test]
fn diff_overlay_paints_the_theme_background_behind_every_cell() {
    use ratatui::style::Color;
    use vtcode_commons::ui_protocol::DiffPreviewMode as DiffLayoutMode;

    for layout in [DiffLayoutMode::Inline, DiffLayoutMode::SideBySide] {
        let theme = InlineTheme {
            background: Some(RgbColor(1, 2, 3).into()),
            foreground: Some(RgbColor(200, 201, 202).into()),
            ..InlineTheme::default()
        };
        let mut session = AppSession::new(theme, None, VIEW_ROWS);
        session.core.appearance.diff_preview_mode = layout;
        // Plain text has no syntax colors, so its rows show the theme's own.
        open_unified_review(&mut session, "notes.txt", "@@ -1,2 +1,2 @@\n same\n-old\n+new\n");
        session.core.apply_view_rows(VIEW_ROWS);
        let mut terminal = Terminal::new(TestBackend::new(VIEW_WIDTH, VIEW_ROWS)).expect("test terminal");
        let frame = terminal.draw(|frame| session.render(frame)).expect("draw");

        let unpainted = frame.buffer.content().iter().filter(|cell| cell.bg == Color::Reset).count();
        assert_eq!(unpainted, 0, "{layout:?}: the terminal background shows through");
        let context = frame
            .buffer
            .content()
            .windows(4)
            .find(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>() == "same");
        assert_eq!(context.expect("context row")[0].fg, Color::Rgb(200, 201, 202), "{layout:?}");
    }
}

/// Tall enough to show both notices at once.
const TWO_NOTICE_ROWS: u16 = 30;

/// Record two edits of one file that show the same notice.
fn session_with_two_equal_notices(notice: &str) -> AppSession {
    let mut session = AppSession::new(InlineTheme::default(), None, TWO_NOTICE_ROWS);
    for change in ["first", "second"] {
        session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
            file_path: "src/wide.rs".to_string(),
            unified: format!("@@ -1 +1 @@\n-old\n+{change}\n"),
            omitted_lines: 0,
            notice: notice.to_string(),
        });
        session
            .core
            .push_line(InlineMessageKind::Tool, vec![make_segment(&format!("    {notice}"))]);
        session
            .core
            .push_line(InlineMessageKind::Agent, vec![make_segment("next step")]);
    }
    session
}

/// Click every transcript row that shows `text` and list the change each opened.
fn changes_opened_by_clicking(session: &mut AppSession, text: &str) -> Vec<String> {
    let (tx, _rx) = mpsc::unbounded_channel();
    let screen = rendered_app_session_lines(session, TWO_NOTICE_ROWS);
    let rows: Vec<usize> = (0..screen.len()).filter(|&row| screen[row].contains(text)).collect();
    rows.into_iter()
        .map(|row| {
            let row = u16::try_from(row).expect("screen row");
            left_click_app_session(session, &tx, 6, row, KeyModifiers::NONE);
            let state = session.diff_preview_state().expect("the notice opens a review");
            let added = state
                .display_lines
                .iter()
                .find(|line| line.kind == vtcode_diff::DiffDisplayKind::Addition)
                .expect("added line")
                .text
                .clone();
            session.close_diff_overlay();
            let _ = rendered_app_session_lines(session, TWO_NOTICE_ROWS);
            added
        })
        .collect()
}

#[test]
fn equal_notices_open_the_edit_they_belong_to() {
    let mut session = session_with_two_equal_notices("… diff truncated — review full diff for src/wide.rs");
    assert_eq!(changes_opened_by_clicking(&mut session, "review full diff"), ["first", "second"]);
}

#[test]
fn every_row_of_a_wrapped_notice_opens_its_edit() {
    let folder = "a_rather_long_folder_name/".repeat(4);
    let notice = format!("… diff truncated — review full diff for {folder}wide.rs");
    let mut session = session_with_two_equal_notices(&notice);
    for row_text in ["diff truncated", "wide.rs"] {
        assert_eq!(changes_opened_by_clicking(&mut session, row_text), ["first", "second"], "{row_text}");
    }
}

#[test]
fn a_notice_without_its_stored_diff_opens_nothing() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
        file_path: "src/a.rs".to_string(),
        unified: "@@ -1 +1 @@\n-a\n+A\n".to_string(),
        omitted_lines: 2,
        notice: "… +2 lines — review full diff for src/a.rs".to_string(),
    });
    // Another edit of the same file whose diff is no longer stored.
    session
        .core
        .push_line(InlineMessageKind::Tool, vec![make_segment("    … +7 lines — review full diff for src/a.rs")]);
    let (tx, _rx) = mpsc::unbounded_channel();
    let screen = rendered_app_session_lines(&mut session, VIEW_ROWS);
    let row = screen.iter().position(|line| line.contains("+7 lines")).expect("notice row");
    left_click_app_session(&mut session, &tx, 6, u16::try_from(row).expect("screen row"), KeyModifiers::NONE);
    assert!(session.diff_preview_state().is_none());
}
