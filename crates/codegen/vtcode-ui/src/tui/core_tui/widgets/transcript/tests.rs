use super::*;
use crate::tui::core_tui::types::{InlineMessageKind, InlineSegment, InlineTextStyle, InlineTheme};
use std::sync::Arc;

fn segment(text: &str) -> InlineSegment {
    InlineSegment {
        text: text.to_string(),
        style: Arc::new(InlineTextStyle::default()),
    }
}

#[test]
fn transcript_flash_bolds_only_landed_rows_at_both_boundaries() {
    use ratatui::style::Modifier as RatModifier;
    use ratatui::text::Line as RatLine;

    let mut lines = vec![
        RatLine::raw("r0"),
        RatLine::raw("r1"),
        RatLine::raw("r2"),
        RatLine::raw("r3"),
    ];
    // Viewport starts at global row 1; the landed message spans rows 1..3.
    apply_transcript_flash(&mut lines, 1, (1, 3));
    let bolded: Vec<bool> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .any(|span| span.style.add_modifier.contains(RatModifier::BOLD))
        })
        .collect();
    assert_eq!(bolded, vec![true, true, false, false], "only rows 1..3 bold");
    // A range outside the window paints nothing.
    let mut lines = vec![RatLine::raw("r0"), RatLine::raw("r1")];
    apply_transcript_flash(&mut lines, 10, (0, 2));
    assert!(
        lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .all(|span| !span.style.add_modifier.contains(RatModifier::BOLD)),
        "off-window range paints nothing"
    );
}

#[test]
fn full_width_diff_tint_survives_paragraph_default_bg() {
    use ratatui::style::Style as RatStyle;
    use ratatui::text::{Line as RatLine, Span as RatSpan};

    let area = Rect::new(0, 0, 20, 1);
    let mut buf = Buffer::empty(area);
    // Simulate Paragraph painting the whole area with the terminal default.
    buf.set_style(area, RatStyle::default().bg(Color::Black));
    let line = RatLine::from(vec![RatSpan::styled("+ hi", RatStyle::default().bg(Color::Rgb(20, 58, 45)))]);
    let lines = vec![line];
    // Correct order: Paragraph (already simulated) then full-width tint.
    apply_full_width_line_backgrounds(&mut buf, area, &lines, Some(Color::Black));

    let bg = Color::Rgb(20, 58, 45);
    assert_eq!(buf[(0, 0)].bg, bg, "left edge must keep the tint");
    assert_eq!(buf[(19, 0)].bg, bg, "right edge must be full-width tinted");
}

#[test]
fn full_width_fill_preserves_word_chip_backgrounds() {
    use ratatui::style::Style as RatStyle;
    use ratatui::text::{Line as RatLine, Span as RatSpan};

    let area = Rect::new(0, 0, 20, 1);
    let mut buf = Buffer::empty(area);
    let line_bg = Color::Rgb(20, 58, 45);
    let chip_bg = Color::Rgb(36, 100, 70);
    buf.set_style(area, RatStyle::default().bg(Color::Black));
    // Simulate Paragraph writing: line tint on part, chip on "words".
    buf[(3, 0)].bg = chip_bg;
    buf[(4, 0)].bg = chip_bg;
    buf[(5, 0)].bg = line_bg;

    let line = RatLine::from(vec![RatSpan::styled("ab", RatStyle::default().bg(line_bg))]);
    apply_full_width_line_backgrounds(&mut buf, area, &[line], Some(Color::Black));

    assert_eq!(buf[(3, 0)].bg, chip_bg, "word chip must not be overwritten");
    assert_eq!(buf[(4, 0)].bg, chip_bg, "word chip must not be overwritten");
    assert_eq!(buf[(19, 0)].bg, line_bg, "empty cells fill with line tint");
    assert_eq!(buf[(0, 0)].bg, line_bg);
}

