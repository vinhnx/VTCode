use super::*;
use crate::tui::core::InlineTheme;
use unicode_width::UnicodeWidthStr;

fn span(text: &str, bg: Option<Color>) -> Span<'static> {
    let mut style = Style::default();
    if let Some(bg) = bg {
        style = style.bg(bg);
    }
    Span::styled(text.to_owned(), style)
}

fn fg_span(text: &str, fg: Color) -> Span<'static> {
    Span::styled(text.to_owned(), Style::default().fg(fg))
}

#[test]
fn diff_row_bg_detects_body_and_headers() {
    let add_bg = Some(Color::Rgb(20, 58, 45));
    assert_eq!(diff_row_bg(&[span("+ 12 │ + new", add_bg)]), add_bg);
    assert_eq!(diff_row_bg(&[span("- 10 │ - old", add_bg)]), add_bg);
    assert_eq!(diff_row_bg(&[span(" 11 │ ctx", add_bg)]), add_bg);
    assert_eq!(diff_row_bg(&[span("--- a/README.md", add_bg)]), add_bg);
    assert_eq!(diff_row_bg(&[span("+++ b/README.md", add_bg)]), add_bg);
    assert_eq!(diff_row_bg(&[span("@@ -100 +100 @@", add_bg)]), add_bg);
}

#[test]
fn diff_row_bg_ignores_unstyled_or_non_diff_text() {
    assert_eq!(diff_row_bg(&[span("hello world", None)]), None);
    assert_eq!(diff_row_bg(&[span("bolt normal output", Some(Color::Black))]), None);
}

#[test]
fn diff_row_bg_ignores_side_by_side_divider_tint() {
    let left_bg = Some(Color::Rgb(70, 38, 42));
    let right_bg = Some(Color::Rgb(20, 58, 45));
    let spans = vec![
        span("- 10 │ old", left_bg),
        Span::raw("│"),
        span("+ 10 │ new", right_bg),
    ];

    assert_eq!(diff_row_bg(&spans), None);
    assert_eq!(
        diff_row_bg(&[
            span("- 10 │ old", left_bg),
            Span::styled("│", Style::default().bg(Color::Reset)),
        ]),
        None
    );
}

#[test]
fn is_diff_row_detects_foreground_only_headers_and_bodies() {
    assert!(is_diff_row(&[fg_span("--- a/README.md", Color::LightRed)]));
    assert!(is_diff_row(&[fg_span("+++ b/README.md", Color::LightGreen)]));
    assert!(is_diff_row(&[fg_span("@@ -100 +100 @@", Color::Cyan)]));
    assert!(is_diff_row(&[fg_span("+ new line", Color::LightGreen)]));
    assert!(is_diff_row(&[fg_span("- old line", Color::Rgb(255, 180, 180))]));
    assert!(is_diff_row(&[fg_span("+ light insertion", Color::Rgb(0, 92, 43))]));
    assert!(is_diff_row(&[fg_span("- light deletion", Color::Rgb(140, 20, 25))]));
    assert!(!is_diff_row(&[fg_span("- bullet item", Color::Gray)]));
    assert!(!is_diff_row(&[span("plain tool output", None)]));
}

#[test]
fn pad_diff_row_extends_tint_to_full_width() {
    let bg = Some(Color::Rgb(20, 58, 45));
    let mut line = Line::from(vec![span("+ 1 │ hi", bg), span("", bg)]);
    pad_diff_row_to_width(&mut line, 20);
    let width: usize = line.spans.iter().map(Span::width).sum();
    assert_eq!(width, 20);
    assert_eq!(line.spans.last().and_then(|s| s.style.bg), bg);
}

#[test]
fn pad_diff_row_leaves_non_diff_lines_alone() {
    let mut line = Line::from(vec![span("plain tool output", None)]);
    pad_diff_row_to_width(&mut line, 40);
    assert_eq!(line.spans.len(), 1);
    assert_eq!(UnicodeWidthStr::width(line.spans[0].content.as_ref()), "plain tool output".len());
}

#[test]
fn wrapped_diff_continuations_keep_the_source_row_tint() {
    let session = Session::new(InlineTheme::default(), None, 20);
    let row_bg = Color::Rgb(20, 58, 45);
    let content = vec![Span::styled(
        "+fn main() { this line is long enough to wrap without a space after the marker",
        Style::default().bg(row_bg),
    )];

    let wrapped = session.wrap_block_lines_no_right_border("", "", content, 20, Style::default());

    assert!(wrapped.len() > 1);
    for line in wrapped {
        assert!(line.spans.iter().any(|span| span.style.bg == Some(row_bg)));
        assert_eq!(line.spans.iter().map(Span::width).sum::<usize>(), 20);
    }
}

