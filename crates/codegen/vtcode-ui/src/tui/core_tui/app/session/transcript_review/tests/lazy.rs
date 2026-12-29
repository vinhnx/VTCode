//! Work and memory bounds: what is laid out, when, and what stays put.

use super::*;
use crate::tui::core_tui::session::text_utils::char_display_width;
use ratatui::{Terminal, backend::TestBackend};

/// Independent reference: the character-by-character hard wrap.
fn reference_wrap(line: &str, width: usize) -> Vec<String> {
    let mut rows = vec![String::new()];
    let mut used = 0usize;
    for ch in line.chars() {
        let cells = char_display_width(ch);
        if !rows.last().is_some_and(String::is_empty) && used + cells > width {
            rows.push(String::new());
            used = 0;
        }
        if let Some(row) = rows.last_mut() {
            row.push(ch);
        }
        used += cells;
    }
    rows
}

#[test]
fn wrapped_rows_match_the_reference_however_they_are_read() {
    let lines = [
        "",
        "a",
        "abc",
        "abcd",
        "abcdef",
        "abcdefg",
        "tab\tseparated\tcells",
        "漢字かな混じり文",
        "mixed 漢 ascii 字",
        "e\u{301}\u{301}e\u{301}",
        "\u{200b}\u{200b}",
        "del\u{7f}ete",
    ];
    for line in lines {
        for width in [1, 2, 3, 6, 7, 80] {
            let expected = reference_wrap(line, width);
            let rows = wrap_rows(line, width).map(str::to_owned).collect::<Vec<_>>();
            assert_eq!(rows, expected, "{line:?} at {width}");
            assert_eq!(wrap_rows(line, width).count(), expected.len(), "count {line:?} at {width}");
            for skipped in 0..=expected.len() + 1 {
                let rest = wrap_rows(line, width).skip(skipped).collect::<Vec<_>>();
                assert_eq!(rest, expected.get(skipped..).unwrap_or_default(), "{line:?} at {width} from {skipped}");
            }
        }
    }
}

fn push_messages(session: &mut AppSession, range: std::ops::Range<usize>) {
    for index in range {
        session.handle_command(InlineCommand::AppendLine {
            kind: InlineMessageKind::Agent,
            segments: vec![text_segment(format!("message-{index}"))],
        });
    }
}

fn draw(session: &mut AppSession, terminal: &mut Terminal<TestBackend>) {
    terminal.draw(|frame| session.render(frame)).expect("review frame");
}

fn review(session: &AppSession) -> &ToolOutputViewerState {
    session.tool_output_viewer_state().expect("review open")
}

#[test]
fn opening_measures_only_the_tail_and_only_once() {
    let mut session = test_session();
    push_messages(&mut session, 0..2_000);
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("test backend");
    draw(&mut session, &mut terminal);

    session.open_tool_output_viewer(7, 5, None);
    let opened = review(&session).index.measured_blocks;
    assert!(opened <= 30, "open lays out one viewport, not {opened} blocks");

    draw(&mut session, &mut terminal);
    let first_frame = review(&session).index.measured_blocks;
    assert!(
        first_frame <= opened + ui::TUI_REVIEW_MEASURE_BATCH_BLOCKS,
        "the first frame reuses the open and adds one batch: {first_frame}"
    );
    let shown = |terminal: &Terminal<TestBackend>| terminal.backend().to_string();
    assert!(shown(&terminal).contains("message-1999"));
    assert!(session.needs_animation_tick(), "older history is still pending");

    // Later frames finish the job without moving the text on screen.
    let mut frames = 0;
    while session.needs_animation_tick() {
        session.handle_tick();
        assert!(session.take_redraw(), "a pending batch must request its frame");
        draw(&mut session, &mut terminal);
        frames += 1;
        assert!(frames < 20, "measuring must finish");
    }
    assert_eq!(review(&session).index.measured_blocks, 2_000);
    assert!(shown(&terminal).contains("message-1999"));
}