#[test]
fn full_width_fill_uses_the_row_tint_when_word_chips_are_present() {
    use ratatui::style::Style as RatStyle;
    use ratatui::text::{Line as RatLine, Span as RatSpan};

    let area = Rect::new(0, 0, 20, 1);
    let mut buf = Buffer::empty(area);
    let line_bg = Color::Rgb(20, 58, 45);
    let chip_bg = Color::Rgb(36, 100, 70);
    buf.set_style(area, RatStyle::default().bg(Color::Black));
    for x in 1..8 {
        buf[(x, 0)].bg = chip_bg;
    }
    let line = RatLine::from(vec![
        RatSpan::styled("+", RatStyle::default().bg(line_bg)),
        RatSpan::styled("changed", RatStyle::default().bg(chip_bg)),
        RatSpan::styled(" ", RatStyle::default().bg(line_bg)),
    ]);

    apply_full_width_line_backgrounds(&mut buf, area, &[line], Some(Color::Black));

    assert_eq!(buf[(1, 0)].bg, chip_bg, "word chip must remain stronger");
    assert_eq!(buf[(19, 0)].bg, line_bg, "row tint must fill after word chip");
}

#[test]
fn full_width_fill_uses_the_marker_tint_when_syntax_chips_outnumber_it() {
    use ratatui::style::Style as RatStyle;
    use ratatui::text::{Line as RatLine, Span as RatSpan};

    let area = Rect::new(0, 0, 20, 1);
    let mut buf = Buffer::empty(area);
    let line_bg = Color::Rgb(20, 58, 45);
    let chip_bg = Color::Rgb(36, 100, 70);
    buf.set_style(area, RatStyle::default().bg(Color::Black));
    let line = RatLine::from(vec![
        RatSpan::styled("+", RatStyle::default().bg(line_bg)),
        RatSpan::styled("changed", RatStyle::default().bg(chip_bg)),
        RatSpan::styled(" syntax", RatStyle::default().bg(chip_bg)),
        RatSpan::styled(" tokens", RatStyle::default().bg(chip_bg)),
    ]);

    apply_full_width_line_backgrounds(&mut buf, area, &[line], Some(Color::Black));

    assert_eq!(buf[(19, 0)].bg, line_bg, "padding must use the marker tint");
}

#[test]
fn full_width_fill_does_not_misclassify_dash_prefixed_word_chip() {
    use ratatui::style::Style as RatStyle;
    use ratatui::text::{Line as RatLine, Span as RatSpan};

    let area = Rect::new(0, 0, 36, 1);
    let mut buf = Buffer::empty(area);
    let line_bg = Color::Rgb(70, 38, 42);
    let chip_bg = Color::Rgb(140, 52, 58);
    buf.set_style(area, RatStyle::default().bg(Color::Black));
    let line = RatLine::from(vec![
        RatSpan::styled("-", RatStyle::default().bg(line_bg)),
        RatSpan::styled(" 256 │ vtcode trajectory ", RatStyle::default().bg(line_bg)),
        RatSpan::styled("--last", RatStyle::default().bg(chip_bg)),
    ]);
    for x in 25..31 {
        buf[(x, 0)].bg = chip_bg;
    }

    apply_full_width_line_backgrounds(&mut buf, area, &[line], Some(Color::Black));

    assert_eq!(buf[(26, 0)].bg, chip_bg, "intraline chip must remain stronger");
    assert_eq!(buf[(35, 0)].bg, line_bg, "a dash-prefixed chip must not create a tint gap");
}

#[test]
fn full_width_fill_survives_an_uncolored_indent_before_the_marker() {
    use ratatui::style::Style as RatStyle;
    use ratatui::text::{Line as RatLine, Span as RatSpan};

    let area = Rect::new(0, 0, 20, 1);
    let mut buf = Buffer::empty(area);
    let line_bg = Color::Rgb(20, 58, 45);
    buf.set_style(area, RatStyle::default().bg(Color::Black));
    let line = RatLine::from(vec![
        RatSpan::raw("    "),
        RatSpan::styled("+", RatStyle::default().bg(line_bg)),
        RatSpan::styled("new", RatStyle::default().bg(line_bg)),
    ]);

    apply_full_width_line_backgrounds(&mut buf, area, &[line], Some(Color::Black));

    assert_eq!(buf[(19, 0)].bg, line_bg, "indentation must not disable row tinting");
}

