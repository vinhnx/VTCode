//! Which bytes of a script the shell acts on, and which are only data.
//!
//! Both preflight scanners read scripts through [`scan`], so they cannot
//! disagree about quotes, comments, or heredocs. Where shells differ, or the
//! text is too unusual to follow, the scan stops with [`LiveText::Ambiguous`]
//! and the caller must treat everything after that point as live.

use std::ops::{ControlFlow, Range};

use super::segments::SubstitutionKind;

/// One step of a script, in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LiveText {
    /// A command substitution the shell performs, with its byte offset.
    Substitution(SubstitutionKind, usize),
    /// Another `$` inside double quotes or an expanding heredoc body, with its offset.
    QuotedDollar(usize),
    /// An unquoted, unescaped byte.
    Plain(usize, u8),
    /// An unquoted byte after a backslash.
    Escaped(u8),
    /// The bodies announced on the line that ends at `newline`.
    HeredocBodies {
        newline: usize,
        end: usize,
        all_literal: bool,
    },
    /// From this offset on, quoting can no longer be followed.
    Ambiguous(usize),
}

/// Deepest parentheses that are followed inside `$((`.
const MAX_ARITHMETIC_DEPTH: usize = 32;

struct Heredoc {
    delimiter: Vec<u8>,
    /// A quoted delimiter turns off expansion in the body.
    literal: bool,
    strip_tabs: bool,
}

/// First command substitution the shell would perform. After an ambiguous
/// point every substitution counts, whatever quotes surround it.
pub(crate) fn find_command_substitution(script: &str) -> Option<(SubstitutionKind, usize)> {
    let mut found = None;
    scan(script, |event| {
        match event {
            LiveText::Substitution(kind, at) => found = Some((kind, at)),
            LiveText::Ambiguous(from) => {
                found = substitution_after(script, from);
            }
            _ => return ControlFlow::Continue(()),
        }
        ControlFlow::Break(())
    });
    found
}

/// First substitution from `from` on, whatever quotes surround it.
pub(super) fn substitution_after(script: &str, from: usize) -> Option<(SubstitutionKind, usize)> {
    (from..script.len()).find_map(|at| Some((substitution_at(script.as_bytes(), at)?, at)))
}