#[test]
fn reopening_an_unchanged_session_measures_nothing() {
    let mut session = test_session();
    push_messages(&mut session, 0..300);
    session.open_tool_output_viewer(80, 10, None);
    session.with_review(|session, viewer| viewer.measure_all(session));
    let measured = review(&session).index.measured_blocks;
    session.close_tool_output_viewer();

    session.open_tool_output_viewer(80, 10, None);
    assert_eq!(review(&session).index.measured_blocks, measured);
    session.close_tool_output_viewer();

    push_messages(&mut session, 300..301);
    session.open_tool_output_viewer(80, 10, None);
    // The previous last message is laid out again: its gap depends on what follows.
    assert_eq!(review(&session).index.measured_blocks, measured + 2);
    let export = review(&session).export_text(&session);
    assert!(export.ends_with("message-300"));
}

#[test]
fn scrolling_keeps_only_nearby_messages_laid_out() {
    let mut session = test_session();
    push_messages(&mut session, 0..1_000);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    for _ in 0..100 {
        viewer.scroll_full_page_up(&session, 10);
        let _rows = viewer.visible_lines(&session, 10);
        assert!(viewer.bodies.len() <= 31, "{} bodies held", viewer.bodies.len());
    }
}

#[test]
fn scrolling_up_reaches_history_that_was_not_measured_yet() {
    let mut session = test_session();
    push_messages(&mut session, 0..2_000);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.scroll_by(&session, -1_500, 10);
    let shown = viewer.visible_lines(&session, 1);
    // The last page starts at message 1990 and the scroll goes 1,500 up.
    assert_eq!(line_text(&shown[0]).trim_end(), "message-490");
    viewer.scroll_to_top(&session);
    assert_eq!(line_text(&viewer.visible_lines(&session, 1)[0]).trim_end(), "message-0");
    assert!(viewer.status_label().starts_with("line 1/2000 "), "{}", viewer.status_label());
}

#[test]
fn eviction_keeps_heights_and_the_text_being_read() {
    let mut session = test_session();
    push_messages(&mut session, 0..ui::TUI_TRANSCRIPT_MAX_MSGS);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.measure_all(&session);
    viewer.scroll_by(&session, -500, 10);
    let before = viewer.visible_lines(&session, 10);
    let measured = viewer.index.measured_blocks;

    push_messages(&mut session, ui::TUI_TRANSCRIPT_MAX_MSGS..ui::TUI_TRANSCRIPT_MAX_MSGS + 1);
    assert!(session.core.evicted_message_count > 0, "fixture must evict");
    viewer.refresh(&session, 80, 10);

    assert_eq!(viewer.visible_lines(&session, 10), before);
    viewer.measure_all(&session);
    let again = viewer.index.measured_blocks - measured;
    assert!(again <= 3, "only the new message and changed neighbours are laid out, not {again}");
}

#[test]
fn eviction_keeps_the_selected_search_match() {
    let mut session = test_session();
    push_messages(&mut session, 0..ui::TUI_TRANSCRIPT_MAX_MSGS);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.start_search(&session);
    viewer.insert_search_text("77");
    viewer.commit_search(&session, 10);
    while !line_text(&viewer.visible_lines(&session, 1)[0]).starts_with("message-3077") {
        viewer.jump_next_match(10);
    }
    push_messages(&mut session, ui::TUI_TRANSCRIPT_MAX_MSGS..ui::TUI_TRANSCRIPT_MAX_MSGS + 1);
    viewer.refresh(&session, 80, 10);
    let row = viewer.current_match_line().expect("match stays selected");
    assert_eq!(painted_text(&session, &viewer)[row].trim_end(), "message-3077");
}

#[test]
fn resizing_keeps_the_capture_line_being_read() {
    let mut session = test_session();
    let lines = (0..400)
        .map(|row| format!("{row:03} {}", "x".repeat(row % 90)))
        .collect::<Vec<_>>();
    add_block(&mut session, &lines.iter().map(String::as_str).collect::<Vec<_>>());
    let mut viewer = ToolOutputViewerState::open(&session, 94, 10);
    viewer.scroll_by(&session, -200, 10);
    assert!(line_text(&viewer.visible_lines(&session, 1)[0]).starts_with("190 "));

    viewer.refresh(&session, 20, 10);
    assert!(line_text(&viewer.visible_lines(&session, 1)[0]).starts_with("190 "));
    viewer.refresh(&session, 94, 10);
    assert!(line_text(&viewer.visible_lines(&session, 1)[0]).starts_with("190 "));
}