#[test]
fn full_width_fill_skips_side_by_side_dividers() {
    use ratatui::style::Style as RatStyle;
    use ratatui::text::{Line as RatLine, Span as RatSpan};

    let area = Rect::new(0, 0, 20, 1);
    let mut buf = Buffer::empty(area);
    let left_bg = Color::Rgb(70, 38, 42);
    let right_bg = Color::Rgb(20, 58, 45);
    buf.set_style(area, RatStyle::default().bg(Color::Black));
    let line = RatLine::from(vec![
        RatSpan::styled("-", RatStyle::default().bg(left_bg)),
        RatSpan::raw("old       "),
        RatSpan::raw("│"),
        RatSpan::styled("+", RatStyle::default().bg(right_bg)),
        RatSpan::styled("new", RatStyle::default().bg(right_bg)),
    ]);

    apply_full_width_line_backgrounds(&mut buf, area, &[line], Some(Color::Black));

    assert_eq!(buf[(19, 0)].bg, Color::Black, "pane tint must not bleed across the row");
}

fn row_text(buf: &Buffer, area: Rect, row: u16) -> String {
    (area.left()..area.right()).map(|x| buf[(x, row)].symbol()).collect::<String>()
}

#[test]
fn transcript_gutters_adapt_to_available_width() {
    assert_eq!(
        transcript_content_area(Rect::new(7, 3, 120, 12)),
        Rect::new(9, 3, 116, 12),
        "wide terminals get a modest two-column gutter",
    );
    assert_eq!(
        transcript_content_area(Rect::new(7, 3, 80, 12)),
        Rect::new(8, 3, 78, 12),
        "standard terminals use a smaller gutter",
    );
    assert_eq!(
        transcript_content_area(Rect::new(7, 3, 48, 12)),
        Rect::new(7, 3, 48, 12),
        "very narrow terminals keep the full width",
    );

    let area = Rect::new(0, 0, 120, 6);
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.push_line(InlineMessageKind::Agent, vec![segment("wide transcript")]);
    let mut buf = Buffer::empty(area);
    for x in [0, 1, 118, 119] {
        buf[(x, 0)].set_symbol("X");
    }

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    assert_eq!(session.transcript_area(), Some(Rect::new(2, 0, 116, 6)));
    assert_eq!(buf[(0, 0)].symbol(), " ", "left gutter must stay clear");
    assert_eq!(buf[(1, 0)].symbol(), " ", "left gutter must stay clear");
    assert_eq!(buf[(2, 0)].symbol(), "w", "message text starts inside the gutter");
    assert_eq!(buf[(118, 0)].symbol(), " ", "right gutter must stay clear");
    assert_eq!(buf[(119, 0)].symbol(), " ", "right gutter must stay clear");
}

#[test]
fn transcript_content_area_keeps_link_and_render_coordinates_aligned() {
    let area = Rect::new(10, 2, 80, 8);
    let content_area = transcript_content_area(area);
    let url = "https://example.com/docs";
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.push_line(InlineMessageKind::Agent, vec![segment(&format!("Open {url}"))]);
    let mut buf = Buffer::empty(area);

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    assert_eq!(session.transcript_area(), Some(content_area));
    let link_start = content_area.x + "Open ".len() as u16;
    assert_eq!(buf[(link_start, area.y)].symbol(), "h");
    assert!(
        session.update_transcript_file_link_hover(link_start, area.y),
        "the rendered URL cell should hit the matching transcript link target",
    );
    assert_eq!(row_text(&buf, area, area.y).chars().next(), Some(' '));
}

