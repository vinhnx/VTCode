//! Which bytes of a script the shell acts on, and which are only data.
//!
//! All preflight scanners read scripts through [`scan`], so they cannot
//! disagree about quotes, comments, or heredocs. Shells differ on a few quoting
//! rules, so a script has several [`readings`], and a check must hold for each
//! one. Text that no reading can follow ends the scan with
//! [`LiveText::Ambiguous`]: the caller must treat everything after it as live.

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
    /// A `;`, `|`, `&`, or newline outside `${…}` and comments. The same byte
    /// follows as [`LiveText::Plain`].
    Operator(usize),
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

/// How one shell reads the quotes on which shells differ.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reading {
    /// `'` pairs in a quoted `"${x…}"`: `"${x:-don't}"` never ends in bash.
    quoted_parameter: bool,
    /// `'` pairs in arithmetic, subscripts, and offsets.
    evaluated: bool,
    /// A bare `{` in `${…}` needs its own `}`, as in zsh.
    braces: bool,
    /// Dash knows no escapes in `$'…'`, and drops one character of a `${…}`
    /// that it does not support.
    dash: bool,
}

/// Every way a shell can read `script`.
///
/// A reading that ends inside a quote is a syntax error, and a shell runs
/// nothing of a line that has one. So it is left out of a one-line script,
/// unless no reading is left. Earlier lines of a longer script do run.
pub(super) fn readings(script: &str) -> Vec<Reading> {
    let all = (0..16_u8).map(|bits| Reading {
        quoted_parameter: bits & 1 != 0,
        evaluated: bits & 2 != 0,
        braces: bits & 4 != 0,
        dash: bits & 8 != 0,
    });
    // Without these there is nothing to read in two ways.
    if !script.contains(['\'', '{']) {
        return all.take(1).collect();
    }
    if !script.contains('\n') {
        let complete: Vec<_> = all
            .clone()
            .filter(|reading| scan(script, *reading, |_| ControlFlow::Continue(())) != ScanEnd::Unclosed)
            .collect();
        if !complete.is_empty() {
            return complete;
        }
    }
    all.collect()
}

/// How a scan ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScanEnd {
    Complete,
    /// A quote or `${` is still open.
    Unclosed,
    /// The visitor broke off, or the text became ambiguous.
    Stopped,
}

/// First command substitution that some shell would perform. After an ambiguous
/// point every substitution counts, whatever quotes surround it.
pub(crate) fn find_command_substitution(script: &str) -> Option<(SubstitutionKind, usize)> {
    let _any = substitution_after(script, 0)?;
    readings(script)
        .into_iter()
        .filter_map(|reading| {
            let mut found = None;
            let _end = scan(script, reading, |event| {
                match event {
                    LiveText::Substitution(kind, at) => found = Some((kind, at)),
                    LiveText::Ambiguous(from) => found = substitution_after(script, from),
                    _ => return ControlFlow::Continue(()),
                }
                ControlFlow::Break(())
            });
            found
        })
        .min_by_key(|(_, at)| *at)
}

/// First substitution from `from` on, whatever quotes surround it.
pub(super) fn substitution_after(script: &str, from: usize) -> Option<(SubstitutionKind, usize)> {
    (from..script.len()).find_map(|at| Some((substitution_at(script.as_bytes(), at)?, at)))
}

