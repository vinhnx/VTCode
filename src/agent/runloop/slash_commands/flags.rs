//! Command lines that take `--flag value` and `--flag=value`.

use std::vec;

use vtcode_core::compaction::ManualCompactionOptions;
use vtcode_core::config::{ReasoningEffortLevel, VerbosityLevel};
use vtcode_core::review::{ReviewSpec, ReviewTarget, build_review_spec};

use super::dispatch::Reply;
use super::{CompactConversationCommand, SessionLogExportFormat};

pub(super) fn shell_split(args: &str) -> Result<Vec<String>, String> {
    shell_words::split(args).map_err(|error| format!("Failed to parse arguments: {error}"))
}

/// One word of a command line, split at the `=` of a flag.
struct Flag {
    name: String,
    value: Option<String>,
}

impl Flag {
    fn next(words: &mut vec::IntoIter<String>) -> Option<Self> {
        let word = words.next()?;
        Some(match word.split_once('=') {
            Some((name, value)) if word.starts_with('-') => Self {
                name: name.to_string(),
                value: Some(value.to_string()),
            },
            _ => Self { name: word, value: None },
        })
    }

    /// The text after `=`, or the next word.
    fn value(self, words: &mut vec::IntoIter<String>) -> Result<String, String> {
        self.value
            .or_else(|| words.next())
            .ok_or_else(|| format!("Missing value for {}", self.name))
    }

    fn parsed<T>(
        self,
        words: &mut vec::IntoIter<String>,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> Result<Option<T>, String> {
        let name = self.name.clone();
        let value = self.value(words)?;
        match parse(&value) {
            Some(parsed) => Ok(Some(parsed)),
            None => Err(format!("Invalid value for {name}: {value}")),
        }
    }
}

pub(super) fn parse_compact_command(args: &str) -> Result<CompactConversationCommand, String> {
    match args {
        "edit-prompt" => return Ok(CompactConversationCommand::EditDefaultPrompt),
        "reset-prompt" => return Ok(CompactConversationCommand::ResetDefaultPrompt),
        _ => {}
    }

    let mut words = shell_split(args)?.into_iter();
    let mut options = ManualCompactionOptions::default();
    let mut native_only = false;
    while let Some(flag) = Flag::next(&mut words) {
        match flag.name.as_str() {
            "--instructions" => options.instructions = Some(flag.value(&mut words)?),
            "--max-output-tokens" => {
                options.max_output_tokens = flag.parsed(&mut words, |value| value.parse().ok())?;
            }
            "--reasoning-effort" => {
                options.reasoning_effort = flag.parsed(&mut words, ReasoningEffortLevel::parse)?;
            }
            "--verbosity" => options.verbosity = flag.parsed(&mut words, VerbosityLevel::parse)?,
            "--native-only" => native_only = true,
            "--include" | "--store" | "--no-store" | "--service-tier" | "--prompt-cache-key" => {
                return Err(format!(
                    "`{}` is no longer supported by the unified `/compact` command. \
                     OpenAI-native server-side options are applied automatically when compacting \
                     against the native OpenAI API.",
                    flag.name
                ));
            }
            name => return Err(format!("Unknown option: {name}")),
        }
    }
    Ok(CompactConversationCommand::Run { options, native_only })
}

pub(super) fn parse_session_log_export_format(args: &str) -> Result<SessionLogExportFormat, Reply> {
    let args = args.to_ascii_lowercase();
    let format = args
        .strip_prefix("--format")
        .map_or(args.as_str(), |rest| rest.trim_start_matches(['=', ' ']));
    match format {
        "" if args.is_empty() => Ok(SessionLogExportFormat::Both),
        "json" => Ok(SessionLogExportFormat::Json),
        "markdown" | "md" => Ok(SessionLogExportFormat::Markdown),
        "html" => Ok(SessionLogExportFormat::Html),
        _ => Err(Reply::Usage),
    }
}

/// Parse `/review` input: command-line flags, a list of paths, or prose.
///
/// Prose must never become shell arguments: `Review the full diff ...` yields
/// `instructions` on the current diff, not `Files(["Review", "the", ...])`.
pub(super) fn parse_review_input(args: &str) -> Result<ReviewSpec, String> {
    let prose = |style| ReviewSpec {
        target: ReviewTarget::CurrentDiff,
        style,
        instructions: Some(args.to_string()),
    };
    let are_paths = |words: &[String]| {
        words
            .iter()
            .all(|word| !word.starts_with('-') && word.contains(['/', '\\', '.']))
    };

    let words = match shell_split(args) {
        Ok(words) => words,
        Err(error) if args.starts_with('-') => return Err(error),
        // An apostrophe in prose is not an open quote.
        Err(_) => return Ok(prose(None)),
    };
    if !args.starts_with('-') && !are_paths(&words) {
        return Ok(prose(None));
    }

    let (word_count, mut words) = (words.len(), words.into_iter());
    let (mut last_diff, mut target, mut style, mut files) = (false, None, None, Vec::new());
    while let Some(flag) = Flag::next(&mut words) {
        match flag.name.as_str() {
            "--last-diff" => last_diff = true,
            "--target" => target = Some(flag.value(&mut words)?),
            "--style" => style = Some(flag.value(&mut words)?),
            "--file" => files.push(flag.value(&mut words)?),
            name if !name.starts_with('-') => files.push(flag.name),
            // "--bogus review the diff" is prose, a lone "--bogus" is a typo.
            _ if word_count > 1 => return Ok(prose(None)),
            name => return Err(format!("Unknown option: {name}")),
        }
    }
    // `--style security Review the full diff ...`: these "files" are prose.
    if !are_paths(&files) {
        return Ok(prose(style));
    }
    build_review_spec(last_diff, target, files, style).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        CompactConversationCommand, SessionLogExportFormat, parse_compact_command, parse_review_input,
        parse_session_log_export_format,
    };
    use vtcode_core::compaction::ManualCompactionOptions;
    use vtcode_core::config::{ReasoningEffortLevel, VerbosityLevel};
    use vtcode_core::review::ReviewTarget;