#[test]
fn very_narrow_transcript_keeps_wrapped_content_inside_the_viewport() {
    let area = Rect::new(0, 0, 40, 6);
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session
        .push_line(InlineMessageKind::Agent, vec![segment("alpha beta gamma delta epsilon zeta eta theta iota kappa")]);
    let mut buf = Buffer::empty(area);

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    assert_eq!(session.transcript_area(), Some(area));
    let rows: Vec<String> = (area.y..area.bottom())
        .map(|row| row_text(&buf, area, row).trim_end().to_string())
        .filter(|row| !row.is_empty())
        .collect();
    assert!(rows.len() >= 2, "narrow transcript should wrap into multiple rows: {rows:?}");
    assert!(rows.iter().all(|row| row.chars().count() <= usize::from(area.width)));
}

#[test]
fn scroll_metric_invalidation_does_not_request_transcript_clear() {
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.transcript_clear_required = false;

    session.invalidate_scroll_metrics();

    assert!(!session.transcript_clear_required);
}

#[test]
fn render_clears_stale_wrapped_rows_when_requested() {
    let area = Rect::new(0, 0, 14, 6);
    let inner = area;
    let mut buf = Buffer::empty(area);
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.push_line(InlineMessageKind::Agent, vec![segment("this line wraps across several rows")]);

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    let revision = session.next_revision();
    session.lines[0].segments = vec![segment("short")];
    session.lines[0].revision = revision;
    session.mark_line_dirty(0);
    session.invalidate_transcript_cache();
    for row in inner.y + 1..inner.bottom() {
        for x in inner.left()..inner.right() {
            buf[(x, row)].set_symbol("X");
        }
    }

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    assert!((inner.y + 1..inner.bottom()).all(|row| row_text(&buf, inner, row).trim().is_empty()));
}

#[test]
fn render_preserves_queue_overlay_lines() {
    let area = Rect::new(0, 0, 20, 6);
    let inner = area;
    let mut buf = Buffer::empty(area);
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.push_line(InlineMessageKind::Agent, vec![segment("alpha")]);
    session.push_queued_input("queued follow-up".to_string());

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    let has_queued = (inner.y..inner.bottom()).any(|row| row_text(&buf, inner, row).contains("queued"));
    assert!(has_queued, "queued overlay should be visible");
}

#[test]
fn render_queue_overlay_orders_items_fifo_oldest_on_top() {
    let area = Rect::new(0, 0, 30, 8);
    let inner = area;
    let mut buf = Buffer::empty(area);
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.push_line(InlineMessageKind::Agent, vec![segment("alpha")]);
    session.push_queued_input("first".to_string());
    session.push_queued_input("second".to_string());
    session.push_queued_input("third".to_string());

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    // The queue is strict FIFO, so the overlay shows the oldest message at
    // the top and the newest directly above the input field.
    let overlay_rows: Vec<String> = (inner.y..inner.bottom())
        .map(|row| row_text(&buf, inner, row))
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .collect();
    let first_row = overlay_rows.iter().position(|row| row.contains("first"));
    let second_row = overlay_rows.iter().position(|row| row.contains("second"));
    let third_row = overlay_rows.iter().position(|row| row.contains("third"));
    assert!(
        first_row.is_some() && second_row.is_some() && third_row.is_some(),
        "all three queued items must be visible in the overlay, got: {overlay_rows:?}"
    );
    assert!(
        first_row.unwrap() < second_row.unwrap() && second_row.unwrap() < third_row.unwrap(),
        "expected FIFO order first < second < third, got: {overlay_rows:?}"
    );
}

#[test]
fn render_queue_overlay_flattens_multiline_entries() {
    let area = Rect::new(0, 0, 40, 8);
    let inner = area;
    let mut buf = Buffer::empty(area);
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.push_line(InlineMessageKind::Agent, vec![segment("alpha")]);
    session.push_queued_input("line one\nline two".to_string());

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    let overlay_text: String = (inner.y..inner.bottom()).map(|row| row_text(&buf, inner, row)).collect();
    assert!(
        overlay_text.contains("line one") && overlay_text.contains("line two"),
        "both lines of the queued entry must be visible, got: {overlay_text:?}"
    );
    assert!(
        overlay_text.contains("⏎"),
        "newlines must be flattened into a visible separator, got: {overlay_text:?}"
    );
}

