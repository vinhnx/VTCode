//! Shell segment splitting, heredoc handling, and substitution detection
//! (moved from tools::validation::commands).

use anyhow::{anyhow, bail};

// === Injection detection (moved from tools::validation::commands) ===

/// Delimiter token of a quoted heredoc starting just after `<<` / `<<-`.
///
/// Returns `(delimiter, token_byte_len)` where the token covers the optional
/// `-`, surrounding whitespace, and the quoted delimiter word. Bare
/// (unquoted) delimiters return `None`: those bodies still allow substitution.
pub(crate) fn quoted_heredoc_delim(rest: &str) -> Option<(String, usize)> {
    let mut idx = 0usize;
    let bytes = rest.as_bytes();
    if bytes.first() == Some(&b'-') {
        idx += 1;
    }
    while idx < bytes.len() && (bytes[idx] == b' ' || bytes[idx] == b'\t') {
        idx += 1;
    }
    let quote = match bytes.get(idx) {
        Some(b'\'') | Some(b'"') => bytes[idx],
        _ => return None,
    };
    idx += 1;
    let delim_start = idx;
    while idx < bytes.len() && bytes[idx] != quote {
        idx += 1;
    }
    if idx >= bytes.len() || idx == delim_start {
        return None;
    }
    let delim = rest[delim_start..idx].to_string();
    idx += 1; // closing quote
    Some((delim, idx))
}

/// Byte length of a quoted heredoc body starting just after the opener line's
/// newline, through the closing delimiter line (inclusive). Returns `None`
/// when the closing delimiter never appears so callers keep scanning the
/// unterminated body and fail closed on anything executable inside it.
pub(crate) fn heredoc_body_skip_len(rest: &str, delim: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut idx = 0usize;
    while idx <= bytes.len() {
        let line_end = rest[idx..].find('\n').map(|offset| idx + offset).unwrap_or(bytes.len());
        let line = rest[idx..line_end].trim_end_matches('\r');
        let next = if line_end < bytes.len() {
            line_end + 1
        } else {
            bytes.len()
        };
        if line == delim {
            return Some(next);
        }
        if line_end >= bytes.len() {
            return None;
        }
        idx = next;
    }
    None
}

/// Advance a `CharIndices` iterator by at most `max_bytes`, returning the byte
/// index just past the last consumed char (or `fallback` when nothing remains).
fn consume_bytes(
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    max_bytes: usize,
    fallback: usize,
) -> usize {
    let mut consumed = 0usize;
    let mut end = fallback;
    while consumed < max_bytes
        && let Some((idx, ch)) = chars.next()
    {
        consumed += ch.len_utf8();
        end = idx + ch.len_utf8();
    }
    end
}

/// Quote state for shell segment splitting.
#[derive(Clone, Copy, Eq, PartialEq)]
enum QuoteState {
    None,
    Single,
    Double,
}

/// Command substitution construct that tripped an injection scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubstitutionKind {
    Backtick,
    DollarParen,
}

impl SubstitutionKind {
    fn label(self) -> &'static str {
        match self {
            Self::Backtick => "backtick",
            Self::DollarParen => "'$('",
        }
    }

    /// Quoting remedy for the rejected construct. Backticks are literal only
    /// inside single quotes (or quoted heredoc bodies); inside double quotes
    /// the shell still substitutes them, which is the usual
    /// looks-like-a-false-positive rejection (session 20261202T043557Z:
    /// `grep -n "```mermaid"`).
    fn remedy(self) -> &'static str {
        match self {
            Self::Backtick => "use single quotes for literal backticks",
            Self::DollarParen => "use a literal value instead of $('...'",
        }
    }
}

/// Actionable injection error: names the construct and its byte offset so the
/// caller can locate the rejected span in its own command. Keeps the legacy
/// "Command injection pattern detected" prefix so downstream policy matchers
/// (`preflight_policy_correction`) keep routing to the security-policy branch.
pub(crate) fn substitution_error(kind: SubstitutionKind, byte_idx: usize) -> anyhow::Error {
    anyhow!(
        "Command injection pattern detected: {} command substitution at byte {byte_idx}; rewrite without dynamic expansion ({})",
        kind.label(),
        kind.remedy()
    )
}

/// Whether the `$` just consumed opens a `$(...)` command substitution.
/// `$((...))` is arithmetic expansion: not substitution, and scanning must
/// continue inside it so a nested `$(...)` or backtick still rejects at its
/// own offset. Shared by both preflight scanners so the verdict for the
/// same script cannot depend on which entry path validated it.
pub(crate) fn dollar_paren_is_substitution(chars: &std::iter::Peekable<std::str::CharIndices<'_>>) -> bool {
    let mut lookahead = chars.clone();
    matches!(lookahead.next(), Some((_, '('))) && !matches!(lookahead.next(), Some((_, '(')))
}