#[test]
fn every_scroll_position_shows_the_same_rows_as_the_whole_review() {
    let mut session = test_session();
    push_messages(&mut session, 0..3);
    add_block(
        &mut session,
        &[
            "• Ran wide 漢字漢字漢字漢字",
            "",
            "\u{1b}[31mred text that wraps twice over\u{1b}[0m",
            "end",
        ],
    );
    add_block(&mut session, &[]);
    push_messages(&mut session, 3..5);
    add_block(&mut session, &["plain"]);
    for mode in [TranscriptRenderMode::Rich, TranscriptRenderMode::Raw] {
        let mut viewer = ToolOutputViewerState::open(&session, 12, 4);
        viewer.set_render_mode(&session, mode);
        viewer.measure_all(&session);
        let all = painted_rows(&session, &viewer);
        assert!(all.len() > 12);
        for top in 0..=all.len() - 4 {
            viewer.scroll_top = top;
            assert_eq!(viewer.visible_lines(&session, 4), all[top..top + 4], "{mode:?} from {top}");
        }
        if mode == TranscriptRenderMode::Raw {
            assert_eq!(painted_text(&session, &viewer).join("\n"), viewer.export_text(&session));
        }
    }
}

#[test]
fn a_following_tool_row_updates_the_gap_of_the_message_above() {
    let mut session = test_session();
    push_messages(&mut session, 0..1);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::User,
        segments: vec![text_segment("next prompt")],
    });
    viewer.refresh(&session, 80, 10);
    let fresh = ToolOutputViewerState::open(&session, 80, 10);
    assert_eq!(painted_text(&session, &viewer), painted_text(&session, &fresh));
    assert_eq!(viewer.line_count(), fresh.line_count());
}

#[test]
fn open_review_keeps_captures_within_the_retained_limit() {
    let mut session = test_session();
    let limit = ui::TUI_TOOL_OUTPUT_BLOCKS_MAX as u64;
    for id in 1..=limit {
        session.record_tool_output_block(id, vec![format!("capture-{id}")]);
    }
    session.open_tool_output_viewer(80, 10, None);
    session.with_review(|session, viewer| viewer.scroll_by(session, -100, 10));
    let shown = session
        .with_review(|session, viewer| viewer.visible_lines(session, 10))
        .expect("review open");
    for id in limit + 1..=limit * 3 {
        session.record_tool_output_block(id, vec![format!("capture-{id}")]);
        session.with_review(|_, _| ());
    }
    assert!(session.tool_output_blocks.len() <= ui::TUI_TOOL_OUTPUT_BLOCKS_MAX + 1);
    let still_shown = session
        .with_review(|session, viewer| viewer.visible_lines(session, 10))
        .expect("review open");
    assert_eq!(still_shown, shown, "captures on screen stay put while older ones are dropped");
}

#[test]
fn evidence_target_follows_the_wrapped_capture_line() {
    let mut session = test_session();
    let link = format!("[evidence](vtcode-evidence:session-1:4:{})", "a".repeat(64));
    add_block(&mut session, &["intro line that wraps over", &link, "tail"]);
    let mut viewer = ToolOutputViewerState::open(&session, 20, 12);
    viewer.content_area = Rect::new(1, 1, 20, 12);
    viewer.scroll_to_top(&session);
    let expected = format!("vtcode-evidence:session-1:4:{}", "a".repeat(64));
    let hits = (1..=12)
        .map(|row| viewer.evidence_at(&session, 3, row).as_deref() == Some(expected.as_str()))
        .collect::<Vec<_>>();
    // Two intro rows, then every row of the wrapped link, then the tail.
    let link_rows = link.len().div_ceil(20);
    let expected_hits = (0..12).map(|row| (2..2 + link_rows).contains(&row)).collect::<Vec<_>>();
    assert_eq!(hits, expected_hits);
}

