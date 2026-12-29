use super::{
    build_inline_diff_line, build_side_pane_line, control_lines, effective_diff_layout, header_action_label,
    pad_line_to_width, remaining_inline_rows_for_test, should_show_inline_gutter, side_by_side_display_lines,
    styled_content_spans,
};
use crate::tui::core_tui::app::types::{DiffPreviewMode, DiffPreviewState};
use crate::tui::ui::syntax_highlight::DiffScopeBackgroundRgbs;
use crate::tui::utils::diff_styles::{
    DiffColorLevel, DiffLineType, DiffTheme, diff_render_style_context_for, style_line_bg, style_sign, style_word_bg,
};
use crate::tui::utils::diff_syntax::readable_diff_fg;
use ratatui::text::{Line, Span};
use vtcode_commons::ui_protocol::DiffPreviewMode as DiffLayoutMode;
use vtcode_diff::{DiffDisplayKind, DiffDisplayLine, DiffLayout, DiffRowKind, LayoutOptions, layout_display_lines};

#[test]
fn conflict_controls_show_proceed_reload_abort_copy() {
    let preview = DiffPreviewState::new_with_mode(
        "src/main.rs".to_string(),
        "before".to_string(),
        "after".to_string(),
        Vec::new(),
        DiffPreviewMode::FileConflict,
    );

    let lines = control_lines(&preview);
    let first_line: String = lines[0].spans.iter().map(|span| span.content.clone().into_owned()).collect();

    assert!(first_line.contains("Proceed"));
    assert!(first_line.contains("Reload"));
    assert!(first_line.contains("Abort"));
}

#[test]
fn remaining_inline_rows_reports_hidden_wrapped_content() {
    let before = (0..40).map(|index| format!("old-{index}\n")).collect::<String>();
    let after = (0..40).map(|index| format!("new-{index}\n")).collect::<String>();
    let preview = DiffPreviewState::new_with_mode(
        "src/main.rs".to_string(),
        before,
        after,
        Vec::new(),
        DiffPreviewMode::ReadonlyReview,
    );
    let content = ratatui::layout::Rect::new(0, 0, 80, 8);

    assert!(remaining_inline_rows_for_test(&preview, content) > 0);
}

#[test]
fn readonly_review_controls_show_back_navigation() {
    let preview = DiffPreviewState::new_with_mode(
        "src/main.rs".to_string(),
        "before".to_string(),
        "after".to_string(),
        Vec::new(),
        DiffPreviewMode::ReadonlyReview,
    );

    let lines = control_lines(&preview);
    let first_line: String = lines[0].spans.iter().map(|span| span.content.clone().into_owned()).collect();

    assert!(first_line.contains("Back"));
    assert!(!first_line.contains("Proceed"));
    assert!(!first_line.contains("Reload"));
}

#[test]
fn conflict_header_uses_conflict_label() {
    assert_eq!(header_action_label(DiffPreviewMode::FileConflict), "← Conflict ");
    assert_eq!(header_action_label(DiffPreviewMode::EditApproval), "← Edit ");
    assert_eq!(header_action_label(DiffPreviewMode::ReadonlyReview), "← Review ");
}

#[test]
fn side_by_side_scroll_keeps_replacement_rows_paired() {
    let mut preview = DiffPreviewState::new_with_mode(
        "src/main.rs".to_string(),
        "old-1\nold-2\n".to_string(),
        "new-1\nnew-2\n".to_string(),
        Vec::new(),
        DiffPreviewMode::ReadonlyReview,
    );
    preview.scroll_by(3);

    let rows = layout_display_lines(
        side_by_side_display_lines(&preview),
        LayoutOptions {
            layout: DiffLayout::SideBySide,
            ..LayoutOptions::default()
        },
    );
    assert_eq!(rows[0].kind, DiffRowKind::Addition);
    assert_eq!(rows[0].left.as_ref().map(|cell| cell.marker), Some('-'));
    assert_eq!(rows[0].right.as_ref().map(|cell| cell.marker), Some('+'));
}

