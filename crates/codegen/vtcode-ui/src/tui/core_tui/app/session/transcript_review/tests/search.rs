use super::*;

#[test]
fn wrapping_preserves_blank_output_lines() {
    assert_eq!(wrap_output_line("", 20), vec![String::new()]);
    assert_eq!(wrap_output_line("abcdef", 3), vec!["abc", "def"]);
}

#[test]
fn next_match_wraps_asymmetrically() {
    assert_eq!(next_match_index(None, 0, true), None);
    assert_eq!(next_match_index(Some(0), 0, false), None);
    assert_eq!(next_match_index(None, 1, true), Some(0));
    assert_eq!(next_match_index(Some(0), 1, true), Some(0));
    assert_eq!(next_match_index(Some(0), 1, false), Some(0));
    // Asymmetric pair: forward from last wraps to first, backward from first wraps to last.
    assert_eq!(next_match_index(Some(2), 3, true), Some(0));
    assert_eq!(next_match_index(Some(0), 3, false), Some(2));
    assert_eq!(next_match_index(Some(1), 3, true), Some(2));
    assert_eq!(next_match_index(Some(1), 3, false), Some(0));
}

#[test]
fn scroll_by_clamps_at_bounds() {
    let mut session = test_session();
    for _ in 0..20 {
        add_block(&mut session, &["output"]);
    }
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.scroll_to_top();
    viewer.scroll_by(-100, 10);
    assert_eq!(viewer.scroll_top, 0);
    let max = viewer.max_scroll(10);
    assert!(max > 0);
    viewer.scroll_by(10_000, 10);
    assert_eq!(viewer.scroll_top, max);
    viewer.scroll_by(-10_000, 10);
    assert_eq!(viewer.scroll_top, 0);
}

