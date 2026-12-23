//! Utilities for parsing @ symbol patterns in user input
//!
//! [`find_at_patterns`] reads finished prompts; [`file_reference_at`] finds the
//! reference being typed, which opens the `@` file picker. The CLI and the
//! desktop app share both, so a token means the same thing on either surface.

use std::ops::Range;

use regex::Regex;
use std::sync::LazyLock;

/// Regex to match @ followed by a potential file path or URL
/// Handles both quoted paths (with spaces) and unquoted paths
#[allow(
    clippy::panic,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
static AT_PATTERN_REGEX: LazyLock<Regex> =
    LazyLock::new(|| match Regex::new(r#"@(?:\"([^\"]+)\"|'([^']+)'|([^\s"'\[\](){}<>|\\^`]+))"#) {
        Ok(regex) => regex,
        Err(error) => panic!("Failed to compile @ pattern regex: {error}"),
    });

/// A parsed match of an @ pattern
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtPatternMatch<'a> {
    /// The full text of the match (e.g., "@file.txt")
    pub full_match: &'a str,
    /// The extracted path or URL part (e.g., "file.txt")
    pub path: &'a str,
    /// Start position in the original string
    pub start: usize,
    /// End position in the original string
    pub end: usize,
}

/// Find all @ patterns in the given text
pub fn find_at_patterns(text: &str) -> Vec<AtPatternMatch<'_>> {
    AT_PATTERN_REGEX
        .captures_iter(text)
        .filter_map(|cap| {
            let full_match = cap.get(0)?;
            let path_part = cap.get(1).or_else(|| cap.get(2)).or_else(|| cap.get(3))?;

            Some(AtPatternMatch {
                full_match: full_match.as_str(),
                path: path_part.as_str(),
                start: full_match.start(),
                end: full_match.end(),
            })
        })
        .collect()
}

/// The `@` reference that [`find_at_patterns`] reads back as `path`, quoted
/// when needed. `None` when no quoting can represent the path.
#[must_use]
pub fn file_mention_token(path: &str) -> Option<String> {
    if path.chars().any(char::is_control) {
        return None;
    }
    let needs_quotes = path.chars().any(|character| {
        character.is_whitespace()
            || matches!(character, '"' | '\'' | '[' | ']' | '(' | ')' | '{' | '}' | '<' | '>' | '|' | '\\' | '^' | '`')
    });
    if !needs_quotes {
        return Some(format!("@{path}"));
    }
    let quote = if !path.contains('"') {
        '"'
    } else if !path.contains('\'') {
        '\''
    } else {
        return None;
    };
    Some(format!("@{quote}{path}{quote}"))
}

/// Commands whose `@scope/name` arguments are package specifiers, not files.
const PACKAGE_MANAGERS: [&str; 5] = ["npm", "npx", "yarn", "pnpm", "bun"];

/// Whether a package manager is named before byte offset `at_pos`, so an `@`
/// there may start a package scope.
fn is_package_manager_context(input: &str, at_pos: usize) -> bool {
    input
        .get(..at_pos)
        .is_some_and(|before| before.split_whitespace().any(|word| PACKAGE_MANAGERS.contains(&word)))
}

/// Byte range of the `@` file reference under `cursor`, including its `@`.
///
/// The token must start at whitespace or the start of the input, so
/// `user@example.com` is not a reference. Package specifiers (`@types/node`
/// after `npm install`, `@scope/pkg@1.0.0`) are not references either. A bare
/// `@` is, and opens the picker unfiltered.
#[must_use]
pub fn file_reference_at(input: &str, cursor: usize) -> Option<Range<usize>> {
    let (before, after) = input.split_at_checked(cursor)?;
    let start = before.trim_end_matches(|ch: char| !ch.is_whitespace()).len();
    let end = cursor + after.find(char::is_whitespace).unwrap_or(after.len());
    let reference = input.get(start..end)?.strip_prefix('@')?;
    looks_like_file_path(reference, is_package_manager_context(input, start)).then_some(start..end)
}

/// Whether `reference` (without its `@`) reads as a path, not a package.
fn looks_like_file_path(reference: &str, in_package_command: bool) -> bool {
    if reference.is_empty() {
        return true;
    }
    if let Some((_, suffix)) = reference.rsplit_once('@') {
        // `icon@2x.png` is a file; `pkg@1.0.0` and `pkg@latest` are versions.
        return !in_package_command && suffix.contains('.') && suffix.contains(|ch: char| ch.is_ascii_alphabetic());
    }
    !in_package_command || is_explicit_path(reference)
}