#[test]
fn render_clears_stale_queue_overlay_rows_when_queue_is_removed() {
    let area = Rect::new(0, 0, 20, 6);
    let inner = area;
    let mut buf = Buffer::empty(area);
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.push_line(InlineMessageKind::Agent, vec![segment("alpha")]);
    session.push_queued_input("queued follow-up".to_string());

    TranscriptWidget::new(&mut session).render(area, &mut buf);
    let has_queued_before = (inner.y..inner.bottom()).any(|row| row_text(&buf, inner, row).contains("queued"));
    assert!(has_queued_before, "queued should be visible before pop");

    let _ = session.pop_latest_queued_input();

    TranscriptWidget::new(&mut session).render(area, &mut buf);

    let has_queued_after = (inner.y..inner.bottom()).any(|row| row_text(&buf, inner, row).contains("queued"));
    assert!(!has_queued_after, "queued should be cleared after pop");
}

#[test]
fn resize_larger_keeps_existing_transcript_lines_visible() {
    let small_area = Rect::new(0, 0, 20, 4);
    let large_area = Rect::new(0, 0, 20, 10);
    let small_inner = small_area;
    let large_inner = large_area;
    let mut small_buf = Buffer::empty(small_area);
    let mut large_buf = Buffer::empty(large_area);
    let mut session = Session::new(InlineTheme::default(), None, 12);

    for index in 0..6 {
        session.push_line(InlineMessageKind::Agent, vec![segment(&format!("line {index}"))]);
    }

    TranscriptWidget::new(&mut session).render(small_area, &mut small_buf);
    let small_rendered: Vec<String> = (small_inner.y..small_inner.bottom())
        .map(|row| row_text(&small_buf, small_inner, row).trim().to_string())
        .filter(|row| !row.is_empty())
        .collect();
    TranscriptWidget::new(&mut session).render(large_area, &mut large_buf);

    let rendered: Vec<String> = (large_inner.y..large_inner.bottom())
        .map(|row| row_text(&large_buf, large_inner, row).trim().to_string())
        .filter(|row| !row.is_empty())
        .collect();

    assert!(rendered.len() > small_rendered.len());
    assert!(rendered.iter().any(|row| row == "line 1"));
    assert!(rendered.iter().any(|row| row == "line 5"));
}

#[test]
fn width_resize_keeps_transcript_visible() {
    let wide_area = Rect::new(0, 0, 28, 8);
    let narrow_area = Rect::new(0, 0, 16, 8);
    let narrow_inner = narrow_area;
    let mut wide_buf = Buffer::empty(wide_area);
    let mut narrow_buf = Buffer::empty(narrow_area);
    let mut session = Session::new(InlineTheme::default(), None, 12);

    for index in 0..4 {
        session.push_line(InlineMessageKind::Agent, vec![segment(&format!("line {index}"))]);
    }

    TranscriptWidget::new(&mut session).render(wide_area, &mut wide_buf);
    TranscriptWidget::new(&mut session).render(narrow_area, &mut narrow_buf);

    let rendered: Vec<String> = (narrow_inner.y..narrow_inner.bottom())
        .map(|row| row_text(&narrow_buf, narrow_inner, row).trim().to_string())
        .filter(|row| !row.is_empty())
        .collect();

    assert!(!rendered.is_empty());
    assert!(rendered.iter().any(|row| row == "line 1"));
    assert!(rendered.iter().any(|row| row == "line 3"));
}

fn shimmer_session_with_status(status: &str) -> Session {
    let mut session = Session::new(InlineTheme::default(), None, 12);
    session.input_status_left = Some(status.to_string());
    session
}

fn shimmer_line_text(line: &Line) -> String {
    line.spans.iter().map(|span| span.content.as_ref()).collect()
}