fn wrap_detail(content: Vec<Span<'static>>, width: usize) -> Vec<Line<'static>> {
    Session::new(InlineTheme::default(), None, 20).wrap_block_lines_no_right_border(
        ui::INLINE_TOOL_DETAIL_GUTTER,
        ui::INLINE_TOOL_DETAIL_CONTINUATION,
        content,
        width,
        Style::default(),
    )
}

fn row_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|span| span.content.as_ref()).collect()
}

fn without_whitespace(text: &str) -> String {
    text.chars().filter(|character| !character.is_whitespace()).collect()
}

#[test]
fn wrapped_diff_rows_fit_the_width_and_hang_under_the_source_text() {
    let body = "If the crate is published before the tag lands, see https://example.com/a/b and stop there.";
    for marker in ["+", "-", " "] {
        let bg = (marker != " ").then_some(Color::Rgb(20, 58, 45));
        let style = bg.map_or_else(Style::default, |bg| Style::default().bg(bg));
        for width in [24, 31, 40, 57] {
            let content = vec![
                Span::styled(marker.to_owned(), style),
                Span::styled(" 12 │ ".to_owned(), style),
                Span::styled(body.to_owned(), style),
            ];
            let wrapped = wrap_detail(content, width);
            let rows: Vec<String> = wrapped.iter().map(row_text).collect();

            assert!(rows.len() > 1, "marker {marker:?} width {width}: {rows:?}");
            assert!(rows[0].starts_with(&format!("{marker} 12 │ If")), "{rows:?}");
            let mut joined = without_whitespace(&rows[0]);
            for row in &rows[1..] {
                assert!(row.starts_with("       "), "continuation must hang past the gutter: {rows:?}");
                assert!(!row[7..].starts_with(' '), "continuation must align with the source: {rows:?}");
                joined.push_str(&without_whitespace(row));
            }
            assert_eq!(joined, without_whitespace(&format!("{marker}12│{body}")));
            for (row, line) in rows.iter().zip(&wrapped) {
                let row_width = text_utils::display_width(row);
                assert!(row_width <= width, "width {width} overflowed to {row_width}: {row:?}");
                if bg.is_some() {
                    assert_eq!(row_width, width, "tint must reach the edge: {row:?}");
                    assert!(line.spans.iter().all(|span| span.style.bg == bg), "unpainted cell: {row:?}");
                }
            }
        }
    }
}

#[test]
fn wrapped_marker_only_diff_rows_do_not_lose_source_text() {
    let style = Style::default().bg(Color::Rgb(70, 38, 42));
    for width in [9, 20, 33] {
        let source = "-alpha beta gamma delta epsilon zeta eta theta iota";
        let rows: Vec<String> = wrap_detail(vec![Span::styled(source, style)], width)
            .iter()
            .map(row_text)
            .collect();
        assert!(rows.iter().all(|row| text_utils::display_width(row) == width), "width {width}: {rows:?}");
        assert_eq!(without_whitespace(&rows.concat()), without_whitespace(source));
    }
}

#[test]
fn side_by_side_rows_that_fit_are_not_wrapped() {
    let tint = Style::default().bg(Color::Rgb(20, 58, 45));
    // One row ends in padding after a path-like token, one in source text.
    for source in ["let a = 1; // note   ", "let abcdefgh = 12345;"] {
        // The old side is empty, so the first glyph is the divider.
        let content = vec![
            Span::raw(" ".repeat(44)),
            Span::raw("│"),
            Span::styled("+", tint),
            Span::styled("    2│", tint),
            Span::styled(source, tint),
        ];
        let width = content.iter().map(Span::width).sum::<usize>();
        for slack in 0..6 {
            let rows: Vec<String> = wrap_detail(content.clone(), width + slack).iter().map(row_text).collect();
            assert_eq!(rows.len(), 1, "slack {slack}: {rows:?}");
            assert!(rows[0].contains(source.trim_end()), "{rows:?}");
        }
        assert!(wrap_detail(content, width - 8).len() > 1, "a row wider than the view still wraps");
    }
}
