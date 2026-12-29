use super::*;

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
    viewer.scroll_to_top(&session);
    viewer.scroll_by(&session, -100, 10);
    assert_eq!(viewer.scroll_top, 0);
    let max = viewer.max_scroll(10);
    assert!(max > 0);
    viewer.scroll_by(&session, 10_000, 10);
    assert_eq!(viewer.scroll_top, max);
    viewer.scroll_by(&session, -10_000, 10);
    assert_eq!(viewer.scroll_top, 0);
}

#[test]
fn streaming_append_extends_matches_incrementally() {
    let mut session = test_session();
    add_block(&mut session, &["alpha one"]);
    add_block(&mut session, &["beta"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.search.query = "alpha".to_string();
    viewer.recompute_matches(&session);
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
    viewer.recompute_matches(&session);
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
    viewer.recompute_matches(&session);
    assert_eq!(viewer.search.matches, vec![0, 2]);

    // Mid-list change that shifts rows: the middle block is replaced by one
    // with two lines.
    session.tool_output_blocks[1].id = 99;
    session.tool_output_blocks[1].lines = vec!["beta".to_string(), "alpha inserted".to_string()];
    session.tool_output_revision += 1;
    viewer.refresh(&session, 40, 10);

    // Independent oracle: full rescan over the same state takes a
    // different path (truncate nothing, scan from row 0).
    let mut oracle = viewer.clone();
    oracle.search.matches.clear();
    oracle.search.current_match = None;
    oracle.recompute_matches(&session);
    assert_eq!(viewer.search.matches, oracle.search.matches);
    assert_eq!(viewer.search.matches, vec![0, 2, 3]);
}

#[test]
fn cancel_search_keeps_committed_matches() {
    let mut session = test_session();
    add_block(&mut session, &["alpha one"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.search.query = "alpha".to_string();
    viewer.recompute_matches(&session);
    assert_eq!(viewer.search.matches, vec![0]);

    viewer.start_search(&session);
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
    let export = session
        .with_review(|session, viewer| {
            assert_eq!(viewer.mode, TranscriptRenderMode::Rich);
            viewer.start_search(session);
            viewer.insert_search_text("evidence");
            viewer.commit_search(session, 2);
            viewer.export_text(session)
        })
        .unwrap();
    assert!(export.contains("first evidence long enough to wrap into many rows"));
    assert!(export.contains("second evidence"));
    assert!(export.ends_with("tail"));
    assert!(!export.contains('\x1b'));

    let mut appearance = session.core.appearance.clone();
    appearance.screen_reader_mode = true;
    session.handle_command(InlineCommand::SetAppearance { appearance: appearance.clone() });
    session
        .with_review(|session, viewer| {
            assert_eq!(viewer.mode, TranscriptRenderMode::Raw);
            assert_eq!(viewer.search.matches, vec![0, 1]);
            assert_eq!(viewer.index.first_row(0), 0);
            assert_eq!(viewer.line_count(), 3);
            assert!(viewer.scroll_top <= viewer.max_scroll(2));
            assert_eq!(viewer.export_text(session), export);
            let scroll_top = viewer.scroll_top;
            viewer.set_render_mode(session, TranscriptRenderMode::Raw);
            assert_eq!(viewer.scroll_top, scroll_top);
            assert_eq!(viewer.search.matches, vec![0, 1]);
            viewer.toggle_render_mode(session);
            assert_eq!(viewer.mode, TranscriptRenderMode::Rich);
        })
        .unwrap();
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
        session
            .with_review(|session, viewer| {
                assert_eq!(viewer.mode, TranscriptRenderMode::Raw);
                assert_eq!(viewer.focus_target, None);
                assert_eq!(viewer.scroll_top, if focus.is_some() { 0 } else { 1 });
                assert!(viewer.scroll_top <= viewer.max_scroll(2));
                assert_eq!(viewer.export_text(session), export);
                viewer.toggle_render_mode(session);
                viewer.toggle_render_mode(session);
                assert_eq!(viewer.mode, TranscriptRenderMode::Raw);
            })
            .unwrap();
    }
}

#[test]
fn mode_switch_while_searching_follows_the_text_each_mode_shows() {
    let mut session = test_session();
    // Rich rows blank the header marker, so only raw rows can match it.
    add_block(&mut session, &["• Ran target", "tail target"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 1);
    viewer.start_search(&session);
    viewer.insert_search_text("• ran");
    viewer.commit_search(&session, 1);
    assert!(viewer.search.matches.is_empty());

    viewer.scroll_to_bottom(1);
    viewer.start_search(&session);
    viewer.set_render_mode(&session, TranscriptRenderMode::Raw);
    assert_eq!(viewer.search.matches, vec![0]);
    assert_eq!(viewer.line_count(), 2, "both modes have the same rows");
    viewer.cancel_search();
    assert_eq!(viewer.scroll_top, 1);
    assert_eq!(viewer.current_match_line(), Some(0));
    viewer.toggle_render_mode(&session);
    assert!(viewer.search.matches.is_empty());
}
