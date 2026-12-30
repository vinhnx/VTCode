//! Commands of a script that the bash grammar cannot parse.
//!
//! A shell may still run such a script: `echo ${x+(}; ls` is valid. The tree
//! then lacks commands or joins two of them, so the script is also cut at its
//! operators. The result can hold too many commands, but never too few.

use super::live_text::{LiveText, ScanEnd, readings, scan};
use std::ops::{ControlFlow, Range};

/// Words that stand before a command without being part of it.
const RESERVED_WORDS: &[&str] = &["!", "{", "}", "do", "elif", "else", "if", "then", "until", "while"];

/// Words keep their quotes, as the dangerous-command checks expect.
pub(super) fn commands_between_operators(script: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut followed = true;
    for reading in readings(script) {
        let mut cuts = Vec::new();
        let end = scan(script, reading, |event| {
            match event {
                LiveText::Operator(at) => cuts.push(at..at + 1),
                LiveText::Plain(at, b' ' | b'\t' | b'\r' | b'(' | b')') => cuts.push(at..at + 1),
                LiveText::HeredocBodies { newline, end, .. } => cuts.push(newline..end),
                _ => {}
            }
            ControlFlow::Continue(())
        });
        followed &= end == ScanEnd::Complete;
        push_commands(script, &cuts, &mut commands);
    }
    if !followed {
        // Some quote was misread, so none is trusted.
        let bytes = script.bytes().enumerate();
        let cuts: Vec<_> = bytes
            .filter_map(|(at, byte)| separates_words(byte).then_some(at..at + 1))
            .collect();
        push_commands(script, &cuts, &mut commands);
    }
    commands
}

fn separates_words(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b';' | b'|' | b'&' | b'(' | b')')
}

/// Each of `cuts` starts at the byte that separates two words and ends where
/// the next word can start.
fn push_commands(script: &str, cuts: &[Range<usize>], commands: &mut Vec<Vec<String>>) {
    let bytes = script.as_bytes();
    let mut words = Vec::new();
    let mut start = 0;
    // For each open `(`, whether it holds commands and not a pattern.
    let mut groups = Vec::new();
    let last = script.len()..script.len();
    for Range { start: cut, end: resume } in cuts.iter().cloned().chain([last]) {
        let before = cut.checked_sub(1).map(|at| bytes[at]);
        let ends_command = match bytes.get(cut) {
            None | Some(b';' | b'\n') => true,
            // `2>&1` and `>|file` hold no operator.
            Some(b'&' | b'|') if matches!(before, Some(b'<' | b'>')) => continue,
            Some(b'&' | b'|') => true,
            Some(b'(') => {
                let group = matches!(before, Some(b'<' | b'>'))
                    || bytes.get(cut + 1) == Some(&b')')
                    || (start == cut && without_leading_syntax(&words).is_empty());
                groups.push(group);
                if !group {
                    continue;
                }
                true
            }
            // Without its `(`, it ends the pattern of a `case`.
            Some(b')') => {
                if !groups.pop().unwrap_or(true) {
                    continue;
                }
                true
            }
            Some(_) => false,
        };
        if start < cut {
            words.push(&script[start..cut]);
        }
        start = resume;
        if ends_command {
            let command = without_leading_syntax(&words);
            // `[[` is a keyword and not a program.
            if command.first().is_some_and(|program| *program != "[[")
                && !commands.iter().any(|known| known.iter().eq(command))
            {
                commands.push(command.iter().map(|word| (*word).to_owned()).collect());
            }
            words.clear();
        }
    }
}

/// `words` from the program on, without reserved words and redirections.
fn without_leading_syntax<'words, 'script>(mut words: &'words [&'script str]) -> &'words [&'script str] {
    while let Some((first, rest)) = words.split_first() {
        let redirection = first.trim_start_matches(|character: char| character.is_ascii_digit());
        words = if RESERVED_WORDS.contains(first) {
            rest
        } else if redirection.starts_with(['<', '>']) {
            let names_file = !redirection.trim_start_matches(['<', '>', '&', '|']).is_empty();
            if names_file {
                rest
            } else {
                rest.get(1..).unwrap_or_default()
            }
        } else {
            break;
        };
    }
    words
}
