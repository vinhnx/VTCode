//! Shell segment splitting and substitution errors
//! (moved from tools::validation::commands).

use std::ops::ControlFlow;

use anyhow::anyhow;

use super::live_text::{LiveText, Reading, ScanEnd, readings, scan, substitution_after};

// === Injection detection (moved from tools::validation::commands) ===

/// Command substitution construct that tripped an injection scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubstitutionKind {
    Backtick,
    DollarParen,
    DollarBrace,
}

impl SubstitutionKind {
    fn label(self) -> &'static str {
        match self {
            Self::Backtick => "backtick",
            Self::DollarParen => "'$('",
            Self::DollarBrace => "'${ '",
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
            Self::DollarBrace => "use a literal value instead of ${ ...; }",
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

/// Split a shell command into segments on unquoted `|` and `&` boundaries,
/// while detecting injection patterns (`;`, backticks, `$()`, newlines).
///
/// Every shell must split the command the same way.
pub(crate) fn split_shell_segments(command: &str) -> anyhow::Result<Vec<String>> {
    let mut agreed: Option<Vec<String>> = None;
    for reading in readings(command) {
        let segments = split_reading(command, reading)?;
        match &agreed {
            Some(agreed) if *agreed != segments => {
                return Err(anyhow!("shells split this command differently; use plain quotes"));
            }
            Some(_) => {}
            None => agreed = Some(segments),
        }
    }
    Ok(agreed.unwrap_or_default())
}

fn split_reading(command: &str, reading: Reading) -> anyhow::Result<Vec<String>> {
    let mut segments = Vec::new();
    let mut segment_start = 0usize;
    let mut rejection = None;

    let end = scan(command, reading, |event| {
        let rejected = match event {
            LiveText::Substitution(kind, at) => substitution_error(kind, at),
            // Without operators or substitutions, the quotes decide nothing.
            LiveText::Ambiguous(at) if reads_as_one_segment(command, at) => return ControlFlow::Continue(()),
            LiveText::Ambiguous(at) => {
                anyhow!("shell quoting or heredoc at byte {at} is ambiguous; use plain quotes and a plain delimiter")
            }
            // A backslash-escaped semicolon is a literal in bash but a
            // statement separator in PowerShell (which escapes with `^`, not
            // `\`). Reject it here so this platform-agnostic validator cannot
            // be blinded to command chaining by `\;`.
            LiveText::Escaped(b';') => anyhow!("Escaped command chaining detected"),
            LiveText::Plain(_, b';') => anyhow!("Unquoted command chaining detected"),
            // The opener line is a live command; a literal body belongs to no
            // segment.
            LiveText::HeredocBodies { newline, end, all_literal: true } => {
                push_segment(command, segment_start, newline, &mut segments);
                segment_start = end;
                return ControlFlow::Continue(());
            }
            LiveText::Plain(_, b'\n') | LiveText::HeredocBodies { .. } => anyhow!(
                "multi-line shell commands are not allowed; write the content with `apply_patch` instead of a heredoc"
            ),
            LiveText::Plain(at, b'|' | b'&') => {
                push_segment(command, segment_start, at, &mut segments);
                segment_start = at + 1;
                return ControlFlow::Continue(());
            }
            LiveText::Plain(..) | LiveText::Operator(_) | LiveText::Escaped(_) | LiveText::QuotedDollar(_) => {
                return ControlFlow::Continue(());
            }
        };
        rejection = Some(rejected);
        ControlFlow::Break(())
    });
    if let Some(rejection) = rejection {
        return Err(rejection);
    }
    if end == ScanEnd::Unclosed && command.contains(['\n', ';', '|', '&']) {
        return Err(anyhow!("a quote never closes; use plain quotes"));
    }

    push_segment(command, segment_start, command.len(), &mut segments);
    Ok(segments)
}

/// Whether the text from `at` on splits nowhere and runs nothing, even if none
/// of its quotes count. A newline anywhere may belong to an unclear heredoc.
fn reads_as_one_segment(command: &str, at: usize) -> bool {
    !command.contains('\n')
        && !command[at..].contains([';', '|', '&', '`'])
        && substitution_after(command, at).is_none()
}

fn push_segment(command: &str, start: usize, end: usize, segments: &mut Vec<String>) {
    let segment = command[start..end].trim();
    if !segment.is_empty() {
        segments.push(segment.to_string());
    }
}
