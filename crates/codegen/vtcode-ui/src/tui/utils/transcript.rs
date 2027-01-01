use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

pub(crate) fn display_error(message: &str) {
    tracing::error!("{message}");
}

static QUOTED_PATH_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"`(?:file://|~/|/|\./|\.\./|[A-Za-z]:[\\/]|[A-Za-z0-9._-]+[\\/])[^`]+`|"(?:file://|~/|/|\./|\.\./|[A-Za-z]:[\\/]|[A-Za-z0-9._-]+[\\/])[^"]+"|'(?:file://|~/|/|\./|\.\./|[A-Za-z]:[\\/]|[A-Za-z0-9._-]+[\\/])[^']+'"#,
    )
    .expect("valid quoted transcript path regex")
});

/// Shared token scanners for transcript and markdown link detectors.
///
/// Both detectors first match quoted paths, then fall back to whitespace
/// tokens while skipping ranges already claimed by a quoted match. Per-match
/// building, extension policy, and filesystem resolution stay caller-owned.
///
/// These run over a whole message on every streamed update, so prose must not
/// reach the regex: every quoted form it accepts holds a path separator.
pub(crate) fn quoted_path_ranges(text: &str) -> impl Iterator<Item = Range<usize>> {
    text.contains(['/', '\\'])
        .then(|| QUOTED_PATH_PATTERN.find_iter(text).map(|found| found.range()))
        .into_iter()
        .flatten()
}

/// Byte ranges of the whitespace-separated tokens in `text`.
pub(crate) fn token_ranges(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut offset = 0;
    text.split_inclusive(char::is_whitespace).filter_map(move |piece| {
        let start = offset;
        offset += piece.len();
        let end = start + piece.trim_end().len();
        (start < end).then_some(start..end)
    })
}

/// Shared explicit path-syntax check for transcript and markdown link detectors.
///
/// Covers path prefixes (`./`, `../`, `/`, `~/`, `file://`), Windows drive
/// letters (`C:\`, `C:/`), and embedded separators. Extension policy, URL
/// rejection, and filesystem/workspace resolution stay caller-owned:
/// transcript favors recall + `is_file`, markdown favors precision via
/// allowlists with no fs access.
pub(crate) fn has_explicit_path_syntax(token: &str) -> bool {
    token.starts_with("./")
        || token.starts_with("../")
        || token.starts_with('/')
        || token.starts_with("~/")
        || token.starts_with("file://")
        // Windows drive letter (e.g. C:\ or C:/)
        || (token.len() >= 3
            && token.as_bytes()[0].is_ascii_alphabetic()
            && token.as_bytes()[1] == b':'
            && matches!(token.as_bytes()[2], b'\\' | b'/'))
        // Contains path separator
        || token.contains('/')
        || token.contains('\\')
}

/// Trim surrounding punctuation, retaining parenthesized source locations.
pub(crate) fn trim_transcript_token_bounds(token: &str) -> (usize, usize) {
    let mut start = 0usize;
    let mut end = token.len();

    while start < end {
        let Some(ch) = token[start..end].chars().next() else {
            break;
        };
        if matches!(ch, '(' | '[' | '{' | '<' | '"' | '\'' | '`') {
            start += ch.len_utf8();
        } else {
            break;
        }
    }

    while start < end {
        let Some(ch) = token[start..end].chars().next_back() else {
            break;
        };
        if matches!(ch, ')' | ']' | '}' | '>' | '"' | '\'' | '`' | ',' | ';' | '.' | '!' | '?') {
            // Preserve trailing ')' when it looks like a location suffix e.g. file.rs(10,5)
            if ch == ')' && location_paren_suffix_start(&token[start..end]).is_some() {
                break;
            }
            end -= ch.len_utf8();
        } else {
            break;
        }
    }

    (start, end)
}

