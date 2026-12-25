//! Shell syntax helpers for `• Ran` tool-call lines.
//!
//! Extracted from `src/agent/runloop/unified/tool_pipeline/pty_stream/segments.rs`
//! so both live PTY rendering and the compact-activity row share one
//! tokenizer + palette. Keeps command/args/option/keyword coloring DRY.

use std::sync::Arc;

use anstyle::{AnsiColor, Color as AnsiColorEnum, Effects, Style as AnsiStyle};
use vtcode_commons::ui_protocol::{InlineSegment, InlineTextStyle, convert_style};

use crate::tui::ui::syntax_highlight;

pub struct ShellLineStyles {
    pub output: Arc<InlineTextStyle>,
    pub glyph: Arc<InlineTextStyle>,
    pub verb: Arc<InlineTextStyle>,
    pub command: Arc<InlineTextStyle>,
    pub args: Arc<InlineTextStyle>,
    pub keyword: Arc<InlineTextStyle>,
    pub variable: Arc<InlineTextStyle>,
    pub string: Arc<InlineTextStyle>,
    pub option: Arc<InlineTextStyle>,
    pub truncation: Arc<InlineTextStyle>,
    /// Structural tokens (`|`, `;`, `&&`, redirections) — muted so command
    /// words and args carry the color hierarchy.
    pub separator: Arc<InlineTextStyle>,
    /// Grouped `N commands` counts — dimmed like the verb so collapsed
    /// rows recede. Only a failure or warning colors the verb.
    pub count: Arc<InlineTextStyle>,
}

impl ShellLineStyles {
    /// Styles derived from the process-global UI theme (used by PTY live view
    /// when no session is available). The binary's PTY stream reuses this type.
    pub fn new() -> Self {
        let theme_styles = crate::theme::active_styles();
        Self::from_ansi_styles(theme_styles.pty_output)
    }

    /// Styles derived from a session's resolved theme — preferred inside
    /// `AppSession`/`Session` where `InlineTheme` is already available.
    pub fn from_session(_session: &crate::tui::core_tui::app::session::AppSession) -> Self {
        let theme_styles = crate::theme::active_styles();
        // Body-derived tones so compact rows track theme changes
        // (e.g. catppuccin-latte).
        Self::from_ansi_styles(theme_styles.pty_output)
    }

    fn from_ansi_styles(pty_output: AnsiStyle) -> Self {
        let output = Arc::new(convert_style(pty_output));
        let magenta_bold = Arc::new(convert_style(
            AnsiStyle::new()
                .fg_color(Some(AnsiColorEnum::Ansi(AnsiColor::Magenta)))
                .effects(Effects::BOLD),
        ));
        // Compact-row headers recede to dimmed body text (Codex-style):
        // success rows are glanceable, failures render expanded and loud.
        let dimmed = Arc::new(convert_style(pty_output | Effects::DIMMED));
        let yellow = Arc::new(convert_style(AnsiStyle::new().fg_color(Some(AnsiColorEnum::Ansi(AnsiColor::Yellow)))));
        // Args stay at full body intensity (no DIMMED) so the invoked command
        // reads as input at a glance, while captured PTY output below keeps
        // the dimmed body tone. Both still derive from `pty_output` so light
        // themes keep legible contrast; separators stay dimmed so command
        // words keep the visual hierarchy.
        let args_effects = (pty_output.get_effects().remove(Effects::DIMMED)).insert(Effects::BOLD);
        let args = Arc::new(convert_style(pty_output.effects(args_effects)));

        Self {
            output: Arc::clone(&output),
            // Tree/continuation glyphs (`│`, `└`, `\`) stay on the dimmed
            // output tone so result chrome recedes; only the invoked args
            // themselves carry the vivid input tone.
            glyph: Arc::clone(&output),
            verb: Arc::clone(&dimmed),
            command: Arc::new(convert_style(
                AnsiStyle::new()
                    .fg_color(Some(AnsiColorEnum::Ansi(AnsiColor::Green)))
                    .effects(Effects::BOLD),
            )),
            args: Arc::clone(&args),
            keyword: magenta_bold,
            variable: Arc::clone(&yellow),
            string: yellow,
            option: Arc::new(convert_style(AnsiStyle::new().fg_color(Some(AnsiColorEnum::Ansi(AnsiColor::Red))))),
            truncation: Arc::clone(&dimmed),
            separator: Arc::clone(&dimmed),
            count: dimmed,
        }
    }
}