#[test]
fn streaming_append_extends_matches_incrementally() {
    let mut session = test_session();
    add_block(&mut session, &["alpha one"]);
    add_block(&mut session, &["beta"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.search.query = "alpha".to_string();
    viewer.recompute_matches();
    assert_eq!(viewer.search.matches, vec![0]);
    assert_eq!(viewer.search.current_match, Some(0));

    // Asymmetric tail: matching line appended after a non-match.
    add_block(&mut session, &["alpha two"]);
    viewer.refresh(&session, 40, 10);
    assert_eq!(viewer.search.matches, vec![0, 2]);
    // Prefix current selection is preserved, not reset.
    assert_eq!(viewer.search.current_match, Some(0));
}

#[test]
fn refresh_without_changes_keeps_matches_untouched() {
    let mut session = test_session();
    add_block(&mut session, &["alpha one"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.search.query = "alpha".to_string();
    viewer.recompute_matches();
    assert_eq!(viewer.search.matches, vec![0]);

    viewer.refresh(&session, 40, 10);
    assert_eq!(viewer.search.matches, vec![0]);
    assert_eq!(viewer.search.current_match, Some(0));
}

#[test]
fn shortcut_hint_switches_while_searching() {
    let session = test_session();
    let idle = transcript_review_shortcut_hint(&session, false).expect("idle hint");
    assert!(idle.contains("q/Esc close"));
    let searching = transcript_review_shortcut_hint(&session, true).expect("search hint");
    assert!(!searching.contains("q/Esc close"));
    assert!(searching.contains("Esc cancel"));
}

#[test]
fn incremental_matches_full_after_mid_edit_row_shift() {
    let mut session = test_session();
    add_block(&mut session, &["alpha one"]);
    add_block(&mut session, &["beta"]);
    add_block(&mut session, &["alpha tail"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.search.query = "alpha".to_string();
    viewer.recompute_matches();
    assert_eq!(viewer.search.matches, vec![0, 2]);

    // Mid-list edit that shifts rows: expand the middle block to two lines,
    // as a rebuilt block after ReplaceLast would.
    viewer.messages[1].lowered_lines = None;
    viewer.messages[1].lines = vec!["beta".to_string(), "alpha inserted".to_string()];
    viewer.messages[1].rich_lines = vec![Line::raw("beta"), Line::raw("alpha inserted")];
    viewer.update_row_offsets();
    viewer.recompute_matches_after_refresh();

    // Independent oracle: full rescan over the same state takes a
    // different path (truncate nothing, scan from row 0).
    let mut oracle = viewer.clone();
    oracle.search.matches.clear();
    oracle.search.current_match = None;
    oracle.recompute_matches();
    assert_eq!(viewer.search.matches, oracle.search.matches);
    assert_eq!(viewer.search.matches, vec![0, 2, 3]);
}

#[test]
fn cancel_search_keeps_committed_matches() {
    let mut session = test_session();
    add_block(&mut session, &["alpha one"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.search.query = "alpha".to_string();
    viewer.recompute_matches();
    assert_eq!(viewer.search.matches, vec![0]);

    viewer.start_search();
    viewer.insert_search_text("zzz");
    viewer.cancel_search();
    assert_eq!(viewer.search.query, "alpha");
    assert_eq!(viewer.search.matches, vec![0]);
    assert_eq!(viewer.search.current_match, Some(0));
}

#[test]
fn screen_reader_review_opening_and_live_enablement_preserve_search_and_export() {
    let mut session = test_session();
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 73,
        lines: vec![
            "\x1b[31mfirst evidence long enough to wrap into many rows\x1b[0m".into(),
            "second evidence".into(),
            "tail".into(),
        ],
    });
    session.handle_command(InlineCommand::AppendToolOutputLine {
        id: 73,
        kind: InlineMessageKind::Tool,
        segments: vec![text_segment("captured evidence")],
    });
    session.open_tool_output_viewer(100, 2, None);
    let viewer = session.tool_output_viewer_state_mut().unwrap();
    assert_eq!(viewer.mode, TranscriptRenderMode::Rich);
    viewer.start_search();
    viewer.insert_search_text("evidence");
    viewer.commit_search(2);
    let export = viewer.export_text();
    assert!(export.contains("first evidence long enough to wrap into many rows"));
    assert!(export.contains("second evidence"));
    assert!(export.ends_with("tail"));
    assert!(!export.contains('\x1b'));

    let mut appearance = session.core.appearance.clone();
    appearance.screen_reader_mode = true;
    session.handle_command(InlineCommand::SetAppearance { appearance: appearance.clone() });
    let viewer = session.tool_output_viewer_state_mut().unwrap();
    assert_eq!(viewer.mode, TranscriptRenderMode::Raw);
    assert_eq!(viewer.search.matches, vec![0, 1]);
    assert_eq!(viewer.row_offsets, vec![0]);
    assert_eq!(viewer.total_lines, 3);
    assert!(viewer.scroll_top <= viewer.max_scroll(2));
    assert_eq!(viewer.export_text(), export);
    let scroll_top = viewer.scroll_top;
    viewer.set_render_mode(TranscriptRenderMode::Raw);
    assert_eq!(viewer.scroll_top, scroll_top);
    assert_eq!(viewer.search.matches, vec![0, 1]);
    viewer.toggle_render_mode();
    assert_eq!(viewer.mode, TranscriptRenderMode::Rich);
    session.handle_command(InlineCommand::SetAppearance { appearance: appearance.clone() });
    assert_eq!(
        session.tool_output_viewer_state().unwrap().mode,
        TranscriptRenderMode::Rich,
        "reapplying config preserves manual toggle"
    );
    appearance.screen_reader_mode = false;
    session.handle_command(InlineCommand::SetAppearance { appearance: appearance.clone() });
    assert_eq!(session.tool_output_viewer_state().unwrap().mode, TranscriptRenderMode::Rich);
    appearance.screen_reader_mode = true;
    session.handle_command(InlineCommand::SetAppearance { appearance });
    session.close_tool_output_viewer();
    for focus in [None, Some(73)] {
        if let Some(id) = focus {
            session.core.apply_transcript_width(100);
            session.core.apply_transcript_rows(2);
            session.handle_command(InlineCommand::FocusTranscriptReview { id });
        } else {
            session.open_tool_output_viewer(100, 2, None);
        }
        let viewer = session.tool_output_viewer_state_mut().unwrap();
        assert_eq!(viewer.mode, TranscriptRenderMode::Raw);
        assert_eq!(viewer.focus_target, None);
        assert_eq!(viewer.scroll_top, if focus.is_some() { 0 } else { 1 });
        assert!(viewer.scroll_top <= viewer.max_scroll(2));
        assert_eq!(viewer.export_text(), export);
        viewer.toggle_render_mode();
        viewer.toggle_render_mode();
        assert_eq!(viewer.mode, TranscriptRenderMode::Raw);
    }
}

#[test]
fn review_mode_setter_invalidates_wrapped_search_rows_and_clamps_cancel_scroll() {
    let mut viewer = ToolOutputViewerState {
        height: 1,
        messages: vec![CachedToolOutputBlock {
            lines: vec!["first target second target".into(), "tail".into()],
            rich_lines: vec![
                Line::raw("first"),
                Line::raw("target"),
                Line::raw("second"),
                Line::raw("target"),
                Line::raw("tail"),
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    viewer.update_row_offsets();
    viewer.start_search();
    viewer.insert_search_text("target");
    viewer.commit_search(1);
    assert_eq!(viewer.search.matches, vec![1, 3]);
    viewer.scroll_to_bottom(1);
    viewer.start_search();
    viewer.set_render_mode(TranscriptRenderMode::Raw);
    assert_eq!(viewer.search.matches, vec![0]);
    assert_eq!(viewer.total_lines, 2);
    assert_eq!(viewer.scroll_top, 1);
    viewer.cancel_search();
    assert!(viewer.scroll_top <= 1);
    assert_eq!(viewer.current_match_line(), Some(0));
    viewer.toggle_render_mode();
    assert_eq!(viewer.search.matches, vec![1, 3]);
}