#[test]
fn syntax_segments_keep_foregrounds_and_add_intraline_emphasis() {
    let syntax = vec![
        (
            anstyle::Style::new().fg_color(Some(anstyle::Color::Ansi(anstyle::AnsiColor::Blue))),
            "let ".to_owned(),
        ),
        (
            anstyle::Style::new().fg_color(Some(anstyle::Color::Ansi(anstyle::AnsiColor::Yellow))),
            "value".to_owned(),
        ),
    ];
    let fallback = ratatui::style::Style::default().fg(ratatui::style::Color::LightGreen);
    let row_bg = Some(ratatui::style::Color::Rgb(20, 58, 45));
    let word_bg = Some(ratatui::style::Color::Rgb(36, 100, 70));
    let spans = styled_content_spans("let value", &[(4, 9)], Some(&syntax), 0, fallback, row_bg, word_bg);

    assert_eq!(spans.iter().map(|span| span.content.as_ref()).collect::<String>(), "let value");
    assert_eq!(spans[0].style.fg, Some(ratatui::style::Color::Blue));
    assert_eq!(spans[1].style.fg, Some(ratatui::style::Color::Yellow));
    assert!(spans[1].style.add_modifier.contains(ratatui::style::Modifier::BOLD));
    assert!(spans[1].style.add_modifier.contains(ratatui::style::Modifier::UNDERLINED));
    assert_eq!(spans[0].style.bg, row_bg);
    assert_eq!(spans[1].style.bg, word_bg);
}

#[test]
fn diff_rows_tint_gutter_words_padding_and_wrapped_continuations() {
    let context =
        diff_render_style_context_for(DiffTheme::Dark, DiffColorLevel::TrueColor, DiffScopeBackgroundRgbs::default());
    let mut added = DiffDisplayLine::body(DiffDisplayKind::Addition, None, Some(7), "changed tail".to_owned());
    added.changed = vec![(0, 7)];

    let line = build_side_pane_line(&added, None, 0, context, 24);
    let row_bg = style_line_bg(DiffLineType::Insert, context).bg;
    let word_bg = style_word_bg(DiffLineType::Insert, context).bg;
    assert_eq!(line.spans.first().and_then(|span| span.style.bg), row_bg);
    assert!(line.spans.iter().any(|span| span.style.bg == word_bg));
    assert_eq!(line.spans.last().and_then(|span| span.style.bg), row_bg);

    let continuation = build_side_pane_line(&added, None, 7, context, 24);
    assert_eq!(continuation.spans.last().and_then(|span| span.style.bg), row_bg);

    let context_line = DiffDisplayLine::body(DiffDisplayKind::Context, Some(7), Some(7), "same".to_owned());
    let context_rendered = build_side_pane_line(&context_line, None, 0, context, 24);
    assert!(context_rendered.spans.iter().all(|span| span.style.bg.is_none()));
}

#[test]
fn padding_preserves_base_tint_and_empty_panes_are_unstyled() {
    let base = ratatui::style::Style::default().bg(ratatui::style::Color::Rgb(20, 58, 45));
    let word = ratatui::style::Style::default().bg(ratatui::style::Color::Rgb(36, 100, 70));
    let line = Line::from(vec![Span::styled("base", base), Span::styled("word", word)]);
    let padded = pad_line_to_width(line, 16, base);
    assert_eq!(padded.spans.last().and_then(|span| span.style.bg), base.bg);
    assert_eq!(padded.spans[1].style.bg, word.bg);
    assert!(Line::default().spans.is_empty(), "missing side-by-side cells must stay terminal-default");
}

#[test]
fn inline_diff_gutter_hides_only_when_source_room_is_tight() {
    let context =
        diff_render_style_context_for(DiffTheme::Dark, DiffColorLevel::TrueColor, DiffScopeBackgroundRgbs::default());
    let added = DiffDisplayLine::body(DiffDisplayKind::Addition, None, Some(7), "changed".to_owned());

    let compact = build_inline_diff_line(&added, None, 0, context, 28, 5, false);
    let compact_text: String = compact.spans.iter().map(|span| span.content.as_ref()).collect();
    assert!(!compact_text.contains('+'));
    assert!(!compact_text.contains('│'));
    assert!(!compact_text.contains('7'));
    assert!(compact.spans.iter().any(|span| span.style.fg.is_some()));
    assert_eq!(compact.spans.iter().map(Span::width).sum::<usize>(), 28);

    let full = build_inline_diff_line(&added, None, 0, context, 29, 5, true);
    let full_text: String = full.spans.iter().map(|span| span.content.as_ref()).collect();
    assert!(full_text.starts_with('+'));
    assert!(full_text.contains('│'));
    assert!(full_text.contains('7'));
}