fn location_paren_suffix_start(token: &str) -> Option<usize> {
    let paren_start = token.rfind('(')?;
    let inner = token[paren_start + 1..].strip_suffix(')')?;
    // Accept `(digits)` or `(digits,digits)` — reject empty or malformed like `(,)` `(10,,5)`
    let valid = !inner.is_empty()
        && !inner.starts_with(',')
        && !inner.ends_with(',')
        && !inner.contains(",,")
        && inner.chars().all(|c| c.is_ascii_digit() || c == ',');
    valid.then_some(paren_start)
}

/// A detected link and its byte range in the scanned text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkMatch<T> {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) target: T,
}

/// Links in `text` in order: quoted paths first, then the tokens they left
/// free. `resolve` sees each candidate without its surrounding punctuation.
pub(crate) fn detect_link_matches<T>(text: &str, resolve: impl Fn(&str) -> Option<T>) -> Vec<LinkMatch<T>> {
    let link_at = |range: Range<usize>| {
        let (from, to) = trim_transcript_token_bounds(&text[range.clone()]);
        let (start, end) = (range.start + from, range.start + to);
        (start < end)
            .then(|| resolve(&text[start..end]))?
            .map(|target| LinkMatch { start, end, target })
    };
    let mut matches: Vec<_> = quoted_path_ranges(text).filter_map(&link_at).collect();
    for token in token_ranges(text) {
        let taken = matches.iter().any(|link| token.start < link.end && token.end > link.start);
        if !taken {
            matches.extend(link_at(token));
        }
    }
    matches.sort_by_key(|link| link.start);
    matches
}

#[cfg(test)]
mod tests {
    use super::{
        QUOTED_PATH_PATTERN, has_explicit_path_syntax, quoted_path_ranges, token_ranges, trim_transcript_token_bounds,
    };

    #[test]
    fn candidate_ranges_match_the_patterns_they_replace() {
        let tokens = regex::Regex::new(r"\S+").expect("token pattern");
        for text in [
            "",
            "   ",
            "plain prose, no paths",
            "  lead\ttab\r\nline  trail ",
            "caf\u{e9}\u{a0}non\u{2003}breaking\u{3000}\u{4e2d}\u{6587}\u{85}next \u{200b}zero",
            "see `src/a b.rs` and \"C:\\Program Files\\x.rs\" or './my file.md'",
            "quoted `no separator` but src/main.rs",
        ] {
            assert_eq!(
                token_ranges(text).collect::<Vec<_>>(),
                tokens.find_iter(text).map(|found| found.range()).collect::<Vec<_>>(),
                "{text:?}"
            );
            assert_eq!(
                quoted_path_ranges(text).collect::<Vec<_>>(),
                QUOTED_PATH_PATTERN
                    .find_iter(text)
                    .map(|found| found.range())
                    .collect::<Vec<_>>(),
                "{text:?}"
            );
        }
    }

    #[test]
    fn explicit_path_syntax_covers_prefixes_drives_and_separators() {
        for token in [
            "./Cargo.toml",
            "../src/main.rs",
            "/etc/hosts",
            "~/notes.md",
            "file://src/main.rs",
            "C:\\Windows\\notepad.exe",
            "c:/src/main.rs",
            "src/main.rs",
            "src\\main.rs",
        ] {
            assert!(has_explicit_path_syntax(token), "explicit path: {token}");
        }
        for token in ["", "ordinary", "Cargo", "main.rs", ".rs", "3999:"] {
            assert!(!has_explicit_path_syntax(token), "not explicit syntax: {token:?}");
        }
    }

    #[test]
    fn token_bounds_preserve_unicode_and_valid_location_suffixes() {
        for (token, expected) in [
            ("[`src/日本.rs(10,5)`].", "src/日本.rs(10,5)"),
            ("(src/é.rs)", "src/é.rs"),
            ("\"src/é.rs(10)\",", "src/é.rs(10)"),
            ("src/é.rs(10,,5).", "src/é.rs(10,,5"),
            ("src/é.rs(,).", "src/é.rs("),
            ("src/é.rs().", "src/é.rs("),
            ("src/é.rs", "src/é.rs"),
            ("[``]", ""),
            ("", ""),
        ] {
            let (start, end) = trim_transcript_token_bounds(token);
            assert_eq!(&token[start..end], expected, "token: {token}");
        }
    }
}