/// Split a shell command into segments on unquoted `|` and `&` boundaries,
/// while detecting injection patterns (`;`, backticks, `$()`, newlines).
pub(crate) fn split_shell_segments(command: &str) -> anyhow::Result<Vec<String>> {
    let mut segments = Vec::new();
    let mut state = QuoteState::None;
    let mut escaped = false;
    let mut segment_start = 0usize;
    // Delimiter of a `<<'EOF'`-shaped heredoc whose opener line has not ended
    // yet. The opener line stays live shell; the body is skipped at the
    // unquoted newline.
    let mut pending_heredoc: Option<String> = None;
    let mut chars = command.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        match state {
            QuoteState::Single => {
                if ch == '\'' {
                    state = QuoteState::None;
                }
            }
            QuoteState::Double => {
                if escaped {
                    escaped = false;
                    continue;
                }

                match ch {
                    '\\' => escaped = true,
                    '"' => state = QuoteState::None,
                    '`' => return Err(substitution_error(SubstitutionKind::Backtick, idx)),
                    '$' if dollar_paren_is_substitution(&chars) => {
                        return Err(substitution_error(SubstitutionKind::DollarParen, idx));
                    }
                    _ => {}
                }
            }
            QuoteState::None => {
                if escaped {
                    escaped = false;
                    // A backslash-escaped semicolon is a literal in bash but a
                    // statement separator in PowerShell (which escapes with
                    // `^`, not `\`). Reject it here so this platform-agnostic
                    // validator cannot be blinded to command chaining by `\;`.
                    if ch == ';' {
                        bail!("Escaped command chaining detected");
                    }
                    continue;
                }

                match ch {
                    '\\' => escaped = true,
                    '\'' => state = QuoteState::Single,
                    '"' => state = QuoteState::Double,
                    // Quoted heredoc bodies are literal data (newlines, backticks
                    // included). Arm the skip here but keep scanning: everything
                    // after the delimiter on the opener line is live shell, so
                    // operators there must still split segments or bail. The
                    // body is skipped at the unquoted opener newline below.
                    '<' if matches!(chars.peek(), Some((_, '<'))) => {
                        let _ = chars.next(); // second '<'
                        let rest: String = chars.clone().map(|(_, c)| c).collect();
                        if let Some((delim, token_len)) = quoted_heredoc_delim(&rest) {
                            let _ = consume_bytes(&mut chars, token_len, idx + ch.len_utf8());
                            pending_heredoc = Some(delim);
                        }
                    }
                    '`' => return Err(substitution_error(SubstitutionKind::Backtick, idx)),
                    '$' if dollar_paren_is_substitution(&chars) => {
                        return Err(substitution_error(SubstitutionKind::DollarParen, idx));
                    }
                    ';' => bail!("Unquoted command chaining detected"),
                    '\n' => {
                        // The opener line ended in unquoted context: the quoted
                        // heredoc body starts here and is literal data. Without
                        // a closing delimiter the body keeps being scanned, so
                        // executable content in it still fails closed.
                        if let Some(delim) = pending_heredoc.take() {
                            let rest: String = chars.clone().map(|(_, c)| c).collect();
                            if let Some(skip) = heredoc_body_skip_len(&rest, &delim) {
                                // The opener line is a live command; the body
                                // belongs to no segment.
                                push_segment(command, segment_start, idx, &mut segments);
                                segment_start = consume_bytes(&mut chars, skip, command.len());
                                continue;
                            }
                        }
                        bail!(
                            "multi-line shell commands are not allowed; write the content with `apply_patch` instead of a heredoc"
                        );
                    }
                    '|' | '&' => {
                        push_segment(command, segment_start, idx, &mut segments);
                        segment_start = idx + ch.len_utf8();
                        if let Some((next_idx, next_ch)) = chars.peek().copied()
                            && next_ch == ch
                        {
                            let _next = chars.next();
                            segment_start = next_idx + next_ch.len_utf8();
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    push_segment(command, segment_start, command.len(), &mut segments);
    Ok(segments)
}

fn push_segment(command: &str, start: usize, end: usize, segments: &mut Vec<String>) {
    let segment = command[start..end].trim();
    if !segment.is_empty() {
        segments.push(segment.to_string());
    }
}