#[test]
fn ansi16_inline_diff_keeps_the_gutter_when_source_room_is_tight() {
    let context =
        diff_render_style_context_for(DiffTheme::Dark, DiffColorLevel::Ansi16, DiffScopeBackgroundRgbs::default());
    assert!(should_show_inline_gutter(context, 28, 5));

    let added = DiffDisplayLine::body(DiffDisplayKind::Addition, None, Some(7), "changed".to_owned());
    let line = build_inline_diff_line(&added, None, 0, context, 28, 5, true);
    let text: String = line.spans.iter().map(|span| span.content.as_ref()).collect();
    assert!(text.starts_with('+'));
    assert!(text.contains('│'));
}

#[test]
fn configured_side_by_side_resolves_back_after_resize() {
    assert_eq!(effective_diff_layout(DiffLayoutMode::SideBySide, 59), DiffLayoutMode::Inline);
    assert_eq!(effective_diff_layout(DiffLayoutMode::SideBySide, 60), DiffLayoutMode::SideBySide);
    assert_eq!(effective_diff_layout(DiffLayoutMode::Inline, 120), DiffLayoutMode::Inline);
}

#[test]
fn preview_caches_syntax_for_unchanged_and_added_lines() {
    let preview = DiffPreviewState::new_with_mode(
        "src/main.rs".to_owned(),
        "fn main() {\n    let old = 1;\n}\n".to_owned(),
        "fn main() {\n    let new = 2;\n}\n".to_owned(),
        Vec::new(),
        DiffPreviewMode::ReadonlyReview,
    );
    let cached: Vec<bool> = (0..preview.display_lines.len())
        .map(|index| preview.syntax_segments(index).is_some())
        .collect();

    // Hunk header, `fn main() {`, `-old`, `+new`, `}`.
    assert_eq!(cached, [false, true, false, true, true]);
}

#[test]
fn added_rows_keep_syntax_and_deleted_rows_are_neutral() {
    let syntax_fg = anstyle::Color::Rgb(anstyle::RgbColor(1, 2, 3));
    let syntax = [(anstyle::Style::new().fg_color(Some(syntax_fg)), "let value = 2;".to_owned())];
    for theme in [DiffTheme::Light, DiffTheme::Dark] {
        let context =
            diff_render_style_context_for(theme, DiffColorLevel::TrueColor, DiffScopeBackgroundRgbs::default());
        for (kind, line_type) in [
            (DiffDisplayKind::Addition, DiffLineType::Insert),
            (DiffDisplayKind::Deletion, DiffLineType::Delete),
        ] {
            let mut line = DiffDisplayLine::body(kind, Some(7), Some(7), "let value = 2;".to_owned());
            line.changed = vec![(4, 9)];
            let marker_fg = style_sign(line_type, context).fg;
            assert!(marker_fg.is_some());
            for rendered in [
                build_inline_diff_line(&line, Some(&syntax), 0, context, 40, 3, true),
                build_side_pane_line(&line, Some(&syntax), 0, context, 40),
            ] {
                let body: Vec<_> = rendered.spans[3..]
                    .iter()
                    .filter(|span| !span.content.trim().is_empty())
                    .collect();
                assert_eq!(body.len(), 3, "the changed word keeps its own chip: {body:?}");
                assert!(body.iter().all(|span| span.style.fg != marker_fg), "{theme:?} {kind:?}: {body:?}");
                let syntax_applied = body.iter().any(|span| {
                    let background = context_background(span);
                    span.style.fg == Some(ratatui_fg(readable_diff_fg(syntax_fg, background)))
                });
                assert_eq!(syntax_applied, kind == DiffDisplayKind::Addition, "{theme:?} {kind:?}: {body:?}");
            }
        }

        let line = DiffDisplayLine::body(DiffDisplayKind::Context, Some(7), Some(7), "let value = 2;".to_owned());
        for rendered in [
            build_inline_diff_line(&line, Some(&syntax), 0, context, 40, 3, true),
            build_side_pane_line(&line, Some(&syntax), 0, context, 40),
        ] {
            let surface = crate::theme::active_styles().background;
            assert_eq!(rendered.spans[3].style.fg, Some(ratatui_fg(readable_diff_fg(syntax_fg, surface))));
        }
    }
}

fn context_background(span: &Span<'_>) -> anstyle::Color {
    match span.style.bg {
        Some(ratatui::style::Color::Rgb(red, green, blue)) => anstyle::Color::Rgb(anstyle::RgbColor(red, green, blue)),
        other => panic!("true color row tint expected, got {other:?}"),
    }
}