#[test]
fn indicator_shimmer_preserves_text_and_restyles_active_row() {
    use ratatui::text::Line as RatLine;
    let session = shimmer_session_with_status("Running tool: edit_file");
    let original = RatLine::from("❋ Editing vtcode.toml...");
    let mut lines = vec![original.clone()];
    apply_active_file_operation_spinner(&session, &mut lines);

    assert_eq!(shimmer_line_text(&lines[0]), "❋ Editing vtcode.toml...");
    assert_ne!(lines[0].spans, original.spans, "active row must shimmer");
}

#[test]
fn indicator_shimmer_sweep_moves_with_phase() {
    use ratatui::text::Line as RatLine;
    let mut session = shimmer_session_with_status("Drafting plan... (42 chars)");
    // The sweep head starts off-text (10 chars of padding), so advance
    // until it has travelled into the line. Bounded: ~12 ticks minimum.
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        session.handle_tick();
        if session.shimmer_state.phase() >= 0.2 {
            break;
        }
    }
    assert!(
        session.shimmer_state.phase() >= 0.2,
        "phase must advance while drafting, got {}",
        session.shimmer_state.phase()
    );

    let mut advanced = vec![RatLine::from("❋ Drafting plan — researching codebase...")];
    apply_active_file_operation_spinner(&session, &mut advanced);

    let fresh = shimmer_session_with_status("Drafting plan... (42 chars)");
    let mut at_zero = vec![RatLine::from("❋ Drafting plan — researching codebase...")];
    apply_active_file_operation_spinner(&fresh, &mut at_zero);

    assert_eq!(shimmer_line_text(&advanced[0]), "❋ Drafting plan — researching codebase...");
    assert_ne!(advanced[0].spans, at_zero[0].spans, "sweep position must follow the shared shimmer phase");
}

#[test]
fn indicator_shimmer_animates_only_the_newest_row() {
    use ratatui::text::Line as RatLine;
    let session = shimmer_session_with_status("Validating plan...");
    let first = RatLine::from("❋ Drafting plan — researching codebase...");
    let second = RatLine::from("❋ Validating plan...");
    let mut lines = vec![first.clone(), second.clone()];
    apply_active_file_operation_spinner(&session, &mut lines);

    assert_eq!(lines[0].spans, first.spans, "older row must stay static");
    assert_ne!(lines[1].spans, second.spans, "newest row must shimmer");
}

#[test]
fn indicator_shimmer_accepts_verb_callouts() {
    use ratatui::text::Line as RatLine;
    // File verbs shimmer like their raw-name twins; `Ran` never does.
    for status in ["Running Read main.rs", "Running Edited main.rs"] {
        let session = shimmer_session_with_status(status);
        let original = RatLine::from("❋ Editing vtcode.toml...");
        let mut lines = vec![original.clone()];
        apply_active_file_operation_spinner(&session, &mut lines);
        assert_ne!(lines[0].spans, original.spans, "file verb must shimmer for {status:?}");
    }
    let session = shimmer_session_with_status("Running Ran cargo check");
    let original = RatLine::from("❋ Editing vtcode.toml...");
    let mut lines = vec![original.clone()];
    apply_active_file_operation_spinner(&session, &mut lines);
    assert_eq!(lines[0].spans, original.spans, "runs must not shimmer the row");
}

#[test]
fn indicator_shimmer_stays_static_without_live_status() {
    use ratatui::text::Line as RatLine;
    for status in ["Running tool: code_search", "main*", "Ready"] {
        let session = shimmer_session_with_status(status);
        let original = RatLine::from("❋ Drafting plan — researching codebase...");
        let mut lines = vec![original.clone()];
        apply_active_file_operation_spinner(&session, &mut lines);
        assert_eq!(lines[0].spans, original.spans, "stale row must not shimmer for {status:?}");
    }

    let mut session = shimmer_session_with_status("Drafting plan... (42 chars)");
    session.appearance.reduce_motion_mode = true;
    let original = RatLine::from("❋ Drafting plan — researching codebase...");
    let mut lines = vec![original.clone()];
    apply_active_file_operation_spinner(&session, &mut lines);
    assert_eq!(lines[0].spans, original.spans, "reduced motion must keep the row static");
}