/// Whether `reference` could not be a bare package name: it is rooted, or has
/// a dot (`./x`, `../x`, `main.rs`).
fn is_explicit_path(reference: &str) -> bool {
    reference.contains('.')
        || reference.starts_with('/')
        || reference.starts_with("~/")
        || matches!(reference.as_bytes(), [_, b':', b'\\' | b'/', ..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference under `cursor`, without its `@`.
    fn reference(input: &str, cursor: usize) -> Option<&str> {
        input.get(file_reference_at(input, cursor)?)?.strip_prefix('@')
    }

    #[test]
    fn reference_covers_the_whole_token_from_any_cursor_inside_it() {
        let input = "check @src/main.rs for errors";
        for cursor in [6, 7, 12, 18] {
            assert_eq!(file_reference_at(input, cursor), Some(6..18), "cursor {cursor}");
        }
        for cursor in [5, 19, 29] {
            assert_eq!(file_reference_at(input, cursor), None, "cursor {cursor}");
        }
        assert_eq!(reference("@", 1), Some(""), "a bare @ opens the picker");
    }

    #[test]
    fn reference_accepts_paths_and_bare_names() {
        for path in [
            "./src/Button.tsx",
            "/etc/config.txt",
            "files",
            "icons/icon@2x.png",
            "docs/tệp.md",
        ] {
            let input = format!("see @{path}");
            assert_eq!(reference(&input, input.len()), Some(path));
        }
    }

    #[test]
    fn reference_rejects_plain_words_emails_and_bad_cursors() {
        assert_eq!(reference("write a function", 7), None);
        for cursor in [3, 4, 7] {
            assert_eq!(reference("foo@bar", cursor), None, "cursor {cursor}");
        }
        assert_eq!(reference("@a", 3), None, "past the end");
        assert_eq!(reference("@é", 2), None, "inside a character");
    }

    #[test]
    fn unicode_whitespace_bounds_a_reference() {
        let input = "xem\u{a0}@src/main.rs\u{3000}nhé";
        assert_eq!(reference(input, input.find("main").expect("path present")), Some("src/main.rs"));
    }

    #[test]
    fn reference_rejects_package_specifiers() {
        for input in [
            "bunx @openai/codex@latest",
            "bun install @scope/package@1.0.0",
            "bun add @types",
            "yarn add @babel/core",
            "pnpm install @vitejs/plugin-vue",
            "npx @angular/cli",
            "please run npm install @types/node",
            "add @scope/package@1.0.0",
        ] {
            let at = input.find('@').expect("@ present");
            for cursor in [at, at + 3, input.len()] {
                assert_eq!(reference(input, cursor), None, "{input:?} at {cursor}");
            }
        }
    }

    #[test]
    fn package_commands_still_allow_explicit_paths() {
        for (input, expected) in [
            ("npm install @src/main.rs", Some("src/main.rs")),
            ("npm install @/tmp/pkg", Some("/tmp/pkg")),
            ("npm install @src", None),
            ("npmrc notes in @src", Some("src")),
        ] {
            assert_eq!(reference(input, input.len()), expected, "{input:?}");
        }
    }

    #[test]
    fn file_mentions_quote_paths_for_the_cli_reference_parser() {
        assert_eq!(file_mention_token("src/main.rs").as_deref(), Some("@src/main.rs"));
        assert_eq!(file_mention_token("docs/guide notes.md").as_deref(), Some("@\"docs/guide notes.md\""));
        assert_eq!(file_mention_token("docs/guide's notes.md").as_deref(), Some("@\"docs/guide's notes.md\""));
        assert_eq!(file_mention_token("docs/guide\"s notes.md").as_deref(), Some("@'docs/guide\"s notes.md'"));
        assert!(file_mention_token("docs/a'\"b notes.md").is_none());
        assert!(file_mention_token("docs/line\nbreak.md").is_none());

        for path in [
            "src/main.rs",
            "docs/guide notes.md",
            "docs/guide's notes.md",
            "docs/guide\"s notes.md",
        ] {
            let mention = file_mention_token(path).expect("the path has representable CLI mention syntax");
            let parsed = find_at_patterns(&mention);
            assert_eq!(parsed.first().map(|reference| reference.path), Some(path));
        }
    }
}