impl Default for ShellLineStyles {
    fn default() -> Self {
        Self::new()
    }
}

pub fn is_bash_keyword(token: &str) -> bool {
    matches!(
        token,
        "if" | "then"
            | "else"
            | "elif"
            | "fi"
            | "for"
            | "in"
            | "do"
            | "done"
            | "while"
            | "until"
            | "case"
            | "esac"
            | "function"
            | "select"
            | "time"
            | "coproc"
            | "{"
            | "}"
            | "[["
            | "]]"
    )
}

pub fn is_command_separator(token: &str) -> bool {
    matches!(token, "|" | "||" | "&&" | ";" | ";;" | "&")
}

/// Redirection operators, including fd-prefixed and target-attached forms:
/// `>`, `>>`, `2>`, `2>&1`, `2>/dev/null`, `<`, `<<`.
fn is_redirection_token(token: &str) -> bool {
    let body = token.trim_start_matches(|c: char| c.is_ascii_digit());
    body.starts_with('>') || body.starts_with('<')
}

pub fn tokenize_preserve_whitespace(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut token_start: Option<usize> = None;
    let mut token_is_whitespace = false;

    for (idx, ch) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' && !in_single {
            escaped = true;
        } else if ch == '\'' && !in_double {
            in_single.toggle();
        } else if ch == '"' && !in_single {
            in_double.toggle();
        }

        let is_whitespace = !in_single && !in_double && ch.is_whitespace();
        match token_start {
            None => {
                token_start = Some(idx);
                token_is_whitespace = is_whitespace;
            }
            Some(start) if token_is_whitespace != is_whitespace => {
                parts.push(&text[start..idx]);
                token_start = Some(idx);
                token_is_whitespace = is_whitespace;
            }
            _ => {}
        }
    }

    if let Some(start) = token_start {
        parts.push(&text[start..]);
    }

    parts
}

fn style_for_token<'a>(token: &'a str, expect_command: &mut bool, styles: &'a ShellLineStyles) -> Arc<InlineTextStyle> {
    if token.trim().is_empty() {
        return Arc::clone(&styles.output);
    }

    if is_command_separator(token) {
        *expect_command = true;
        return Arc::clone(&styles.separator);
    }

    if is_redirection_token(token) {
        *expect_command = false;
        return Arc::clone(&styles.separator);
    }

    if token.starts_with('"') || token.starts_with('\'') || token.ends_with('"') || token.ends_with('\'') {
        *expect_command = false;
        return Arc::clone(&styles.string);
    }

    if token.starts_with('$') || token.contains("=$") || token.starts_with("${") {
        *expect_command = false;
        return Arc::clone(&styles.variable);
    }

    if token.starts_with('-') && token.len() > 1 {
        *expect_command = false;
        return Arc::clone(&styles.option);
    }

    if is_bash_keyword(token) {
        *expect_command = true;
        return Arc::clone(&styles.keyword);
    }

    if *expect_command {
        *expect_command = false;
        return Arc::clone(&styles.command);
    }

    Arc::clone(&styles.args)
}

/// Split trailing `;`/`&`/`|` runs off a whitespace-delimited token so
/// attached separators (`-120;`, `'---';`) color as separators instead of
/// inheriting the word's option/string style. Redirections (`2>/dev/null`,
/// `2>&1`) end in word characters and are left intact.
fn split_trailing_command_operators(token: &str) -> Vec<&str> {
    let bytes = token.as_bytes();
    let mut end = bytes.len();
    while end > 0 && matches!(bytes[end - 1], b';' | b'&' | b'|') {
        end -= 1;
    }
    if end == 0 || end == bytes.len() {
        return vec![token];
    }
    vec![&token[..end], &token[end..]]
}