/// Whether a shell expands anything, or the script cannot be followed.
pub(super) fn has_live_expansion(script: &str) -> bool {
    readings(script).into_iter().any(|reading| {
        let mut found = false;
        let _end = scan(script, reading, |event| {
            found = match event {
                LiveText::Substitution(..)
                | LiveText::QuotedDollar(_)
                | LiveText::Escaped(_)
                | LiveText::Ambiguous(_) => true,
                LiveText::Plain(at, b'(') => !starts_command_group(script.as_bytes(), at),
                LiveText::Plain(_, byte) => is_expansion_byte(byte),
                LiveText::Operator(_) | LiveText::HeredocBodies { .. } => false,
            };
            if found {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        found
    })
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
pub(super) fn scan(script: &str, reading: Reading, mut visit: impl FnMut(LiveText) -> ControlFlow<()>) -> ScanEnd {
    match scan_events(script.as_bytes(), reading, &mut visit) {
        ControlFlow::Continue(true) => ScanEnd::Complete,
        ControlFlow::Continue(false) => ScanEnd::Unclosed,
        ControlFlow::Break(()) => ScanEnd::Stopped,
    }
}

/// What `'` does in a [`Frame`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SingleQuote {
    Quotes,
    Text,
    /// As [`Reading::quoted_parameter`] says.
    QuotedParameter,
    /// As [`Reading::evaluated`] says.
    Evaluated,
}

/// An open bracket or double quote.
#[derive(Clone, Copy, Debug)]
struct Frame {
    close: u8,
    /// Whether it stands in double quotes.
    quoted: bool,
    single: SingleQuote,
    /// Open `(` and `[` that are text of a `${…}`.
    text_brackets: [usize; 2],
    /// Whether an earlier quote of a `${…}` held a slash.
    quoted_slash: bool,
}

impl Frame {
    const TOP: Self = Self {
        close: 0,
        quoted: false,
        single: SingleQuote::Quotes,
        text_brackets: [0; 2],
        quoted_slash: false,
    };

    const DOUBLE_QUOTE: Self = Self {
        close: b'"',
        quoted: true,
        single: SingleQuote::Text,
        ..Self::TOP
    };

    /// `self` as the frame of another bracket in it.
    fn inner(self, close: u8) -> Self {
        Self {
            close,
            quoted: self.quoted,
            single: self.single,
            ..Self::TOP
        }
    }

    /// The bracket opened inside `outer`, whose text a shell evaluates.
    fn evaluated(close: u8, outer: Self) -> Self {
        Self {
            close,
            quoted: outer.quoted,
            single: SingleQuote::Evaluated,
            ..Self::TOP
        }
    }

    /// The `${` at whose name `name` starts, opened inside `outer`.
    fn parameter(name: &[u8], outer: Self) -> Self {
        let single = if outer.single == SingleQuote::Evaluated || !has_word(name) {
            SingleQuote::Evaluated
        } else if outer.quoted {
            SingleQuote::QuotedParameter
        } else {
            SingleQuote::Quotes
        };
        Self {
            close: b'}',
            quoted: outer.quoted,
            single,
            ..Self::TOP
        }
    }
}

/// Whether a word or pattern follows the parameter name that starts `text`, and
/// not an offset, a subscript, or anything unusual.
fn has_word(text: &[u8]) -> bool {
    let name = match text.first() {
        Some(b'@' | b'*') => 1,
        _ => text
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
            .count(),
    };
    name > 0
        && match &text[name..] {
            [b':', operator, ..] => b"-=+?".contains(operator),
            [operator, ..] => b"-=+?#%/^,}".contains(operator),
            [] => false,
        }
}

/// Length of the start of the parameter `text` up to the quote or `$` that dash
/// drops, such as `x:$` in `${x:${y}}`.
fn dropped_by_dash(text: &[u8]) -> Option<usize> {
    let letters = text
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
        .count();
    let is_special = text.first().is_some_and(|byte| b"$@*#?-!".contains(byte));
    if letters == 0 && !is_special {
        return None;
    }
    let name = letters.max(1);
    let operator = name + usize::from(text.get(name) == Some(&b':'));
    let dropped = *text.get(operator)?;
    (b"$\"'`\\".contains(&dropped) || (text[0] == b'$' && dropped == b'{')).then_some(operator + 1)
}

/// `Continue` holds whether every quote and `${` is closed at the end.
fn scan_events(
    bytes: &[u8],
    reading: Reading,
    visit: &mut impl FnMut(LiveText) -> ControlFlow<()>,
) -> ControlFlow<(), bool> {
    let mut at = 0;
    let mut frames: Vec<Frame> = Vec::new();
    let mut in_comment = false;
    // `#` starts a comment only here.
    let mut at_word_start = true;
    // Unescaped `$` directly before this byte: an odd count makes `'` ANSI-C.
    let mut dollars = 0usize;
    let mut heredocs: Vec<Heredoc> = Vec::new();
    let mut unclear_heredoc = false;

    while let Some(&byte) = bytes.get(at) {
        let frame = frames.last().copied().unwrap_or(Frame::TOP);
        if in_comment && byte != b'\n' {
            if let Some(kind) = substitution_at(bytes, at) {
                visit(LiveText::Substitution(kind, at))?;
            }
            visit(LiveText::Plain(at, byte))?;
            at += 1;
            continue;
        }
        if let Some(kind) = substitution_at(bytes, at) {
            visit(LiveText::Substitution(kind, at))?;
        }
        if byte == b'\\' {
            // An escaped newline disappears, so the word around it goes on.
            if !frame.quoted
                && let Some(&escaped) = bytes.get(at + 1)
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
        let quotes = match frame.single {
            SingleQuote::Quotes => true,
            SingleQuote::Text => false,
            SingleQuote::QuotedParameter => reading.quoted_parameter,
            SingleQuote::Evaluated => reading.evaluated,
        };
        if byte == b'\'' && quotes {
            let ansi = after_dollar && !frame.quoted && !reading.dash;
            let Some(end) = single_quoted_end(bytes, at + 1, ansi) else {
                visit(LiveText::Ambiguous(at))?;
                return ControlFlow::Continue(false);
            };
            // These quotes only pair: some shell still expands the text. Zsh
            // does so for `$'…'` in a `${…}` inside another one, and bash 3.2
            // from a slash in `${x/'…'}` on.
            let slash = frame.quoted_slash || bytes[at..end].contains(&b'/');
            if let Some(frame) = frames.last_mut() {
                frame.quoted_slash = slash;
            }
            let expanded = frame.single != SingleQuote::Quotes
                || (frame.close == b'}'
                    && (slash || (after_dollar && frames.iter().filter(|frame| frame.close == b'}').count() > 1)));
            if expanded {
                for inner in at..end {
                    if let Some(kind) = substitution_at(bytes, inner) {
                        visit(LiveText::Substitution(kind, inner))?;
                    }
                }
            }
            at = end;
            continue;
        }
        if matches!(byte, b')' | b']') && frame.close == b'}' {
            let bracket = usize::from(byte == b']');
            if frame.text_brackets[bracket] == 0 && frames.iter().any(|frame| frame.close == byte) {
                // Bash ends `$[` or `$((` here, but not a subscript.
                visit(LiveText::Ambiguous(at))?;
                return ControlFlow::Break(());
            }
            if let Some(frame) = frames.last_mut() {
                frame.text_brackets[bracket] = frame.text_brackets[bracket].saturating_sub(1);
            }
        }
        if byte == frame.close {
            let _closed = frames.pop();
        } else if byte == b'"' {
            frames.push(Frame::DOUBLE_QUOTE);
        } else {
            let doubled = byte == b'(' && bytes.get(skip_continuations(bytes, at + 1)) == Some(&b'(');
            let expands = after_dollar && (byte != b'(' || doubled);
            match byte {
                b'{' if expands => {
                    let name = &bytes[at + 1..];
                    frames.push(Frame::parameter(name, frame));
                    if reading.dash
                        && !has_word(name)
                        && let Some(length) = dropped_by_dash(name)
                    {
                        at += 1 + length;
                        continue;
                    }
                }
                b'(' | b'[' if expands => frames.push(Frame::evaluated(closing(byte), frame)),
                // Only an expansion starts anything directly in double quotes.
                _ if frame.close == b'"' => {}
                b'{' if frame.close == b'}' && reading.braces => frames.push(frame.inner(b'}')),
                b'(' | b'[' if frame.close == b'}' => {
                    if let Some(frame) = frames.last_mut() {
                        frame.text_brackets[usize::from(byte == b'[')] += 1;
                    }
                }
                b'(' if doubled => frames.push(Frame::evaluated(b')', frame)),
                b'(' if !frames.is_empty() => frames.push(frame.inner(b')')),
                b'[' if frame.single != SingleQuote::Evaluated && is_test_or_pattern(bytes, at) => {
                    frames.push(frame.inner(b']'));
                }
                b'[' => frames.push(Frame::evaluated(b']', frame)),
                _ => {}
            }
        }
        if frame.quoted || byte == b'"' {
            if byte == b'$' {
                visit(LiveText::QuotedDollar(at))?;
            }
            at += 1;
            continue;
        }

        match byte {
            // `((` may turn out to be two subshells, which allow comments.
            // After `)`, only a subshell allows one: `a=(b)#c` is a word.
            b'#' if word_started_here && frames.is_empty() && !bytes[..at].ends_with(b")") => in_comment = true,
            b'#' if word_started_here && frames.iter().all(|frame| frame.close != b'}') => {
                visit(LiveText::Ambiguous(at))?;
                return ControlFlow::Break(());
            }
            b'<' if bytes[at..].starts_with(b"<<<") => {
                at += 3;
                continue;
            }
            b'<' if bytes[at..].starts_with(b"<<") => {
                match heredoc_opener(bytes, at + 2) {
                    Some((heredoc, end)) if frames.is_empty() => {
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
                if unclear_heredoc || (!heredocs.is_empty() && !frames.is_empty()) {
                    visit(LiveText::Ambiguous(body))?;
                    return ControlFlow::Break(());
                }
                if !heredocs.is_empty() {
                    let all_literal = heredocs.iter().all(|heredoc| heredoc.literal);
                    let mut end = body;
                    for heredoc in heredocs.drain(..) {
                        let Some(range) = heredoc_body(bytes, end, &heredoc) else {
                            visit(LiveText::Ambiguous(end))?;
                            return ControlFlow::Break(());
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
        if matches!(byte, b';' | b'|' | b'&' | b'\n') && frames.iter().all(|frame| frame.close != b'}') {
            visit(LiveText::Operator(at))?;
        }
        visit(LiveText::Plain(at, byte))?;
        at += 1;
    }
    ControlFlow::Continue(frames.iter().all(|frame| !matches!(frame.close, b'"' | b'}')))
}

fn closing(open: u8) -> u8 {
    if open == b'(' { b')' } else { b']' }
}

/// Whether the `[` at `at` is a test command or starts a word, as a glob does.
/// After a name, or first in an array value, a shell evaluates a subscript.
fn is_test_or_pattern(bytes: &[u8], at: usize) -> bool {
    matches!(bytes.get(at + 1), Some(b' ' | b'\t' | b'\n' | b'['))
        || (at > 0 && bytes[at - 1] == b'[')
        || !(at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || b"_($])}@*?!#-".contains(&bytes[at - 1])))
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

/// Offset after the closing quote, or `None` when the quote never closes.
fn single_quoted_end(bytes: &[u8], mut at: usize, ansi: bool) -> Option<usize> {
    loop {
        match bytes.get(at)? {
            b'\'' => return Some(at + 1),
            b'\\' if ansi => at += 2,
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
