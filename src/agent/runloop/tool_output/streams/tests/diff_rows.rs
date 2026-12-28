use super::*;

#[test]
fn word_chips_apply_stronger_bg_on_changed_spans() {
    let content = "let a = 1;";
    let word_bg = Some(anstyle::Color::Rgb(anstyle::RgbColor(36, 100, 70)));
    let style = anstyle::Style::new()
        .fg_color(Some(anstyle::Color::Rgb(anstyle::RgbColor(85, 255, 85))))
        .bg_color(Some(anstyle::Color::Rgb(anstyle::RgbColor(20, 58, 45))));
    let rendered = highlight_diff_content(content, style, &[(8, 9)], word_bg).expect("rendered");
    assert!(rendered.contains("48;2;36;100;70"));
    assert!(rendered.contains("48;2;20;58;45"));
    // The row, the chip, and the tail all share one foreground.
    assert_eq!(rendered.matches("38;2;").count(), 3, "{rendered:?}");
    assert_eq!(rendered.matches("38;2;85;255;85").count(), 3, "{rendered:?}");
}
#[test]
fn inline_diff_uses_shared_accessible_marker_gutter_and_two_level_palette() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let mut line = test_diff_line(DiffDisplayKind::Addition, None, Some(7), "let value = 2;");
    line.changed = vec![(4, 9)];
    let mut buffer = String::new();
    let rendered = format_diff_line_with_gutter(
        &line,
        git.add,
        3,
        git.add_word.and_then(|style| style.get_bg_color()),
        &git,
        &mut buffer,
    )
    .to_owned();

    assert!(rendered.contains("48;2;20;58;45"), "row tint missing: {rendered:?}");
    assert!(rendered.contains("48;2;36;100;70"), "word tint missing: {rendered:?}");
    assert!(rendered.contains("38;2;85;255;85"), "accessible addition marker missing: {rendered:?}");
    assert!(rendered.contains("38;2;165;175;170"), "accessible gutter missing: {rendered:?}");
}
#[test]
fn inline_diff_row_tint_reaches_the_requested_width() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let line = test_diff_line(DiffDisplayKind::Addition, None, Some(7), "let value = 2;");
    let mut buffer = String::new();
    let rendered = format_diff_line_with_gutter_to_width(
        &line,
        git.add,
        3,
        git.add_word.and_then(|style| style.get_bg_color()),
        &git,
        Some(48),
        true,
        false,
        &mut buffer,
    );
    let stripped = strip_ansi_codes(rendered);

    assert_eq!(vtcode_commons::preview::display_width(&stripped), 48);
    assert!(rendered.contains("48;2;20;58;45"), "row tint missing: {rendered:?}");
    assert!(rendered.ends_with("\x1b[0m"), "padded row must reset cleanly: {rendered:?}");
}
#[test]
fn compact_diff_row_drops_the_visible_gutter_but_keeps_semantic_styling() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let mut line = test_diff_line(DiffDisplayKind::Addition, None, Some(7), "changed");
    line.changed = vec![(0, line.text.len())];
    let mut buffer = String::new();
    let rendered = format_diff_line_with_gutter_to_width(
        &line,
        git.add,
        5,
        git.add_word.and_then(|style| style.get_bg_color()),
        &git,
        Some(28),
        false,
        false,
        &mut buffer,
    );
    let stripped = strip_ansi_codes(rendered);

    assert_eq!(vtcode_commons::preview::display_width(&stripped), 28);
    assert!(stripped.starts_with(' '));
    assert!(!stripped.contains('+'));
    assert!(!stripped.contains('│'));
    assert!(!stripped.contains('7'));
    assert!(rendered.contains("48;2;20;58;45"), "compact row tint missing: {rendered:?}");
    assert!(rendered.contains("38;2;85;255;85"), "compact semantic foreground missing: {rendered:?}");
    assert!(rendered.contains("48;2;36;100;70"), "compact word tint missing: {rendered:?}");
}
#[test]
fn compact_diff_row_truncates_before_applying_color() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let line = test_diff_line(DiffDisplayKind::Addition, None, Some(7), &"changed ".repeat(20));
    let mut buffer = String::new();
    let rendered = format_diff_line_with_gutter_to_width(
        &line,
        git.add,
        5,
        git.add_word.and_then(|style| style.get_bg_color()),
        &git,
        Some(28),
        false,
        false,
        &mut buffer,
    );
    let stripped = strip_ansi_codes(rendered);

    assert_eq!(vtcode_commons::preview::display_width(&stripped), 28);
    assert!(rendered.contains("48;2;20;58;45"), "truncated row tint missing: {rendered:?}");
    assert!(rendered.contains("38;2;85;255;85"), "compact semantic foreground missing: {rendered:?}");
}
#[test]
fn compact_context_content_is_not_reclassified_as_a_deletion() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let ls = LsStyles::from_env();
    let line = test_diff_line(DiffDisplayKind::Context, Some(4), Some(4), "- bullet item");

    assert_eq!(
        select_render_line_style(&line, " - bullet item", Some("run_pty_cmd"), &git, &ls),
        None,
        "compact context rows must keep source-leading markers as content"
    );
}
#[test]
fn foreground_only_diff_rows_keep_their_visible_gutter_when_narrow() {
    assert!(should_show_diff_gutter(true, false, Some(1), 5));
    assert!(!should_show_diff_gutter(true, true, Some(28), 5));
    assert!(should_show_diff_gutter(true, true, Some(29), 5));
}
#[test]
fn narrow_inline_diff_rows_emit_full_logical_bodies_for_reflow() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
    renderer.set_diff_preview_mode(vtcode_commons::ui_protocol::DiffPreviewMode::Inline);
    renderer.set_table_max_width(Some(28));
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let marker = "old ".repeat(30);
    let diff = format!("@@ -1 +1 @@\n-{}\n+{}\n", marker, "new ".repeat(30));

    render_diff_content_block(
        &mut renderer,
        &diff,
        None,
        Some("apply_patch"),
        &git,
        &LsStyles::from_env(),
        MessageStyle::ToolDetail,
        ToolOutputMode::Full,
        100,
    )
    .expect("narrow diff should render");

    let collected = collect_inline_output(&mut receiver);
    let output = strip_ansi_codes(&collected);
    assert!(!output.contains("..."), "inline TUI diff rows must not ellipsis-truncate: {output:?}");
    assert!(
        output.contains(marker.trim_end()),
        "logical body must reach the transcript so reflow can wrap it: {output:?}"
    );
}
#[test]
fn wrap_for_reflow_keeps_long_diff_bodies_whole() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let long_text = format!("| {} | {} |", "What can go wrong", "How VT Code responds".repeat(4));
    let line = test_diff_line(DiffDisplayKind::Addition, None, Some(83), &long_text);
    let mut buffer = String::new();
    let rendered = format_diff_line_with_gutter_to_width(
        &line,
        git.add,
        3,
        git.add_word.and_then(|style| style.get_bg_color()),
        &git,
        Some(28),
        true,
        true,
        &mut buffer,
    );
    let stripped = strip_ansi_codes(rendered);
    assert!(!stripped.contains("..."), "wrap mode must not ellipsize: {stripped:?}");
    assert!(stripped.contains("How VT Code responds"), "body must stay whole: {stripped:?}");
    assert!(
        vtcode_commons::preview::display_width(&stripped) > 28,
        "wrap mode logical row may exceed measured width: {stripped:?}"
    );
}
#[test]
#[serial_test::serial]
fn transcript_changed_text_shares_the_marker_foreground() {
    use vtcode_commons::color_policy::{
        ColorOutputPolicy, ColorOutputPolicySource, current_color_output_policy, set_color_output_policy,
    };
    use vtcode_commons::ui_protocol::DiffPreviewMode;

    // The test process has no terminal, so color has to be asked for.
    let original_policy = current_color_output_policy();
    set_color_output_policy(ColorOutputPolicy {
        enabled: true,
        source: ColorOutputPolicySource::CliColorAlways,
    });

    let diff = "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-let old = 1;\n+let new = 2;\n";
    for theme in [DiffTheme::Light, DiffTheme::Dark] {
        let git = GitStyles::new_for(theme, DiffColorLevel::TrueColor);
        for (mode, width) in [
            (DiffPreviewMode::Inline, 100),
            (DiffPreviewMode::Inline, 24),
            (DiffPreviewMode::SideBySide, 100),
        ] {
            let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
            let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
            renderer.set_diff_preview_mode(mode);
            renderer.set_table_max_width(Some(width));
            render_diff_content_block(
                &mut renderer,
                diff,
                None,
                Some("apply_patch"),
                &git,
                &LsStyles::from_env(),
                MessageStyle::ToolDetail,
                ToolOutputMode::Full,
                100,
            )
            .expect("diff should render");

            let mut segments = Vec::new();
            while let Ok(command) = receiver.try_recv() {
                if let vtcode_tui_runtime::ui::InlineCommand::AppendLine { segments: row, .. } = command {
                    segments.extend(row);
                }
            }
            for (token, foreground) in [
                ("let", None),
                ("old", Some(git.deletion_fg)),
                ("new", Some(git.addition_fg)),
                ("+", Some(git.addition_fg)),
            ] {
                let matching: Vec<_> = segments
                    .iter()
                    .filter(|segment| segment.style.bg_color.is_some() && segment.text.contains(token))
                    .collect();
                assert!(token == "+" && width == 24 || !matching.is_empty(), "{mode:?} {width}: no {token:?}");
                for segment in matching {
                    let color = segment.style.color;
                    let expected = foreground.map_or_else(
                        || color == Some(git.deletion_fg) || color == Some(git.addition_fg),
                        |foreground| color == Some(foreground),
                    );
                    assert!(expected, "{theme:?} {mode:?} {width}: {token:?} drawn as {color:?}");
                }
            }
        }
    }
    set_color_output_policy(original_policy);
}