fn bash_segments(text: &str, styles: &ShellLineStyles, expect_command: bool) -> Vec<InlineSegment> {
    let mut segments = Vec::new();
    let mut command_expected = expect_command;
    for token in tokenize_preserve_whitespace(text) {
        if token.trim().is_empty() {
            segments.push(InlineSegment {
                text: token.to_string(),
                style: Arc::clone(&styles.output),
            });
            continue;
        }
        for part in split_trailing_command_operators(token) {
            segments.push(InlineSegment {
                text: part.to_string(),
                style: style_for_token(part, &mut command_expected, styles),
            });
        }
    }
    segments
}

pub fn shell_syntax_segments(text: &str, styles: &ShellLineStyles, expect_command: bool) -> Vec<InlineSegment> {
    let highlighted = syntax_highlight::highlight_line_to_anstyle_segments(
        text,
        Some("bash"),
        syntax_highlight::get_active_syntax_theme(),
        true,
    );
    shell_syntax_segments_with_highlighted(text, styles, expect_command, highlighted)
}

/// Prefer shell syntax highlighting only when it keeps token colors distinct.
///
/// A handful of syntax themes return one foreground color for a shell line.
/// In that case the semantic tokenizer provides more useful command, option,
/// and argument styling than accepting the uniform highlighter result.
pub(crate) fn shell_syntax_segments_with_highlighted(
    text: &str,
    styles: &ShellLineStyles,
    expect_command: bool,
    highlighted: Option<Vec<(AnsiStyle, String)>>,
) -> Vec<InlineSegment> {
    let semantic = bash_segments(text, styles, expect_command);
    let Some(highlighted) = highlighted else {
        return semantic;
    };

    if highlighted.is_empty() {
        return semantic;
    }

    let converted = highlighted
        .into_iter()
        .map(|(style, text)| InlineSegment {
            text,
            style: Arc::new(convert_style(style).merge_color(styles.args.color)),
        })
        .collect::<Vec<_>>();

    let converted_text = converted.iter().map(|segment| segment.text.as_str()).collect::<String>();
    if converted_text != text {
        return semantic;
    }

    let non_ws_count = semantic.iter().filter(|segment| !segment.text.trim().is_empty()).count();
    if non_ws_count > 1 {
        let mut first_colors: Option<(Option<AnsiColorEnum>, Option<AnsiColorEnum>)> = None;
        let mut has_distinct = false;
        for style in converted
            .iter()
            .filter(|segment| !segment.text.trim().is_empty())
            .map(|segment| segment.style.as_ref())
        {
            let colors = (style.color, style.bg_color);
            if let Some(seed) = first_colors {
                if colors != seed {
                    has_distinct = true;
                    break;
                }
            } else {
                first_colors = Some(colors);
            }
        }
        if !has_distinct {
            return semantic;
        }
    }

    converted
}