fn ratatui_fg(color: anstyle::Color) -> ratatui::style::Color {
    match color {
        anstyle::Color::Rgb(anstyle::RgbColor(red, green, blue)) => ratatui::style::Color::Rgb(red, green, blue),
        other => panic!("true color text expected, got {other:?}"),
    }
}

/// Foreground of the first painted cell of `needle`, or `None` when absent.
fn painted_foreground(buffer: &ratatui::buffer::Buffer, needle: &str) -> Option<ratatui::style::Color> {
    let area = *buffer.area();
    (area.top()..area.bottom()).find_map(|y| {
        let row: Vec<&str> = (area.left()..area.right()).map(|x| buffer[(x, y)].symbol()).collect();
        let column = row.concat().find(needle)?;
        let cell = row
            .iter()
            .scan(0usize, |end, symbol| {
                *end += symbol.len();
                Some(*end)
            })
            .position(|end| end > column)?;
        Some(buffer[(area.left() + cell as u16, y)].fg)
    })
}

#[test]
fn context_lines_with_equal_numbers_in_two_files_keep_their_own_syntax() {
    let single = "diff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1,2 +1,2 @@\n let second = 2;\n-x\n+y\n";
    let both = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n // a comment line\n-x\n+y\n{single}"
    );
    for layout in [DiffLayoutMode::Inline, DiffLayoutMode::SideBySide] {
        let paint = |unified: &str| {
            let preview = DiffPreviewState::from_unified("a.rs".to_owned(), unified, DiffPreviewMode::ReadonlyReview);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).expect("test terminal");
            terminal
                .draw(|frame| match layout {
                    DiffLayoutMode::Inline => {
                        super::render_diff_content(frame, frame.area(), &preview);
                    }
                    DiffLayoutMode::SideBySide => {
                        super::render_diff_content_side_by_side(frame, frame.area(), &preview);
                    }
                })
                .expect("draw");
            terminal.backend().buffer().clone()
        };
        let alone = painted_foreground(&paint(single), "let second");
        let comment = painted_foreground(&paint(&both), "// a comment");
        assert!(alone.is_some());
        assert_ne!(alone, comment, "{layout:?}: a keyword and a comment need distinct colors for this test");
        assert_eq!(painted_foreground(&paint(&both), "let second"), alone, "{layout:?}");
        assert_eq!(
            painted_foreground(&paint(&both), "// a comment"),
            comment,
            "{layout:?}: the first file keeps its own colors"
        );
    }
}

#[test]
#[serial_test::serial(theme_runtime)]
fn header_and_controls_follow_the_painted_theme() {
    use crate::theme::{active_theme_id, set_active_theme};
    use crate::tui::utils::diff_styles::{style_file_header_new, style_file_header_old, style_hunk_header};

    let original = active_theme_id();
    for theme in ["noir", "vitesse-light"] {
        set_active_theme(theme).expect("built-in theme");
        let context = super::current_diff_render_style_context();
        let preview =
            DiffPreviewState::from_unified("a.rs".to_owned(), "@@ -1 +1 @@\n-x\n+y\n", DiffPreviewMode::EditApproval);
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 6)).expect("test terminal");
        terminal
            .draw(|frame| super::render_file_header(frame, frame.area(), &preview, DiffLayoutMode::Inline))
            .expect("draw");
        let header = terminal.backend().buffer().clone();
        assert_eq!(painted_foreground(&header, "a.rs"), style_hunk_header(context).fg, "{theme}");
        assert_eq!(painted_foreground(&header, "+1"), style_file_header_new(context).fg, "{theme}");
        assert_eq!(painted_foreground(&header, "-1"), style_file_header_old(context).fg, "{theme}");

        let controls = control_lines(&preview);
        let key = |name: &str| {
            let spans = controls.iter().flat_map(|line| &line.spans);
            spans
                .into_iter()
                .find(|span| span.content == name)
                .and_then(|span| span.style.fg)
        };
        assert_eq!(key("Enter"), style_file_header_new(context).fg, "{theme}");
        assert_eq!(key("Esc"), style_file_header_old(context).fg, "{theme}");
        assert_eq!(key("Tab"), style_hunk_header(context).fg, "{theme}");
    }
    set_active_theme(&original).expect("restore the previously active theme");
}