    #[test]
    fn compact_defaults_to_automatic_run() {
        assert_eq!(
            parse_compact_command("").expect("compact command"),
            CompactConversationCommand::Run { options: Default::default(), native_only: false }
        );
    }

    #[test]
    fn compact_parses_prompt_subcommands() {
        assert_eq!(
            parse_compact_command("edit-prompt").expect("edit prompt"),
            CompactConversationCommand::EditDefaultPrompt
        );
        assert_eq!(
            parse_compact_command("reset-prompt").expect("reset prompt"),
            CompactConversationCommand::ResetDefaultPrompt
        );
    }

    #[test]
    fn compact_parses_direct_flags() {
        let parsed = parse_compact_command(
            "--instructions \"keep only decisions\" --max-output-tokens 128 --reasoning-effort minimal --verbosity high --native-only",
        )
        .expect("compact flags should parse");

        assert_eq!(
            parsed,
            CompactConversationCommand::Run {
                options: ManualCompactionOptions {
                    instructions: Some("keep only decisions".to_string()),
                    max_output_tokens: Some(128),
                    reasoning_effort: Some(ReasoningEffortLevel::Minimal),
                    verbosity: Some(VerbosityLevel::High),
                    ..ManualCompactionOptions::default()
                },
                native_only: true,
            }
        );
    }

    #[test]
    fn compact_parses_equals_form_flags() {
        let parsed = parse_compact_command(
            "--instructions=keep-decisions --max-output-tokens=64 --reasoning-effort=minimal --verbosity=high",
        )
        .expect("compact equals-form flags should parse");

        assert_eq!(
            parsed,
            CompactConversationCommand::Run {
                options: ManualCompactionOptions {
                    instructions: Some("keep-decisions".to_string()),
                    max_output_tokens: Some(64),
                    reasoning_effort: Some(ReasoningEffortLevel::Minimal),
                    verbosity: Some(VerbosityLevel::High),
                    ..ManualCompactionOptions::default()
                },
                native_only: false,
            }
        );
    }

    #[test]
    fn compact_rejects_invalid_flags() {
        parse_compact_command("--max-output-tokens nope").unwrap_err();
        parse_compact_command("--reasoning-effort absurd").unwrap_err();
        parse_compact_command("--verbosity louder").unwrap_err();
        parse_compact_command("--bogus-flag").unwrap_err();
    }

    #[test]
    fn compact_rejects_dropped_openai_only_flags() {
        for dropped in [
            "--include reasoning.encrypted_content",
            "--store",
            "--no-store",
            "--service-tier priority",
            "--prompt-cache-key lineage-1",
        ] {
            let err = parse_compact_command(dropped).unwrap_err();
            assert!(err.contains("no longer supported"), "expected deprecation message for `{dropped}`, got: {err}");
        }
    }

    #[test]
    fn share_log_defaults_to_json_and_html() {
        assert_eq!(parse_session_log_export_format("").expect("format"), SessionLogExportFormat::Both);
    }

    #[test]
    fn share_log_supports_markdown_aliases() {
        assert_eq!(parse_session_log_export_format("markdown").expect("format"), SessionLogExportFormat::Markdown);
        assert_eq!(parse_session_log_export_format("md").expect("format"), SessionLogExportFormat::Markdown);
        assert_eq!(parse_session_log_export_format("--format=md").expect("format"), SessionLogExportFormat::Markdown);
        assert_eq!(
            parse_session_log_export_format("--format markdown").expect("format"),
            SessionLogExportFormat::Markdown
        );
    }

