use super::*;

#[test]
fn side_by_side_diff_falls_back_narrow_and_recovers_wide() {
    fn render(mode: vtcode_commons::ui_protocol::DiffPreviewMode, width: usize) -> String {
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
        renderer.set_diff_preview_mode(mode);
        renderer.set_table_max_width(Some(width));
        let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
        render_diff_content_block(
            &mut renderer,
            "--- a/file.rs\n+++ b/file.rs\n@@ -1 +1 @@\n-old value\n+new value\n",
            None,
            Some("apply_patch"),
            &git,
            &LsStyles::from_env(),
            MessageStyle::ToolDetail,
            ToolOutputMode::Full,
            100,
        )
        .expect("diff preview should render");
        strip_ansi_codes(&collect_inline_output(&mut receiver)).into_owned()
    }

    assert_eq!(
        render(vtcode_commons::ui_protocol::DiffPreviewMode::SideBySide, 50),
        render(vtcode_commons::ui_protocol::DiffPreviewMode::Inline, 50),
        "narrow side-by-side should use the inline renderer"
    );
    assert_ne!(
        render(vtcode_commons::ui_protocol::DiffPreviewMode::SideBySide, 80),
        render(vtcode_commons::ui_protocol::DiffPreviewMode::Inline, 80),
        "wide side-by-side should recover the configured layout"
    );
}
#[test]
fn wide_side_by_side_rows_are_not_clipped_to_inline_preview_limit() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
    renderer.set_diff_preview_mode(vtcode_commons::ui_protocol::DiffPreviewMode::SideBySide);
    renderer.set_table_max_width(Some(200));
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let old = format!("-{}\n", "old ".repeat(40));
    let new = format!("+{}\n", "new ".repeat(40));
    let diff = format!("@@ -1 +1 @@\n{old}{new}");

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
    .expect("wide side-by-side diff should render");

    let collected = collect_inline_output(&mut receiver);
    let output = strip_ansi_codes(&collected);
    assert!(
        output
            .lines()
            .any(|line| vtcode_commons::preview::display_width(line) > MAX_LINE_LENGTH),
        "source panes should use the measured width instead of the inline cap: {output:?}"
    );
}
#[test]
fn side_by_side_metadata_emits_full_paths_for_reflow() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
    renderer.set_diff_preview_mode(vtcode_commons::ui_protocol::DiffPreviewMode::SideBySide);
    renderer.set_table_max_width(Some(80));
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let path = "very-long-directory-name/another-long-directory-name/source-file.rs";
    let diff = format!("diff --git a/{path} b/{path}\n@@ -1 +1 @@\n-old\n+new\n");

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
    .expect("side-by-side metadata should render");

    let collected = collect_inline_output(&mut receiver);
    let output = strip_ansi_codes(&collected);
    assert!(output.contains(path), "inline TUI metadata must keep the full path for reflow wrap: {output:?}");
    assert!(
        !output.contains("..."),
        "inline TUI metadata must not ellipsis-truncate under the safety cap: {output:?}"
    );
}
#[test]
fn diff_section_headers_are_foreground_only_and_highlighted() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let mut buffer = String::new();

    let file_header = format_diff_line_with_gutter(
        &test_diff_line(DiffDisplayKind::Metadata, None, None, "--- a/README.md"),
        git.file_old,
        3,
        None,
        &git,
        &mut buffer,
    )
    .to_owned();
    assert!(!file_header.contains("48;"), "file header must not have a background: {file_header:?}");
    assert!(file_header.contains("38;2;255;180;180"), "file header foreground missing: {file_header:?}");

    let hunk_header = format_diff_line_with_gutter(
        &test_diff_line(DiffDisplayKind::HunkHeader, None, None, "@@ -1 +1 @@"),
        git.hunk,
        3,
        None,
        &git,
        &mut buffer,
    )
    .to_owned();
    assert!(!hunk_header.contains("48;"), "hunk header must not have a background: {hunk_header:?}");
    assert!(hunk_header.contains("36m"), "hunk header foreground missing: {hunk_header:?}");
}
#[test]
fn side_by_side_diff_resets_empty_pane_and_keeps_tints_isolated() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let mut deleted = test_diff_line(DiffDisplayKind::Deletion, Some(3), None, "old value");
    deleted.changed = vec![(4, 9)];
    let mut added = test_diff_line(DiffDisplayKind::Addition, None, Some(3), "new value");
    added.changed = vec![(4, 9)];

    let mut buffer = String::new();
    let left_only = format_side_by_side_row_ansi(
        &SideBySideRow { left: Some(deleted), right: None },
        RowSyntax::default(),
        2,
        24,
        &git,
        &mut buffer,
    )
    .to_owned();
    assert!(left_only.contains("48;2;70;38;42"));
    assert!(left_only.contains("48;2;140;52;58"));
    assert!(!left_only.contains("48;2;20;58;45"));
    assert!(left_only.contains("\x1b[0m\x1b[49m"), "empty right pane must reset its background");

    let right_only = format_side_by_side_row_ansi(
        &SideBySideRow { left: None, right: Some(added) },
        RowSyntax::default(),
        2,
        24,
        &git,
        &mut buffer,
    )
    .to_owned();
    assert!(right_only.contains("48;2;20;58;45"));
    assert!(right_only.contains("48;2;36;100;70"));
    assert!(!right_only.contains("48;2;70;38;42"));
    assert!(right_only.starts_with("\x1b[0m\x1b[49m"), "empty left pane must reset its background");
}
#[test]
fn ansi16_side_by_side_diff_stays_foreground_only() {
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::Ansi16);
    let added = test_diff_line(DiffDisplayKind::Addition, None, Some(3), "new value");
    let mut buffer = String::new();
    let rendered = format_side_by_side_row_ansi(
        &SideBySideRow { left: None, right: Some(added) },
        RowSyntax::default(),
        2,
        24,
        &git,
        &mut buffer,
    );

    assert!(!rendered.contains("48;"), "ANSI16 must not paint a background: {rendered:?}");
    assert!(!rendered.contains("49m"), "ANSI16 must not emit background resets: {rendered:?}");
    assert!(rendered.contains("\x1b[92m"), "ANSI16 foreground should remain visible: {rendered:?}");
}
#[test]
fn long_lines_wrap_inside_their_own_pane_without_losing_text() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
    renderer.set_diff_preview_mode(vtcode_commons::ui_protocol::DiffPreviewMode::SideBySide);
    renderer.set_table_max_width(Some(80));
    let git = GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor);
    let old: String = (0..20).map(|index| format!("old{index:02}.")).collect();
    let new: String = (0..30).map(|index| format!("\u{65b0}{index:02}.")).collect();
    let diff = format!("@@ -7 +7 @@\n-{old}\n+{new}\n");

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
    .expect("long side-by-side diff should render");

    let collected = collect_inline_output(&mut receiver);
    let output = strip_ansi_codes(&collected);
    let (mut left, mut right) = (String::new(), String::new());
    let mut gutters = Vec::new();
    for line in output.lines().filter(|line| line.contains('│')) {
        assert!(vtcode_commons::preview::display_width(line) <= 80, "row overflows: {line:?}");
        let mut cells: Vec<&str> = line.split('│').collect();
        if cells.len() == 3 {
            // The shorter old side ran out: its pane is blank, gutter included.
            cells.insert(0, "");
        }
        assert_eq!(cells.len(), 4, "panes keep their gutter: {line:?}");
        gutters.push((cells[0].trim().to_owned(), cells[2].trim().to_owned()));
        left.push_str(cells[1].trim());
        right.push_str(cells[3].trim());
    }
    assert_eq!(left, old);
    assert_eq!(right, new);
    // The marker and number appear once; a repeated marker reads as another change.
    assert!(gutters.len() > 1);
    assert!(gutters[0].0.starts_with('-') && gutters[0].0.ends_with('7'));
    assert!(gutters[0].1.starts_with('+') && gutters[0].1.ends_with('7'));
    assert!(gutters[1..].iter().all(|(left, right)| left.is_empty() && right.is_empty()), "{gutters:?}");
}
#[test]
fn wrapped_pane_lines_keep_their_changed_ranges() {
    let mut line = test_diff_line(DiffDisplayKind::Addition, None, Some(3), "abcdef\u{e9}ghij");
    line.changed = vec![(4, 9)];

    let parts = wrap_pane_line(&line, 5);

    let parts: Vec<_> = parts
        .iter()
        .map(|part| (part.text.as_str(), part.new_line, part.changed.as_slice()))
        .collect();
    assert_eq!(
        parts,
        [
            ("abcde", Some(3), &[(4, 5)][..]),
            ("f\u{e9}ghi", None, &[(0, 4)][..]),
            ("j", None, &[][..]),
        ]
    );
}
#[test]
fn clipped_diffs_offer_the_full_review_in_both_layouts() {
    use vtcode_commons::ui_protocol::DiffPreviewMode;

    let long = "x".repeat(2_050);
    let too_wide = format!("--- a/src/wide.rs\n+++ b/src/wide.rs\n@@ -1 +1 @@\n-old\n+{long}\n");
    let mut too_tall = String::from("--- a/src/tall.rs\n+++ b/src/tall.rs\n@@ -1,601 +1,601 @@\n // 3 lines omitted\n");
    // The TUI keeps up to 1000 rows; this diff has 1204.
    for index in 0..600 {
        too_tall.push_str(&format!("-old-{index}\n+new-{index}\n"));
    }
    for mode in [DiffPreviewMode::Inline, DiffPreviewMode::SideBySide] {
        for (diff, notice) in [
            (&too_wide, "… diff truncated — review full diff for src/wide.rs"),
            (&too_tall, "… +205 lines — review full diff for src/tall.rs"),
        ] {
            let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
            let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
            renderer.set_diff_preview_mode(mode);
            renderer.set_table_max_width(Some(100));
            render_diff_content_block(
                &mut renderer,
                diff,
                None,
                Some("apply_patch"),
                &GitStyles::new_for(DiffTheme::Dark, DiffColorLevel::TrueColor),
                &LsStyles::from_env(),
                MessageStyle::ToolDetail,
                ToolOutputMode::Compact,
                50,
            )
            .expect("clipped diff should render");

            let collected = collect_inline_output(&mut receiver);
            let output = strip_ansi_codes(&collected);
            // Transcript rows are indented; the recorded review payload is not.
            let shown = output
                .lines()
                .filter(|line| line.starts_with("    ") && line.trim() == notice)
                .count();
            assert_eq!(shown, 1, "{mode:?}: {output}");
            assert_eq!(
                output.lines().filter(|line| *line == notice).count(),
                1,
                "{mode:?}: a click finds the stored diff by the text it shows: {output}"
            );
            if std::ptr::eq(diff, &too_tall) {
                assert!(output.contains("// 3 lines omitted"), "{mode:?}: source text is not a notice: {output}");
            }
        }
    }
}