pub fn line_to_compact_segments(
    metadata: &vtcode_commons::ui_protocol::CompactActivityMetadata,
    styles: &ShellLineStyles,
) -> Vec<InlineSegment> {
    let segment =
        |text: &str, style: &Arc<InlineTextStyle>| InlineSegment { text: text.to_string(), style: Arc::clone(style) };
    // The suffix states a failure or warning in words; the verb carries its color.
    let palette = vtcode_commons::styling::ColorPalette::default();
    let status_color = match metadata.suffix.as_deref().and_then(|suffix| suffix.chars().next()) {
        Some('✗') => Some(palette.error),
        Some('⚠') => Some(palette.warning),
        _ => None,
    };
    let verb = status_color.map_or_else(
        || Arc::clone(&styles.verb),
        |color| Arc::new(InlineTextStyle { color: Some(color), ..InlineTextStyle::default() }),
    );
    // Must stay byte-identical with `display_text`.
    let sentence = metadata.sentence();
    let (lead, rest) = sentence.split_once(' ').unwrap_or((&sentence, ""));
    let mut segments = vec![
        segment("• ", &verb),
        segment(lead, &verb),
        segment(" ", &styles.output),
        segment(rest, &styles.count),
    ];
    if metadata.hidden_line_count > 0 {
        segments.push(InlineSegment {
            text: vtcode_commons::tool_headlines::line_count_suffix(metadata.hidden_line_count),
            style: Arc::clone(&styles.truncation),
        });
    }

    if let Some(suffix) = metadata.suffix.as_deref().filter(|s| !s.is_empty()) {
        segments.push(InlineSegment {
            text: " · ".to_string(),
            style: Arc::clone(&styles.truncation),
        });
        segments.push(InlineSegment {
            text: suffix.to_string(),
            style: Arc::clone(&styles.truncation),
        });
    }

    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_header_preserves_distinct_semantic_token_colors() {
        let styles = ShellLineStyles::new();
        let segments =
            shell_syntax_segments("find src/agent/runloop -maxdepth 3 -type f -name *.rs | sort", &styles, true);
        let option = segments
            .iter()
            .find(|segment| segment.text.contains("maxdepth"))
            .expect("option token");
        let command = segments
            .iter()
            .find(|segment| segment.text.contains("find"))
            .expect("command token");
        assert_ne!(option.style.color, command.style.color);
    }

    #[test]
    fn single_command_row_uses_count_form_like_grouped_rows() {
        // Compact rows render one count form for one or many commands; the
        // full pipeline stays in the review capture behind the row.
        let styles = ShellLineStyles::new();
        let meta = vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 1,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
            command: Some("grep -rn pattern docs | grep -v node_modules".into()),
            hidden_line_count: 0,
            suffix: None,
            review_anchor: None,
            review_anchors: vec![],
        };
        let segs = line_to_compact_segments(&meta, &styles);
        let text: String = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "• Ran a command");
        assert_eq!(text, meta.display_text(), "segments must match display_text");
        // Asymmetric: the plural form keeps working.
        let meta = vtcode_commons::ui_protocol::CompactActivityMetadata {
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 4, ..Default::default() },
            command: None,
            ..meta
        };
        let text: String = line_to_compact_segments(&meta, &styles)
            .iter()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(text, "• Ran 4 commands");
        assert_eq!(text, meta.display_text(), "segments must match display_text");
    }

    #[test]
    fn compact_row_count_form_carries_hidden_lines_and_suffix() {
        let styles = ShellLineStyles::new();
        let meta = vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 1,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
            command: Some("cargo check".into()),
            hidden_line_count: 3,
            suffix: Some("output retained".into()),
            review_anchor: Some(7),
            review_anchors: vec![7],
        };
        let text: String = line_to_compact_segments(&meta, &styles)
            .iter()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(text, "• Ran a command · +3 lines · output retained");
        assert_eq!(text, meta.display_text(), "segments must match display_text");
    }

    #[test]
    fn only_a_failure_or_warning_suffix_colors_the_compact_verb() {
        use anstyle::AnsiColor;

        let styles = ShellLineStyles::new();
        for (suffix, expected) in [
            (Some("✗ exit 1"), Some(AnsiColor::Red.into())),
            (Some("⚠ warnings"), Some(AnsiColor::Yellow.into())),
            (Some("output retained"), styles.verb.color),
            (None, styles.verb.color),
        ] {
            let meta = vtcode_commons::ui_protocol::CompactActivityMetadata {
                group_id: 1,
                facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
                command: None,
                hidden_line_count: 0,
                suffix: suffix.map(Into::into),
                review_anchor: None,
                review_anchors: Vec::new(),
            };
            let segments = line_to_compact_segments(&meta, &styles);
            let verb = segments.iter().find(|segment| segment.text == "Ran").expect("verb");
            assert_eq!(verb.style.color, expected, "{suffix:?}");
        }
    }

    #[test]
    fn grouped_has_no_single_command_highlight() {
        let styles = ShellLineStyles::new();
        let meta = vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 1,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 4, ..Default::default() },
            command: None,
            hidden_line_count: 10,
            suffix: Some("output retained".into()),
            review_anchor: Some(1),
            review_anchors: vec![1],
        };
        let segs = line_to_compact_segments(&meta, &styles);
        let text: String = segs.iter().map(|s| s.text.as_str()).collect();
        assert!(text.contains("4 commands"));
        assert!(text.contains("output retained"));
    }

    #[test]
    fn grouped_headers_stay_dimmed() {
        let styles = ShellLineStyles::new();
        for style in [&styles.count, &styles.verb] {
            assert!(style.effects.contains(Effects::DIMMED), "headers recede");
            assert!(!style.effects.contains(Effects::BOLD), "headers never shout");
        }
    }

    #[test]
    fn args_stay_bold_while_output_recedes() {
        let styles = ShellLineStyles::new();
        // Same themed body hue so light themes stay legible, but the input
        // side carries BOLD while captured output stays dimmed: the command
        // reads as input and the result reads as output.
        assert_eq!(styles.args.color, styles.output.color);
        assert!(styles.args.effects.contains(Effects::BOLD), "invoked args stay vivid so input differs from output");
        assert!(!styles.args.effects.contains(Effects::DIMMED), "args keep full body intensity");
        // Tree/continuation glyphs intentionally stay on the dimmed output
        // tone: they frame results, while only invoked args carry the vivid
        // input tone.
        assert_eq!(styles.glyph.color, styles.output.color, "result chrome recedes with output, not input args");
        assert!(!styles.glyph.effects.contains(Effects::BOLD), "glyphs do not borrow the vivid input emphasis");
    }

    #[test]
    fn attached_separator_splits_from_word_style() {
        let styles = ShellLineStyles::new();
        let segments = bash_segments("head -120; echo hi", &styles, true);
        let option = segments.iter().find(|s| s.text == "-120").expect("option part");
        let separator = segments.iter().find(|s| s.text == ";").expect("separator part");
        assert_eq!(option.style.color, styles.option.color);
        assert_eq!(separator.style.color, styles.separator.color);
        assert!(separator.style.effects.contains(Effects::DIMMED));
    }

    #[test]
    fn uniform_syntax_highlighting_uses_semantic_fallback() {
        let styles = ShellLineStyles::new();
        let highlighted_style = AnsiStyle::new().fg_color(Some(AnsiColorEnum::Ansi(AnsiColor::Cyan)));
        let highlighted = ["cargo", " ", "check", " ", "-p", " ", "vtcode"]
            .into_iter()
            .map(|text| (highlighted_style, text.to_string()))
            .collect();

        let segments =
            shell_syntax_segments_with_highlighted("cargo check -p vtcode", &styles, true, Some(highlighted));
        let command = segments.iter().find(|segment| segment.text == "cargo").expect("command token");
        let option = segments.iter().find(|segment| segment.text == "-p").expect("option token");

        assert_eq!(command.style.color, styles.command.color);
        assert_eq!(option.style.color, styles.option.color);
        assert_ne!(command.style.color, option.style.color);
    }

    #[test]
    fn a_mixed_row_draws_exactly_its_display_text() {
        use vtcode_commons::activity_summary::{ActivityFacts, FileTally};
        let read = |count, sole_name: Option<&str>| FileTally { count, sole_name: sole_name.map(Into::into) };
        for (facts, lead) in [
            (
                ActivityFacts {
                    commands: 2,
                    read: read(3, None),
                    searches: 1,
                    ..Default::default()
                },
                "Ran",
            ),
            (
                ActivityFacts {
                    read: read(1, Some("lib.rs")),
                    ..Default::default()
                },
                "Read",
            ),
            (ActivityFacts { searches: 2, ..Default::default() }, "Searched"),
        ] {
            let meta = vtcode_commons::ui_protocol::CompactActivityMetadata {
                group_id: 1,
                facts,
                command: None,
                hidden_line_count: 4,
                suffix: None,
                review_anchor: None,
                review_anchors: Vec::new(),
            };
            let segments = line_to_compact_segments(&meta, &ShellLineStyles::new());
            let text: String = segments.iter().map(|segment| segment.text.as_str()).collect();
            assert_eq!(text, meta.display_text());
            assert_eq!(segments[1].text, lead);
        }
    }
}