/// Whether the shell expands anything, or the script cannot be followed.
pub(super) fn has_live_expansion(script: &str) -> bool {
    let mut found = false;
    scan(script, |event| {
        found = match event {
            LiveText::Substitution(..) | LiveText::QuotedDollar(_) | LiveText::Escaped(_) | LiveText::Ambiguous(_) => {
                true
            }
            LiveText::Plain(at, b'(') => !starts_command_group(script.as_bytes(), at),
            LiveText::Plain(_, byte) => is_expansion_byte(byte),
            LiveText::HeredocBodies { .. } => false,
        };
        if found {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    found
}

/// Bytes that make an unquoted word depend on expansion.
fn is_expansion_byte(byte: u8) -> bool {
    matches!(byte, b'\\' | b'$' | b'`' | b'{' | b'}' | b'*' | b'?' | b'[' | b']')
}

/// Whether the `(` at `at` stands where a command can, or directly after `<` or
/// `>`. Anywhere else zsh reads a glob, whose qualifiers can run code: `.(e:id:)`.
pub(super) fn starts_command_group(bytes: &[u8], at: usize) -> bool {
    let mut before = &bytes[..at];
    // The shell removes a backslash and newline before it reads tokens.
    while let Some(joined) = before.strip_suffix(b"\\\n") {
        before = joined;
    }
    if matches!(before.last(), Some(b'<' | b'>')) {
        return true;
    }
    before
        .iter()
        .rfind(|byte| !matches!(byte, b' ' | b'\t'))
        .is_none_or(|byte| matches!(byte, b';' | b'&' | b'|' | b'(' | b'\n'))
}

/// Report the live text of `script` until it ends, `visit` breaks, or the
/// script becomes ambiguous.
pub(super) fn scan(script: &str, mut visit: impl FnMut(LiveText) -> ControlFlow<()>) {
    let _stopped = scan_events(script.as_bytes(), &mut visit);
}

fn scan_events(bytes: &[u8], visit: &mut impl FnMut(LiveText) -> ControlFlow<()>) -> ControlFlow<()> {
    let mut at = 0;
    let mut in_double_quote = false;
    // Closing bytes of the expansions open inside the current double quotes.
    let mut quoted_closers: Vec<u8> = Vec::new();
    let mut in_comment = false;
    // `#` starts a comment only here.
    let mut at_word_start = true;
    // Unescaped `$` directly before this byte: an odd count makes `'` ANSI-C.
    let mut dollars = 0usize;
    // Whether the current word holds a `$`, so that `[` may be a subscript.
    let mut word_expands = false;
    // Closing bytes of open `((`, `[`, and `${`, where `<<` can be a shift.
    let mut closers: Vec<u8> = Vec::new();
    // Depth of `closers` around the outermost arithmetic, `${`, or subscript.
    // Shells differ there on whether single quotes stop expansion.
    let mut unclear_quotes: Option<usize> = None;
    let mut heredocs: Vec<Heredoc> = Vec::new();
    let mut unclear_heredoc = false;

    while let Some(&byte) = bytes.get(at) {
        if let Some(kind) = substitution_at(bytes, at) {
            visit(LiveText::Substitution(kind, at))?;
        }
        if in_double_quote {
            match byte {
                b'\\' => at += 1,
                b'"' if quoted_closers.is_empty() => in_double_quote = false,
                // Such a quote can close the outer one, nest, or be plain text.
                b'"' | b'\'' if !quoted_closers.is_empty() => {
                    let Some(end) = plain_quote_end(bytes, at) else {
                        return visit(LiveText::Ambiguous(at));
                    };
                    at = end;
                    continue;
                }
                b'$' => {
                    visit(LiveText::QuotedDollar(at))?;
                    if let Some((close, opener)) = expansion_opener(bytes, at) {
                        quoted_closers.extend(close);
                        at = opener;
                    }
                }
                _ => track_nesting(&mut quoted_closers, byte),
            }
            at += 1;
            continue;
        }
        if in_comment && byte != b'\n' {
            visit(LiveText::Plain(at, byte))?;
            at += 1;
            continue;
        }
        if byte == b'\\' {
            // An escaped newline disappears, so the word around it goes on.
            if let Some(&escaped) = bytes.get(at + 1)
                && escaped != b'\n'
            {
                visit(LiveText::Escaped(escaped))?;
                at_word_start = false;
                dollars = 0;
            }
            at += 2;
            continue;
        }

        let word_started_here = at_word_start;
        let after_dollar = dollars % 2 == 1;
        at_word_start = is_word_boundary(byte);
        dollars = if byte == b'$' { dollars + 1 } else { 0 };
        word_expands = byte == b'$' || (word_expands && !word_started_here);
        match byte {
            b'\'' if unclear_quotes.is_some() => {
                let Some(end) = plain_quote_end(bytes, at) else {
                    return visit(LiveText::Ambiguous(at));
                };
                at = end;
                continue;
            }
            b'\'' => {
                let Some(end) = single_quoted_end(bytes, at + 1, after_dollar) else {
                    return visit(LiveText::Ambiguous(at));
                };
                at = end;
                continue;
            }
            b'"' => in_double_quote = true,
            b'#' if word_started_here => {
                // `((` may turn out to be two subshells, which allow comments.
                if !closers.is_empty() {
                    return visit(LiveText::Ambiguous(at));
                }
                in_comment = true;
            }
            b'(' if bytes.get(skip_continuations(bytes, at + 1)) == Some(&b'(') => {
                unclear_quotes = unclear_quotes.or(Some(closers.len()));
                closers.push(b')');
            }
            b'(' if !closers.is_empty() => closers.push(b')'),
            b'[' => {
                if word_expands {
                    unclear_quotes = unclear_quotes.or(Some(closers.len()));
                }
                closers.push(b']');
            }
            b'{' if after_dollar => {
                unclear_quotes = unclear_quotes.or(Some(closers.len()));
                closers.push(b'}');
            }
            _ if closers.last() == Some(&byte) => {
                let _closed = closers.pop();
                unclear_quotes = unclear_quotes.filter(|depth| closers.len() > *depth);
            }
            b'<' if bytes[at..].starts_with(b"<<<") => {
                at += 3;
                continue;
            }
            b'<' if bytes[at..].starts_with(b"<<") => {
                match heredoc_opener(bytes, at + 2) {
                    Some((heredoc, end)) if closers.is_empty() => {
                        heredocs.push(heredoc);
                        at_word_start = false;
                        at = end;
                        continue;
                    }
                    _ => unclear_heredoc = true,
                }
                at += 2;
                continue;
            }
            b'<' if skip_continuations(bytes, at + 1) != at + 1 => unclear_heredoc = true,
            b'\n' => {
                in_comment = false;
                let body = at + 1;
                if unclear_heredoc || (!heredocs.is_empty() && !closers.is_empty()) {
                    return visit(LiveText::Ambiguous(body));
                }
                if !heredocs.is_empty() {
                    let all_literal = heredocs.iter().all(|heredoc| heredoc.literal);
                    let mut end = body;
                    for heredoc in heredocs.drain(..) {
                        let Some(range) = heredoc_body(bytes, end, &heredoc) else {
                            return visit(LiveText::Ambiguous(end));
                        };
                        end = range.end;
                        if !heredoc.literal {
                            visit_expanding_body(bytes, range, visit)?;
                        }
                    }
                    visit(LiveText::HeredocBodies { newline: at, end, all_literal })?;
                    at = end;
                    continue;
                }
            }
            _ => {}
        }
        visit(LiveText::Plain(at, byte))?;
        at += 1;
    }
    ControlFlow::Continue(())
}

/// Whether a substitution starts at `at`. The scan goes on inside arithmetic,
/// so a nested substitution is reported at its own offset.
fn substitution_at(bytes: &[u8], at: usize) -> Option<SubstitutionKind> {
    match bytes.get(at)? {
        b'`' => Some(SubstitutionKind::Backtick),
        b'$' => {
            let open = skip_continuations(bytes, at + 1);
            let inner = skip_continuations(bytes, open + 1);
            match bytes.get(open)? {
                b'(' => (!is_arithmetic(bytes, inner)).then_some(SubstitutionKind::DollarParen),
                // Bash 5.3 runs `${ command; }` and `${| command; }`.
                b'{' => matches!(bytes.get(inner), Some(b' ' | b'\t' | b'\n' | b'|'))
                    .then_some(SubstitutionKind::DollarBrace),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether the second `(` of a `$((` is at `open` and `))` closes it. Otherwise
/// a subshell starts a command substitution, as in `$((date) )`. Quotes or a
/// comment that could hide the end count against arithmetic.
fn is_arithmetic(bytes: &[u8], open: usize) -> bool {
    if bytes.get(open) != Some(&b'(') {
        return false;
    }
    let mut depth = 0usize;
    let mut at = open;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            // The limit keeps deeply nested input from being read over and over.
            b'(' if depth == MAX_ARITHMETIC_DEPTH => return false,
            b'(' => depth += 1,
            b')' if depth == 1 => return bytes.get(skip_continuations(bytes, at + 1)) == Some(&b')'),
            b')' => depth -= 1,
            b'\'' | b'"' => {
                let text = &bytes[at + 1..];
                let Some(length) = text.iter().position(|other| *other == byte) else {
                    return false;
                };
                if text[..length].iter().any(|byte| b"()'\"\\".contains(byte)) {
                    return false;
                }
                at += length + 1;
            }
            b'\\' if bytes.get(at + 1) != Some(&b'\n') => return false,
            b'#' if is_word_boundary(bytes[at - 1]) => return false,
            _ => {}
        }
        at += 1;
    }
    false
}

/// Closing bytes of the `${`, `$[`, or `$((` that starts at `at`, and the offset
/// of its last byte.
fn expansion_opener(bytes: &[u8], at: usize) -> Option<(&'static [u8], usize)> {
    let open = skip_continuations(bytes, at + 1);
    match bytes.get(open)? {
        b'{' => Some((b"}", open)),
        b'[' => Some((b"]", open)),
        b'(' => {
            let second = skip_continuations(bytes, open + 1);
            (bytes.get(second) == Some(&b'(')).then_some((b"))", second))
        }
        _ => None,
    }
}

/// Follow `byte` inside the innermost expansion of `closers`.
fn track_nesting(closers: &mut Vec<u8>, byte: u8) {
    match (closers.last(), byte) {
        (Some(b'}'), b'{') | (Some(b']'), b'[') | (Some(b')'), b'(') => closers.extend_from_within(closers.len() - 1..),
        (Some(close), _) if *close == byte => {
            let _closed = closers.pop();
        }
        _ => {}
    }
}

/// Offset after the quoted text that starts at `at`, when that text is so plain
/// that the script reads the same whether or not its quotes count.
fn plain_quote_end(bytes: &[u8], at: usize) -> Option<usize> {
    let quote = bytes.get(at)?;
    let text = bytes.get(at + 1..)?;
    let length = text.iter().position(|byte| byte == quote)?;
    let text = &text[..length];
    text.iter()
        .enumerate()
        .all(|(index, byte)| match byte {
            // A simple variable. A `$` before anything else can open an
            // expansion or, before the closing quote, an ANSI-C string.
            b'$' => text
                .get(index + 1)
                .is_some_and(|next| next.is_ascii_alphanumeric() || *next == b'_'),
            _ => byte.is_ascii_alphanumeric() || b" _-./,:%+=@!~^*?".contains(byte),
        })
        .then_some(at + length + 2)
}

/// The shell removes a backslash and newline before it reads tokens.
fn skip_continuations(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at..).is_some_and(|rest| rest.starts_with(b"\\\n")) {
        at += 2;
    }
    at
}

fn is_word_boundary(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>')
}

/// Offset after the closing quote. `None` when the quote never closes, or when
/// `$'...\'` ends in one shell and goes on in another.
fn single_quoted_end(bytes: &[u8], mut at: usize, ansi: bool) -> Option<usize> {
    loop {
        match bytes.get(at)? {
            b'\'' => return Some(at + 1),
            b'\\' if ansi => {
                if bytes.get(at + 1) == Some(&b'\'') {
                    return None;
                }
                at += 2;
            }
            _ => at += 1,
        }
    }
}

/// The heredoc announced after `<<`, and the offset after its delimiter. Only a
/// bare word or one fully quoted word is clear enough to follow.
fn heredoc_opener(bytes: &[u8], mut at: usize) -> Option<(Heredoc, usize)> {
    let strip_tabs = bytes.get(at) == Some(&b'-');
    at += usize::from(strip_tabs);
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    let quote = bytes.get(at).copied().filter(|byte| matches!(byte, b'\'' | b'"'));
    let start = at + usize::from(quote.is_some());
    let rest = bytes.get(start..)?;
    let length = match quote {
        Some(quote) => rest.iter().position(|byte| *byte == quote)?,
        None => rest.iter().position(|byte| is_word_boundary(*byte)).unwrap_or(rest.len()),
    };
    let mut delimiter = rest[..length].to_vec();
    let mut end = start + length + usize::from(quote.is_some());
    // With CRLF line ends, the carriage return belongs to the delimiter.
    if quote.is_some() && bytes.get(end..).is_some_and(|rest| rest.starts_with(b"\r\n")) {
        delimiter.push(b'\r');
        end += 1;
    }
    let is_plain = !delimiter.is_empty()
        && delimiter[0] != b'#'
        && !delimiter
            .iter()
            .any(|byte| matches!(byte, b'\'' | b'"' | b'\\' | b'$' | b'`' | b'\n'));
    let word_ends = bytes.get(end).is_none_or(|byte| is_word_boundary(*byte));
    if is_plain && word_ends {
        return Some((Heredoc { delimiter, literal: quote.is_some(), strip_tabs }, end));
    }
    None
}

/// Range of the body that starts at `start`, closing line included. `None` when
/// it never closes, or when a continued line leaves its end open to doubt.
fn heredoc_body(bytes: &[u8], start: usize, heredoc: &Heredoc) -> Option<Range<usize>> {
    let without_tabs = |line: &[u8]| {
        let tabs = line.iter().take_while(|byte| **byte == b'\t').count();
        line[if heredoc.strip_tabs { tabs } else { 0 }..].to_vec()
    };
    let mut joined: Vec<u8> = Vec::new();
    let mut at = start;
    while at < bytes.len() {
        let line_end = bytes[at..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |offset| at + offset);
        let line = &bytes[at..line_end];
        at = (line_end + 1).min(bytes.len());

        joined.extend_from_slice(line);
        let continues = !heredoc.literal && line.iter().rev().take_while(|byte| **byte == b'\\').count() % 2 == 1;
        let closes_alone = without_tabs(line) == heredoc.delimiter;
        if continues {
            let _backslash = joined.pop();
            continue;
        }
        let closes_joined = without_tabs(&joined) == heredoc.delimiter;
        if closes_alone != closes_joined {
            return None;
        }
        if closes_joined {
            return Some(start..at);
        }
        joined.clear();
    }
    None
}

/// Quotes are plain text in an expanding body; only a backslash protects.
fn visit_expanding_body(
    bytes: &[u8],
    body: Range<usize>,
    visit: &mut impl FnMut(LiveText) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let mut at = body.start;
    while at < body.end {
        if let Some(kind) = substitution_at(bytes, at) {
            visit(LiveText::Substitution(kind, at))?;
        } else if bytes[at] == b'$' {
            visit(LiveText::QuotedDollar(at))?;
        }
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    ControlFlow::Continue(())
}
