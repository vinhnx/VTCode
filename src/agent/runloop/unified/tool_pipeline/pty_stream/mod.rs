mod runtime;
mod segments;
mod state;

pub(crate) use runtime::PtyStreamRuntime;

#[cfg(test)]
mod tests {
    use anstyle::{AnsiColor, Color as AnsiColorEnum};
    use std::mem::DropGuard;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use tokio::sync::{mpsc, oneshot};
    use tokio::time::timeout;
    use vtcode_core::config::PtyConfig;
    use vtcode_ui::tui::app::{InlineCommand, InlineHandle, InlineSegment};

    use super::runtime::PtyStreamRuntime;
    use super::segments::{PtyLineStyles, line_to_segments};
    use super::state::PtyStreamState;
    use crate::agent::runloop::unified::progress::ProgressReporter;
    use vtcode_ui::tui::ui::shell_syntax::tokenize_preserve_whitespace;

    fn flatten_text(segments: &[InlineSegment]) -> String {
        segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join("")
    }

    fn test_pty_config() -> PtyConfig {
        PtyConfig::default()
    }

    #[test]
    fn pty_stream_state_streams_incremental_chunks() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("line1\nline2", 5);
        let rendered = state.render_lines(5);
        assert_eq!(rendered, vec!["  └ line1".to_string(), "    line2".to_string()]);
        assert_eq!(state.last_display_line(5), Some("line2".to_string()));
    }

    #[test]
    fn pty_stream_state_handles_carriage_return_overwrite() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("start\rreplace\n", 5);
        let rendered = state.render_lines(5);
        assert_eq!(rendered, vec!["  └ replace".to_string()]);
        assert_eq!(state.last_display_line(5), Some("replace".to_string()));
    }

    #[test]
    fn pty_stream_state_applies_tail_truncation() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("a\nb\nc\nd\ne\nf\ng\n", 5);
        let rendered = state.render_lines(5);
        assert_eq!(
            rendered,
            vec![
                "  └ a".to_string(),
                "    b".to_string(),
                "    … +3 lines".to_string(),
                "    f".to_string(),
                "    g".to_string(),
            ]
        );
    }

    #[test]
    fn pty_stream_state_formats_hidden_line_summary() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("a\nb\nc\nd\ne\nf\ng\nh\n", 5);
        let rendered = state.render_lines(5);
        assert!(rendered.contains(&"    … +4 lines".to_string()));
    }

    #[test]
    fn pty_stream_state_preserves_consecutive_duplicate_lines() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("same\nsame\nnext\n", 5);
        let rendered = state.render_lines(5);
        assert_eq!(rendered, vec!["  └ same".to_string(), "    same".to_string(), "    next".to_string(),]);
    }

    #[test]
    fn pty_stream_state_preserves_indentation_and_blank_lines() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("  fn main() {\n\n    println!(\"hi\");\n  }\n", 8);
        let rendered = state.render_lines(8);
        assert_eq!(
            rendered,
            vec![
                "  └   fn main() {".to_string(),
                "    ".to_string(),
                "        println!(\"hi\");".to_string(),
                "      }".to_string(),
            ]
        );
    }

    #[test]
    fn pty_stream_state_bounds_newline_free_line_and_recovers_on_next_line() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        for _ in 0..8 {
            state.apply_chunk(&"x".repeat(4096), 5);
        }
        let last = state.last_display_line(5).expect("line expected");
        assert!(last.len() <= 8 * 1024 + '…'.len_utf8());
        assert!(last.ends_with('…'));

        state.apply_chunk("\nok\n", 5);
        assert_eq!(state.last_display_line(5), Some("ok".to_string()));
    }

    #[test]
    fn pty_stream_state_line_cap_respects_utf8_boundaries() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk(&"é".repeat(8 * 1024), 5);
        let last = state.last_display_line(5).expect("line expected");
        assert!(last.ends_with('…'));
        assert!(last.chars().filter(|c| *c == 'é').count() * 2 <= 8 * 1024);
    }

    #[test]
    fn pty_stream_state_renders_command_prompt_without_output() {
        let state = PtyStreamState::new(Some("cargo check".to_string()), test_pty_config(), None);
        let rendered = state.render_lines(5);
        assert_eq!(rendered, vec!["• Ran cargo check".to_string()]);
    }

    #[test]
    fn pty_stream_state_uses_bounded_live_preview() {
        let mut state = PtyStreamState::new(Some("cargo check".to_string()), test_pty_config(), None);
        state.apply_chunk("first\nsecond\nthird\n", 2);

        assert_eq!(
            state.render_lines(2),
            vec![
                "• Ran cargo check".to_string(),
                "    … +1 line".to_string(),
                "  └ second".to_string(),
                "    third".to_string(),
            ]
        );
    }

    #[test]
    fn pty_stream_state_relativizes_workspace_paths_in_output() {
        let root = std::path::Path::new("/Users/tester/project");
        let mut state = PtyStreamState::new(Some("cargo check".to_string()), test_pty_config(), Some(root));
        state.apply_chunk(
            "Checking vtcode (/Users/tester/project/crates/vtcode)\n  --> /Users/tester/project/src/lib.rs:1:1\n",
            5,
        );
        let rendered = state.render_lines(5);
        assert!(
            rendered.iter().any(|line| line.contains("Checking vtcode (crates/vtcode)")),
            "workspace paths relativize for display: {rendered:?}"
        );
        assert!(
            rendered.iter().any(|line| line.contains("--> src/lib.rs:1:1")),
            "diagnostic spans relativize too: {rendered:?}"
        );
    }

    #[test]
    fn pty_stream_state_keeps_command_prompt_with_truncated_tail() {
        let mut state = PtyStreamState::new(Some("cargo check".to_string()), test_pty_config(), None);
        state.apply_chunk("a\nb\nc\nd\ne\nf\ng\n", 5);
        let rendered = state.render_lines(5);
        assert_eq!(
            rendered,
            vec![
                "• Ran cargo check".to_string(),
                "  └ a".to_string(),
                "    b".to_string(),
                "    … +3 lines".to_string(),
                "    f".to_string(),
                "    g".to_string(),
            ]
        );
    }

    #[test]
    fn normalizes_command_prompt_whitespace() {
        let state = PtyStreamState::new(Some("  cargo   check \n -p  vtcode  ".to_string()), test_pty_config(), None);
        let rendered = state.render_lines(5);
        assert_eq!(rendered, vec!["• Ran cargo check -p vtcode".to_string()]);
    }

    #[test]
    fn long_command_header_wraps_without_dropping_arguments() {
        let command = "cargo test -p vtcode run_command_preview_ build_tool_summary_formats_run_command_as_ran";
        let state = PtyStreamState::new(Some(command.to_string()), test_pty_config(), None);
        let rendered = state.render_lines(12);
        assert!(rendered.len() > 1, "expected shell-aware continuation rows: {rendered:?}");
        assert!(rendered[0].starts_with("• Ran cargo test -p vtcode"), "got: {rendered:?}");
        assert!(rendered[1..].iter().all(|line| line.starts_with("  │ ")), "got: {rendered:?}");
        let joined = rendered.join(" ");
        assert!(joined.contains("run_command_preview_"), "argument lost: {joined}");
        assert!(joined.contains("build_tool_summary_formats_run_command_as_ran"), "argument lost: {joined}");
        assert!(!joined.contains('…'), "header must not truncate arguments: {joined}");
    }

    #[test]
    fn wraps_overlong_command_token_without_loss() {
        // A single token wider than the 62-char first line still wraps, and
        // rejoining the rows reproduces the token exactly (no `…`).
        let token = "p".repeat(70);
        let state = PtyStreamState::new(Some(token.clone()), test_pty_config(), None);
        let rendered = state.render_lines(5);
        assert_eq!(rendered.len(), 2, "got: {rendered:?}");
        assert!(rendered[0].starts_with("• Ran "), "got: {rendered:?}");
        assert!(rendered[1].starts_with("  │ "), "got: {rendered:?}");
        let rejoined = rendered
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let body = if index == 0 {
                    line.strip_prefix("• Ran ").expect("header prefix")
                } else {
                    line.strip_prefix("  │ ").expect("continuation prefix")
                };
                body.strip_suffix(" \\").unwrap_or(body)
            })
            .collect::<String>();
        assert_eq!(rejoined, token);
        assert!(!rendered.join("\n").contains('…'), "got: {rendered:?}");
    }

    #[test]
    fn screenshot_grep_pipeline_header_keeps_every_pipe_segment() {
        // Screenshot 2026-09-24 16:37: every pipe segment must survive the
        // live header wrap, including `|` characters inside the quoted pattern.
        let command = "grep -rn \"@vinhnx/vtcode|bun add -g||bunx @vinhnx\" docs | grep -v node_modules | grep -v package-lock | grep -v \"\\.backup\"";
        assert!(command.chars().count() > 120, "fixture must overflow the old preview cap");
        let state = PtyStreamState::new(Some(command.to_string()), test_pty_config(), None);
        let rendered = state.render_lines(12);
        let joined = rendered.join(" ");
        for segment in [
            "grep -rn \"@vinhnx/vtcode|bun add -g||bunx @vinhnx\" docs",
            "grep -v node_modules",
            "grep -v package-lock",
            "grep -v \"\\.backup\"",
        ] {
            assert!(joined.contains(segment), "segment lost from header: {joined}");
        }
        assert!(!joined.contains('…'), "header must not truncate arguments: {joined}");
    }

    #[test]
    fn compact_header_is_one_line_and_keeps_both_ends() {
        // Field-report shape: a long `python3 -c` piped through `head`.
        // Compact completion collapses to a count row, so the running
        // block stays one row high: header only, no output rows, no wrap.
        let command = "python3 -c \"import subprocess,collections; files=subprocess.check_output(['git','ls-files'],text=True).splitlines()\" 2>&1 | head -c 12000";
        let mut state = PtyStreamState::new(Some(command.to_string()), test_pty_config(), None);
        state.set_compact_command_header(true, vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH);
        state.apply_chunk("prod files 2872\n", 5);
        let rendered = state.render_lines(5);
        assert_eq!(rendered.len(), 1, "compact live block is header-only: {rendered:?}");
        let header = &rendered[0];
        assert!(header.starts_with("• Ran python3 -c"), "got: {header}");
        assert!(header.contains("import subprocess"), "head lost: {header}");
        assert!(header.ends_with("head -c 12000"), "tail lost: {header}");
        assert!(header.contains('…'), "middle must be elided: {header}");
        assert!(!rendered.iter().any(|line| line.contains('│')), "got: {rendered:?}");
    }

    #[test]
    fn compact_header_cap_follows_terminal_width() {
        // Narrow-terminal field report: a 62-char cap plus prefix still
        // wrapped at ~56 columns. The caller passes the width-derived cap.
        let command = "ls -1 crates/codegen/vtcode-ui/src crates/codegen/vtcode-desktop/src 2>/dev/null | head -n 40";
        let mut state = PtyStreamState::new(Some(command.to_string()), test_pty_config(), None);
        state.set_compact_command_header(true, 30);
        let rendered = state.render_lines(5);
        assert_eq!(rendered.len(), 1, "got: {rendered:?}");
        assert!(rendered[0].chars().count() <= 6 + 30, "header must fit the width-derived budget: {}", rendered[0]);
        assert!(rendered[0].ends_with("head -n 40"), "tail lost: {}", rendered[0]);
    }

    #[test]
    fn compact_block_suppresses_output_rows_but_keeps_status_line() {
        let mut state = PtyStreamState::new(Some("cargo check".to_string()), test_pty_config(), None);
        state.set_compact_command_header(true, vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH);
        state.apply_chunk("Compiling vtcode-core\nChecking vtcode\n", 5);
        assert_eq!(state.render_lines(5), vec!["• Ran cargo check".to_string()]);
        assert_eq!(state.last_display_line(5), Some("Checking vtcode".to_string()));

        state.set_line_count(2, vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH);
        let (_, segments, _, _) = state.render_current_segments(5);
        assert_eq!(segments.len(), 1);
        assert_eq!(flatten_text(&segments[0]), "• Running cargo check · +2 lines");

        state.finish(vtcode_core::utils::style_helpers::ColorPalette::default().success, false);
        let (_, segments, _, _) = state.render_current_segments(5);
        assert_eq!(flatten_text(&segments[0]), "• Ran cargo check · +2 lines");
    }

    #[tokio::test]
    async fn a_detached_command_ends_its_live_row_in_the_background() {
        for (compact, expected) in [
            (true, "• Ran cargo check · +1 line · in background"),
            (false, "• Ran cargo check · in background"),
        ] {
            let (sender, mut receiver) = mpsc::unbounded_channel();
            let (runtime, callback) = PtyStreamRuntime::start(
                InlineHandle::new_for_tests(sender),
                ProgressReporter::default(),
                5,
                Some("cargo check".to_string()),
                compact,
                test_pty_config(),
                None,
                None,
            );
            callback("exec_command", "one\n");
            runtime.detach(anstyle::Color::Ansi(AnsiColor::Green)).await;

            let header = std::iter::from_fn(|| receiver.try_recv().ok())
                .filter_map(|command| match command {
                    InlineCommand::ReplaceLast { lines, .. } => Some(flatten_text(&lines[0])),
                    _ => None,
                })
                .last();
            assert_eq!(header.as_deref(), Some(expected));
        }
    }

    #[test]
    fn a_call_without_a_command_header_gets_no_background_suffix() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("one\n", 5);
        state.finish(vtcode_core::utils::style_helpers::ColorPalette::default().success, true);
        let (_, segments, _, _) = state.render_current_segments(5);
        assert_eq!(segments.iter().map(|row| flatten_text(row)).collect::<Vec<_>>(), ["  └ one"]);
    }

    #[test]
    fn only_an_unsuccessful_command_colors_its_verb() {
        let palette = vtcode_core::utils::style_helpers::ColorPalette::default();
        let verb_color = |ended: Option<anstyle::Color>| {
            let mut state = PtyStreamState::new(Some("cargo check".to_string()), test_pty_config(), None);
            state.set_compact_command_header(true, vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH);
            if let Some(color) = ended {
                state.finish(color, false);
            }
            let (_, segments, _, _) = state.render_current_segments(5);
            segments[0]
                .iter()
                .find(|segment| segment.text.starts_with('R'))
                .expect("verb")
                .style
                .color
        };

        let running = verb_color(None);
        assert_eq!(verb_color(Some(palette.success)), running, "success stays quiet");
        assert_eq!(verb_color(Some(palette.error)), Some(palette.error));
        assert_eq!(verb_color(Some(palette.warning)), Some(palette.warning));
        assert_ne!(running, Some(palette.error));
    }

    #[tokio::test]
    async fn compact_row_counts_lines_live_and_limits_redraws() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let (runtime, callback) = PtyStreamRuntime::start(
            handle,
            Default::default(),
            8,
            Some("cargo check".to_string()),
            true,
            test_pty_config(),
            None,
            None,
        );
        let mut rows = || {
            std::iter::from_fn(|| receiver.try_recv().ok())
                .filter_map(|command| match command {
                    InlineCommand::ReplaceLast { lines, .. } => lines.first().map(|line| flatten_text(line)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let settle = || tokio::time::sleep(Duration::from_millis(30));

        settle().await;
        assert_eq!(rows(), vec!["• Running cargo check"]);
        callback("exec_command", "one\n");
        settle().await;
        assert_eq!(rows(), vec!["• Running cargo check · +1 line"], "the first output shows at once");

        // More chunks than the preview queue holds: dropped previews still count.
        for _ in 0..400 {
            callback("exec_command", "more\n");
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let burst = rows();
        assert_eq!(burst.last().map(String::as_str), Some("• Running cargo check · +401 lines"));
        assert!(burst.len() <= 3, "redraws follow the interval, not the chunks: {burst:?}");

        callback("exec_command", "last");
        runtime.shutdown(anstyle::Color::Ansi(AnsiColor::Green)).await;
        assert_eq!(rows().last().map(String::as_str), Some("• Ran cargo check · +402 lines"));
    }

    #[test]
    fn compact_header_keeps_short_commands_intact() {
        let mut state = PtyStreamState::new(Some("cargo check".to_string()), test_pty_config(), None);
        state.set_compact_command_header(true, vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH);
        assert_eq!(state.render_lines(5), vec!["• Ran cargo check".to_string()]);
        state.set_compact_command_header(false, vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH);
        assert_eq!(state.render_lines(5), vec!["• Ran cargo check".to_string()]);
        state.apply_chunk("done\n", 5);
        assert_eq!(
            state.render_lines(5),
            vec!["• Ran cargo check".to_string(), "  └ done".to_string()],
            "expanded blocks paint output rows again"
        );
    }

    #[test]
    fn pty_stream_state_uses_terminal_snapshot_for_screen_rewrites() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("before\n\x1b[2J\x1b[Hmenu\nitem\n", 6);

        assert_eq!(state.render_lines(6), vec!["  └ menu".to_string(), "    item".to_string()]);
        assert_eq!(state.last_display_line(6), Some("item".to_string()));
    }

    #[test]
    fn tokenization_preserves_whitespace() {
        let tokens = tokenize_preserve_whitespace("cargo   check -p  vtcode");
        assert_eq!(tokens, vec!["cargo", "   ", "check", " ", "-p", "  ", "vtcode"]);
    }

    #[test]
    fn line_to_segments_preserves_command_text() {
        let styles = PtyLineStyles::new();
        let line = "• Ran echo \"$HOME\" && cargo check";
        let (segments, _) = line_to_segments(line, &styles);
        assert_eq!(flatten_text(&segments), line);
    }

    #[test]
    fn line_to_segments_distinguishes_command_and_args_styles() {
        let styles = PtyLineStyles::new();
        let (segments, _) = line_to_segments("• Ran cargo fmt", &styles);
        assert_eq!(flatten_text(&segments), "• Ran cargo fmt");
        assert!(
            segments
                .iter()
                .any(|segment| !segment.text.trim().is_empty() && segment.style.color.is_some())
        );
    }

    #[test]
    fn line_to_segments_handles_invalid_bash_input_without_dropping_text() {
        let styles = PtyLineStyles::new();
        let (segments, _) = line_to_segments("• Ran )(", &styles);
        assert_eq!(flatten_text(&segments), "• Ran )(");
    }

    #[test]
    fn line_to_segments_preserves_stdout_ansi_styles() {
        let styles = PtyLineStyles::new();
        let (segments, _) = line_to_segments("  └ \u{1b}[31mERR\u{1b}[0m done", &styles);
        assert_eq!(flatten_text(&segments), "  └ ERR done");

        let err_segment = segments
            .iter()
            .find(|segment| segment.text.contains("ERR"))
            .expect("colored text segment should be present");
        assert_eq!(err_segment.style.color, Some(AnsiColorEnum::Ansi(AnsiColor::Red)));
    }

    #[test]
    fn line_to_segments_ignores_non_sgr_ansi_sequences_without_dropping_text() {
        let styles = PtyLineStyles::new();
        let (segments, _) = line_to_segments("  └ \u{1b}[2Kclean", &styles);
        assert_eq!(flatten_text(&segments), "  └ clean");
        let clean_segment = segments
            .iter()
            .find(|segment| segment.text.contains("clean"))
            .expect("text segment should be present");
        assert_eq!(*clean_segment.style, *styles.output);
    }

    #[test]
    fn line_to_segments_stdout_uses_output_style() {
        let styles = PtyLineStyles::new();
        let (segments, _) = line_to_segments("  └ cargo check done", &styles);
        let output_segment = segments
            .iter()
            .find(|segment| segment.text.contains("cargo check done"))
            .expect("stdout segment should be present");
        assert_eq!(*output_segment.style, *styles.output);
    }

    #[test]
    fn line_to_segments_continuation_line_keeps_first_token_as_arg_style() {
        let styles = PtyLineStyles::new();
        let (segments, _) = line_to_segments("  │ --flag value", &styles);
        assert_eq!(flatten_text(&segments), "  │ --flag value");
        assert!(
            segments
                .iter()
                .any(|segment| !segment.text.trim().is_empty() && segment.style.color.is_some())
        );
    }

    #[test]
    fn pty_stream_state_preserves_osc8_links_across_control_only_chunks() {
        let mut state = PtyStreamState::new(None, test_pty_config(), None);
        state.apply_chunk("\u{1b}]8;;https://example.com/docs\u{1b}\\", 5);

        let (_, segments, link_ranges, _) = state.render_segments("docs\u{1b}]8;;\u{1b}\\\n", 5);
        assert_eq!(segments.len(), 1);
        assert_eq!(flatten_text(&segments[0]), "  └ docs");
        assert_eq!(link_ranges.len(), 1);
        assert_eq!(link_ranges[0].len(), 1);
    }

    #[tokio::test]
    async fn pty_runtime_emits_live_preview_with_visible_arguments() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let (runtime, callback) = PtyStreamRuntime::start(
            handle,
            Default::default(),
            8,
            Some("cargo check --locked".to_string()),
            false,
            test_pty_config(),
            None,
            None,
        );

        callback("run_pty_cmd", "first\nsecond\n");
        runtime.shutdown(anstyle::Color::Ansi(AnsiColor::Green)).await;

        let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        let last_preview = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                InlineCommand::ReplaceTrailingPty { lines, .. } | InlineCommand::ReplaceLast { lines, .. } => {
                    Some(lines)
                }
                _ => None,
            })
            .expect("PTY execution must emit a live preview");
        let text = last_preview
            .iter()
            .map(|row| row.iter().map(|segment| segment.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("• Ran cargo check --locked"), "got: {text:?}");
        assert!(text.contains("first"), "got: {text:?}");
        assert!(text.contains("second"), "got: {text:?}");
    }

    #[tokio::test]
    async fn pty_runtime_streams_status_without_blanking_on_control_only_chunks() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let progress = ProgressReporter::new();
        let (runtime, callback) = PtyStreamRuntime::start(
            handle,
            progress.clone(),
            8,
            Some("cargo test".to_string()),
            false,
            test_pty_config(),
            None,
            None,
        );

        // Asymmetric pair: cargo-style progress line vs ANSI-only spinner frame.
        // Control sequences must not overwrite the status line with blank text.
        callback("exec_command", "   Compiling vtcode-core v0.163.2\n");
        callback("exec_command", "\x1b[2K\x1b[1G");
        runtime.shutdown(anstyle::Color::Ansi(AnsiColor::Green)).await;

        let _commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        let info = progress.progress_info().await;
        assert!(
            info.message.contains("Compiling vtcode-core"),
            "live stdout must reach the status line too, got: {:?}",
            info.message
        );
    }

    #[tokio::test]
    async fn live_preview_never_exceeds_ten_rows() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let (runtime, callback) =
            PtyStreamRuntime::start(handle, Default::default(), 50, None, false, test_pty_config(), None, None);

        let chunk = (1..=15).map(|n| format!("line-{n:02}")).collect::<Vec<_>>().join("\n") + "\n";
        callback("run_pty_cmd", &chunk);
        runtime.shutdown(anstyle::Color::Ansi(AnsiColor::Green)).await;

        let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        let last_preview = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                InlineCommand::ReplaceTrailingPty { lines, .. } | InlineCommand::ReplaceLast { lines, .. } => {
                    Some(lines)
                }
                _ => None,
            })
            .expect("expanded execution should emit a live preview");
        assert!(
            last_preview.len() <= 10,
            "live preview must stay within the 10-row budget, got {} rows",
            last_preview.len()
        );
        let text = last_preview
            .iter()
            .map(|row| row.iter().map(|segment| segment.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("line-01"), "head row should survive: {text:?}");
        assert!(text.contains("line-15"), "tail row should survive: {text:?}");
        assert!(!text.contains("line-05"), "middle row should be trimmed: {text:?}");
    }

    #[tokio::test]
    async fn compact_runtime_header_never_wraps_the_full_command() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let command = "python3 -c \"import subprocess,collections; files=subprocess.check_output(['git','ls-files'],text=True).splitlines()\" 2>&1 | head -c 12000";
        let (runtime, callback) = PtyStreamRuntime::start(
            handle,
            Default::default(),
            50,
            Some(command.to_string()),
            true,
            test_pty_config(),
            None,
            None,
        );
        callback("exec_command", "first output\nsecond output\n");
        runtime.shutdown(anstyle::Color::Ansi(AnsiColor::Green)).await;

        let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        let previews: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                InlineCommand::ReplaceTrailingPty { lines, .. } | InlineCommand::ReplaceLast { lines, .. } => {
                    Some(lines)
                }
                _ => None,
            })
            .collect();
        assert!(!previews.is_empty(), "compact execution must emit a live preview");
        for lines in &previews {
            let text = lines
                .iter()
                .map(|row| row.iter().map(|segment| segment.text.as_str()).collect::<String>())
                .collect::<Vec<_>>();
            assert!(
                !text.iter().any(|line| line.contains('│')),
                "no emitted frame may wrap the full command: {text:?}"
            );
            assert_eq!(lines.len(), 1, "compact live block stays one row high: {text:?}");
            assert!(
                !text.iter().any(|line| line.contains("first output")),
                "compact live block suppresses output rows: {text:?}"
            );
        }
        let first = &previews[0];
        let header = first
            .iter()
            .map(|row| row.iter().map(|segment| segment.text.as_str()).collect::<String>())
            .find(|line| line.starts_with("• Running"))
            .expect("first preview carries the header");
        let command = vtcode_commons::tool_headlines::strip_line_count_suffix(&header);
        assert!(command.ends_with("12000"), "tail lost: {header}");
    }

    #[tokio::test]
    async fn sequential_pty_runtimes_replace_the_same_live_block() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        for chunk in ["first output\n", "second output\n"] {
            let (runtime, callback) = PtyStreamRuntime::start(
                handle.clone(),
                Default::default(),
                6,
                None,
                false,
                test_pty_config(),
                None,
                Some("run-1".to_string()),
            );
            callback("write_stdin", chunk);
            runtime.shutdown(anstyle::Color::Ansi(AnsiColor::Green)).await;
        }

        let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        let previews: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                InlineCommand::ReplaceTrailingPty { lines, .. } | InlineCommand::ReplaceLast { lines, .. } => {
                    Some(lines)
                }
                _ => None,
            })
            .collect();
        assert!(!previews.is_empty(), "both calls must use the trailing-PTY replacement command");
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, InlineCommand::ReplaceLast { .. })),
            "count-based replacement cannot reach a block emitted by an earlier call"
        );
        let last = previews.last().expect("previews");
        let text = last
            .iter()
            .map(|row| row.iter().map(|segment| segment.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("second output"), "got: {text:?}");
    }

    #[tokio::test]
    async fn pty_stream_runtime_drop_aborts_background_task() {
        let (drop_tx, drop_rx) = oneshot::channel();
        let notifier = DropGuard::new(drop_tx, |tx| {
            let _ = tx.send(());
        });
        let task = tokio::spawn(async move {
            let _notifier = notifier;
            std::future::pending::<()>().await;
        });
        let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let runtime = PtyStreamRuntime::for_test(task, Arc::clone(&active));

        drop(runtime);

        assert!(!active.load(Ordering::Relaxed));
        timeout(Duration::from_millis(300), drop_rx)
            .await
            .expect("background task should be aborted on drop")
            .expect("drop notifier should signal when task future is dropped");
    }
}