fn stream_live_output(session: &mut AppSession, rows: std::ops::Range<usize>) {
    for row in rows {
        session.handle_command(InlineCommand::AppendLine {
            kind: InlineMessageKind::Pty,
            segments: vec![text_segment(if row == 0 {
                "• Ran make".to_string()
            } else {
                format!("  out-{row:02}")
            })],
        });
    }
}

/// End the live command the way the host does: save its output, then fold the
/// live rows into one summary row.
fn finish_live_output(session: &mut AppSession, id: u64, rows: usize) {
    let mut lines = vec!["• Ran make".to_string()];
    lines.extend((1..rows).map(|row| format!("  out-{row:02}")));
    session.handle_command(InlineCommand::RecordToolOutput { id, lines });
    session.handle_command(InlineCommand::CollapsePtyBlock(vtcode_commons::ui_protocol::CompactActivityMetadata {
        group_id: id,
        facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
        command: None,
        suffix: None,
        review_anchor: Some(id),
        review_anchors: vec![id],
    }));
}

fn top_row(session: &AppSession, viewer: &mut ToolOutputViewerState) -> String {
    line_text(&viewer.visible_lines(session, 1)[0]).trim_end().to_string()
}

/// Number of the live output row at the top of the view.
fn output_row_being_read(session: &AppSession, viewer: &mut ToolOutputViewerState) -> usize {
    let row = top_row(session, viewer);
    let number = row.trim().strip_prefix("out-").and_then(|number| number.parse().ok());
    number.unwrap_or_else(|| panic!("the reader left the output for {row:?}"))
}

#[test]
fn a_finished_command_keeps_the_row_being_read() {
    // The second case has nothing above the command to hold on to.
    for messages in [20, 0] {
        let mut session = test_session();
        push_messages(&mut session, 0..messages);
        stream_live_output(&mut session, 0..40);
        let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
        viewer.scroll_by(&session, -7, 10);
        let reading = output_row_being_read(&session, &mut viewer);

        finish_live_output(&mut session, 5, 40);
        viewer.refresh(&session, 80, 10);

        // The blank row above live output goes away with it.
        let moved = output_row_being_read(&session, &mut viewer).abs_diff(reading);
        assert!(moved <= 1, "moved {moved} rows after {messages} messages");
    }
}

#[test]
fn a_finished_command_keeps_the_row_when_later_messages_arrive_in_the_same_frame() {
    // The new messages reuse the positions of removed live rows, so a reader
    // near the start of the output must not be sent to one of them.
    for up in [27, 25, 7] {
        let mut session = test_session();
        push_messages(&mut session, 0..20);
        stream_live_output(&mut session, 0..40);
        let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
        viewer.scroll_by(&session, -up, 10);
        let reading = output_row_being_read(&session, &mut viewer);

        finish_live_output(&mut session, 5, 40);
        push_messages(&mut session, 20..26);
        viewer.refresh(&session, 80, 10);

        let moved = output_row_being_read(&session, &mut viewer).abs_diff(reading);
        assert!(moved <= 1, "moved {moved} rows from {up} rows up");
    }
}

#[test]
fn growing_live_output_keeps_the_row_being_read() {
    let mut session = test_session();
    push_messages(&mut session, 0..20);
    let live = |rows: usize| InlineCommand::ReplaceTrailingPty {
        owner: Some("run-1".to_string()),
        lines: (0..rows).map(|row| vec![text_segment(format!("out-{row:02}"))]).collect(),
        link_ranges: None,
    };
    session.handle_command(live(30));
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.scroll_by(&session, -7, 10);
    let reading = top_row(&session, &mut viewer);
    assert!(reading.contains("out-"), "fixture reads live output, not {reading:?}");
    session.handle_command(live(45));
    viewer.refresh(&session, 80, 10);
    assert_eq!(top_row(&session, &mut viewer), reading);
}

