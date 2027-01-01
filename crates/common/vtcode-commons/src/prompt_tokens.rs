//! Prompt tokens decorated by the terminal and desktop composers: slash
//! commands, `@` references and inline code. Each shell supplies the styles.

use std::ops::Range;

/// Token type for syntax highlighting in the input field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputTokenKind {
    Normal,
    SlashCommand,
    AgentReference,
    FileReference,
    InlineCode,
}

/// A contiguous range of characters sharing the same token kind.
pub struct InputToken {
    pub kind: InputTokenKind,
    /// Start char index (inclusive).
    pub start: usize,
    /// End char index (exclusive).
    pub end: usize,
}

/// Tokenize prompt text. Tokens are contiguous and cover the whole text.
#[must_use]
pub fn tokenize_input(content: &str) -> Vec<InputToken> {
    let chars: Vec<char> = content.chars().collect();
    let mut kinds = vec![InputTokenKind::Normal; chars.len()];

    // Commands and references are whole whitespace-separated words.
    let mut start = 0;
    for word in chars.split(|ch| ch.is_whitespace()) {
        let end = start + word.len();
        mark(&mut kinds, start..end, word_kind(word));
        start = end + 1;
    }
    // A code span may cross words, and it wins over them.
    for span in inline_code_spans(&chars) {
        mark(&mut kinds, span, InputTokenKind::InlineCode);
    }

    let mut start = 0;
    kinds
        .chunk_by(|left, right| left == right)
        .filter_map(|run| {
            let end = start + run.len();
            let token = InputToken { kind: *run.first()?, start, end };
            start = end;
            Some(token)
        })
        .collect()
}

fn mark(kinds: &mut [InputTokenKind], range: Range<usize>, kind: InputTokenKind) {
    if let Some(slots) = kinds.get_mut(range) {
        slots.fill(kind);
    }
}

fn word_kind(word: &[char]) -> InputTokenKind {
    match word {
        ['/', next, ..] if next.is_alphanumeric() => InputTokenKind::SlashCommand,
        ['@', 'a', 'g', 'e', 'n', 't', '-', ..] => InputTokenKind::AgentReference,
        ['@', _, ..] => InputTokenKind::FileReference,
        _ => InputTokenKind::Normal,
    }
}

/// Spans between backtick runs of equal length, delimiters included. A run
/// without a partner is ordinary text.
fn inline_code_spans(chars: &[char]) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let mut start = 0;
    for run in chars.chunk_by(|left, right| (*left == '`') == (*right == '`')) {
        let end = start + run.len();
        if run.first() == Some(&'`') {
            runs.push(start..end);
        }
        start = end;
    }

    let mut spans = Vec::new();
    let mut rest = runs.as_slice();
    while let Some((open, following)) = rest.split_first() {
        rest = following;
        if let Some(close) = following.iter().position(|run| run.len() == open.len())
            && let Some((closing, after)) = following.get(close..).and_then(<[_]>::split_first)
        {
            spans.push(open.start..closing.end);
            rest = after;
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decorated(text: &str) -> Vec<(InputTokenKind, String)> {
        let chars: Vec<char> = text.chars().collect();
        let tokens = tokenize_input(text);
        assert_eq!(tokens.iter().map(|token| token.end - token.start).sum::<usize>(), chars.len());
        tokens
            .into_iter()
            .filter(|token| token.kind != InputTokenKind::Normal)
            .map(|token| (token.kind, chars[token.start..token.end].iter().collect()))
            .collect()
    }

    #[test]
    fn words_and_code_spans_get_their_kind() {
        use InputTokenKind::{AgentReference, FileReference, InlineCode, SlashCommand};
        for (text, expected) in [
            ("", vec![]),
            ("a/b x@y / @ //", vec![]),
            (
                "/model @agent-x\t@é.rs",
                vec![
                    (SlashCommand, "/model"),
                    (AgentReference, "@agent-x"),
                    (FileReference, "@é.rs"),
                ],
            ),
            ("a `/b @c` d", vec![(InlineCode, "`/b @c`")]),
            ("``a ` b`` `", vec![(InlineCode, "``a ` b``")]),
            ("` ``x``", vec![(InlineCode, "``x``")]),
            ("```a``", vec![]),
        ] {
            let expected: Vec<_> = expected.into_iter().map(|(kind, text)| (kind, text.to_string())).collect();
            assert_eq!(decorated(text), expected, "{text:?}");
        }
    }
}