    #[test]
    fn share_log_supports_html() {
        assert_eq!(parse_session_log_export_format("html").expect("format"), SessionLogExportFormat::Html);
        assert_eq!(parse_session_log_export_format("--format=html").expect("format"), SessionLogExportFormat::Html);
    }

    #[test]
    fn share_log_rejects_unknown_format() {
        parse_session_log_export_format("xml").unwrap_err();
    }

    #[test]
    fn review_defaults_to_current_diff() {
        let spec = parse_review_input("").expect("review spec");
        assert!(matches!(spec.target, ReviewTarget::CurrentDiff));
        assert_eq!(spec.style, None);
    }

    #[test]
    fn review_parses_target_and_style() {
        let spec = parse_review_input("--target HEAD~1..HEAD --style security").expect("spec");
        assert!(matches!(spec.target, ReviewTarget::Custom(ref value) if value == "HEAD~1..HEAD"));
        assert_eq!(spec.style.as_deref(), Some("security"));
    }

    #[test]
    fn review_accepts_file_flag() {
        let spec = parse_review_input("--file src/main.rs").expect("spec");
        assert!(matches!(spec.target, ReviewTarget::Files(ref files) if files == &["src/main.rs".to_string()]));
    }

    #[test]
    fn review_accepts_multiple_positional_files() {
        let spec = parse_review_input("src/main.rs src/lib.rs").expect("spec");
        assert!(
            matches!(spec.target, ReviewTarget::Files(ref files) if files == &["src/main.rs".to_string(), "src/lib.rs".to_string()])
        );
        assert_eq!(spec.style, None);
    }

    #[test]
    fn review_rejects_conflicting_target_selectors() {
        let err =
            parse_review_input("--last-diff --target HEAD~1..HEAD").expect_err("conflicting selectors should fail");
        assert!(err.contains("--last-diff"));
    }

    #[test]
    fn review_rejects_missing_target_value() {
        let err = parse_review_input("--target").expect_err("missing value should fail");
        assert!(err.contains("Missing value"));
    }

    #[test]
    fn review_rejects_unknown_flag() {
        let err = parse_review_input("--bogus").expect_err("unknown flag should fail");
        assert!(err.contains("Unknown option"));
    }

    #[test]
    fn review_input_treats_prose_as_instructions_not_files() {
        let spec = parse_review_input("Review the full diff and nearby code for correctness, regressions")
            .expect("prose should parse");
        assert!(matches!(spec.target, ReviewTarget::CurrentDiff));
        assert_eq!(
            spec.instructions.as_deref(),
            Some("Review the full diff and nearby code for correctness, regressions")
        );
    }

    #[test]
    fn review_input_treats_bare_bogus_prose_as_instructions() {
        // Asymmetric counterpart: same unknown flag with prose falls back to NL,
        // while the bare flag above still errors in strict parsing.
        let spec = parse_review_input("--bogus review the full diff").expect("prose should parse");
        assert!(matches!(spec.target, ReviewTarget::CurrentDiff));
        assert!(spec.instructions.as_deref() == Some("--bogus review the full diff"));
    }

    #[test]
    fn review_input_keeps_short_file_lists_as_cli() {
        let spec = parse_review_input("src/main.rs src/lib.rs").expect("files should parse");
        assert!(
            matches!(spec.target, ReviewTarget::Files(ref files) if files == &["src/main.rs".to_string(), "src/lib.rs".to_string()])
        );
        assert_eq!(spec.instructions, None);
    }

    #[test]
    fn review_input_keeps_long_file_lists_as_cli() {
        // Regression: the file list must not be capped; five paths are still
        // a target, not prose, and must not fall back to the current diff.
        let spec = parse_review_input("a.rs b.rs c.rs d.rs e.rs").expect("long file list should parse");
        assert!(matches!(spec.target, ReviewTarget::Files(ref files) if files.len() == 5));
        assert_eq!(spec.instructions, None);
    }

    #[test]
    fn review_input_keeps_flags_as_cli_and_prose_with_flags_as_instructions() {
        let cli = parse_review_input("--target HEAD~1..HEAD --style security").expect("flags should parse");
        assert!(matches!(cli.target, ReviewTarget::Custom(ref value) if value == "HEAD~1..HEAD"));
        assert_eq!(cli.instructions, None);

        let mixed =
            parse_review_input("--style security Review the full diff for regressions").expect("mixed should parse");
        assert!(matches!(mixed.target, ReviewTarget::CurrentDiff));
        assert_eq!(mixed.style.as_deref(), Some("security"));
        assert!(mixed.instructions.as_deref() == Some("--style security Review the full diff for regressions"));
    }
}