#[test]
fn a_block_that_only_disappears_leaves_the_reader_at_the_next_one() {
    let mut session = test_session();
    for id in 0..30 {
        add_block(&mut session, &[&format!("first-{id}"), &format!("second-{id}")]);
    }
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.measure_all(&session);
    viewer.scroll_top = 21;
    assert_eq!(top_row(&session, &mut viewer), "second-10");

    session.tool_output_blocks.remove(10);
    session.tool_output_revision += 1;
    viewer.refresh(&session, 80, 10);

    assert_eq!(top_row(&session, &mut viewer), "first-11");
}

#[test]
fn evicting_everything_above_and_at_the_reader_shows_the_oldest_kept_row() {
    let mut session = test_session();
    push_messages(&mut session, 0..ui::TUI_TRANSCRIPT_MAX_MSGS);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.scroll_to_top(&session);
    viewer.scroll_by(&session, 1, 10);
    push_messages(&mut session, ui::TUI_TRANSCRIPT_MAX_MSGS..ui::TUI_TRANSCRIPT_MAX_MSGS + 1);
    let evicted = session.core.evicted_message_count;
    assert!(evicted > 1, "fixture must evict the row being read");
    viewer.refresh(&session, 80, 10);
    assert_eq!(viewer.scroll_top, 0);
    assert_eq!(top_row(&session, &mut viewer), format!("message-{evicted}"));
}

#[test]
fn clearing_the_transcript_leaves_a_valid_position() {
    let mut session = test_session();
    push_messages(&mut session, 0..50);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.scroll_by(&session, -5, 10);
    session.handle_command(InlineCommand::ClearScreen);
    viewer.refresh(&session, 80, 10);
    assert_eq!(viewer.scroll_top, 0);
    assert_eq!(viewer.index.total_rows(), 0);
}

#[test]
fn reopening_at_a_new_width_measures_only_the_tail() {
    let mut session = test_session();
    push_messages(&mut session, 0..2_000);
    session.open_tool_output_viewer(80, 10, None);
    session.with_review(|session, viewer| viewer.measure_all(session));
    let measured = review(&session).index.measured_blocks;
    session.close_tool_output_viewer();

    session.open_tool_output_viewer(60, 10, None);
    let again = review(&session).index.measured_blocks - measured;
    assert!((1..=30).contains(&again), "a reopen lays out one viewport, not {again} blocks");
    assert!(review(&session).is_at_bottom(10));
}

#[test]
fn a_capture_keeps_its_place_and_height_when_its_summary_row_is_evicted() {
    let mut session = test_session();
    stream_live_output(&mut session, 0..3);
    finish_live_output(&mut session, 5, 40);
    assert_eq!(session.tool_output_blocks[0].anchor_line, Some(0));
    push_messages(&mut session, 1..ui::TUI_TRANSCRIPT_MAX_MSGS);
    assert_eq!(session.core.evicted_message_count, 0);
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    viewer.scroll_to_top(&session);
    viewer.scroll_by(&session, 12, 10);
    let reading = top_row(&session, &mut viewer);
    assert_eq!(reading, "  out-12");
    let measured = viewer.index.measured_blocks;

    push_messages(&mut session, ui::TUI_TRANSCRIPT_MAX_MSGS..ui::TUI_TRANSCRIPT_MAX_MSGS + 1);
    assert_eq!(session.tool_output_blocks[0].anchor_line, None, "fixture must evict the summary row");
    viewer.refresh(&session, 80, 10);

    assert_eq!(top_row(&session, &mut viewer), reading);
    let again = viewer.index.measured_blocks - measured;
    assert!(again <= 3, "the capture keeps its height, but {again} blocks were laid out");
}

#[test]
fn enabling_the_screen_reader_switches_a_review_under_another_overlay() {
    let mut session = test_session();
    push_messages(&mut session, 0..3);
    session.open_tool_output_viewer(80, 10, None);
    session.show_help_modal();
    assert!(session.tool_output_viewer_state().is_none(), "fixture must cover the review");

    let mut appearance = session.core.appearance.clone();
    appearance.screen_reader_mode = true;
    session.handle_command(InlineCommand::SetAppearance { appearance });
    session.close_transient();

    assert_eq!(review(&session).render_mode(), TranscriptRenderMode::Raw);
}
