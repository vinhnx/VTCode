//! Text that zsh runs although it looks like a file name or a value.
//!
//! The Bash grammar has no node for these forms, so commands in them are
//! invisible to the checks that read command words.

use std::ops::ControlFlow;

use super::ast::{BashNode, BashTree};
use super::live_text::{LiveText, Reading, readings, scan, starts_command_group};

/// Offset of the first glob qualifier or parameter flag in `script` that can
/// run code: `*(e:id:)`, `*(+name)`, `*([$x])`, `${(e)x}`, `$~x`.
pub(crate) fn find_zsh_code(script: &str) -> Option<usize> {
    if !script.contains(['(', '~']) {
        return None;
    }
    readings(script)
        .into_iter()
        .find_map(|reading| find_in_reading(script, reading))
}

fn find_in_reading(script: &str, reading: Reading) -> Option<usize> {
    let bytes = script.as_bytes();
    let mut live = vec![false; bytes.len()];
    let mut found = None;
    let _end = scan(script, reading, |event| {
        match event {
            LiveText::Plain(at, byte) => {
                live[at] = true;
                if byte == b'$' && has_rereading_flag(&bytes[at + 1..], false) {
                    found = Some(at);
                    return ControlFlow::Break(());
                }
            }
            LiveText::QuotedDollar(at) if has_rereading_flag(&bytes[at + 1..], true) => {
                found = Some(at);
                return ControlFlow::Break(());
            }
            // Quotes after this point prove nothing.
            LiveText::Ambiguous(from) => {
                live[from..].fill(true);
                found =
                    (from..bytes.len()).find(|&at| bytes[at] == b'$' && has_rereading_flag(&bytes[at + 1..], false));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    found.or_else(|| (0..bytes.len()).find(|&at| live[at] && bytes[at] == b'(' && group_runs_code(script, &live, at)))
}

/// Whether the parameter after a `$` has the flag `e` or `~`. In double quotes
/// zsh makes no globs, so only `e` counts there.
fn has_rereading_flag(parameter: &[u8], quoted: bool) -> bool {
    let (braced, rest) = match parameter {
        [b'{', rest @ ..] => (true, rest),
        rest => (false, rest),
    };
    let (flags, rest) = match rest {
        [b'(', flags @ ..] if braced => {
            let end = flags.iter().position(|byte| *byte == b')').unwrap_or(flags.len());
            (&flags[..end], flags.get(end + 1..).unwrap_or_default())
        }
        rest => (&[][..], rest),
    };
    let globs = rest.iter().take_while(|byte| b"=^~".contains(byte)).any(|byte| *byte == b'~');
    flags.contains(&b'e') || (globs && !quoted)
}

/// Whether zsh can read the `(` at `at` as glob qualifiers that run code.
fn group_runs_code(script: &str, live: &[bool], at: usize) -> bool {
    let bytes = script.as_bytes();
    if starts_command_group(bytes, at) {
        return false;
    }
    let group = Group::read(bytes, live, at);
    match bytes[at - 1] {
        // Only the subscripts of such a group are evaluated.
        b' ' | b'\t' => group.has_code_subscript(),
        b'=' => group.has_code_subscript() && !is_array(script, at),
        _ => group.has_code_qualifier(),
    }
}

/// Whether the grammar reads the `(` at `at` as the start of an array value.
fn is_array(script: &str, at: usize) -> bool {
    fn contains(node: BashNode<'_>, at: usize) -> bool {
        (node.kind() == "array" && node.start_byte() == at)
            || node.named_children().into_iter().any(|child| contains(child, at))
    }
    BashTree::parse(script).is_ok_and(|tree| contains(tree.root(), at))
}

/// Deepest parentheses that are followed, so hostile nesting is not read over
/// and over.
const MAX_GROUP_DEPTH: usize = 32;

/// The text between two parentheses.
struct Group {
    /// The text without quotes and backslashes, which zsh drops here.
    text: Vec<u8>,
    /// A live `|` makes the group a choice of patterns.
    is_choice: bool,
}

impl Group {
    fn read(bytes: &[u8], live: &[bool], open: usize) -> Self {
        let mut depth = 1_usize;
        let mut text = Vec::new();
        let mut is_choice = false;
        for at in open + 1..bytes.len() {
            match bytes[at] {
                b'(' if live[at] && depth == MAX_GROUP_DEPTH => break,
                b'(' if live[at] => depth += 1,
                b')' if live[at] => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                b'|' if live[at] => is_choice = true,
                b'\'' | b'"' | b'\\' => continue,
                _ => {}
            }
            text.push(bytes[at]);
        }
        Self { text, is_choice }
    }

    /// `[ x = y ]` is the test command, so a plain variable counts only right
    /// after the bracket. Substitution text always does.
    fn has_code_subscript(&self) -> bool {
        let Some(open) = self.text.iter().position(|byte| *byte == b'[') else {
            return false;
        };
        let subscript = &self.text[open + 1..];
        subscript.contains(&b'`')
            || subscript.windows(2).any(|pair| pair == b"$(")
            || (open == 0
                && subscript.contains(&b'$')
                && !matches!(subscript.first(), Some(b' ' | b'\t' | b'\n' | b'[')))
    }

    /// Read the qualifiers from the left. Zsh gives up on the whole group at
    /// the first one it does not know, so nothing after that can run.
    fn has_code_qualifier(&self) -> bool {
        let (mut rest, explicit) = match self.text.as_slice() {
            [b'#', b'q', rest @ ..] => (rest, true),
            rest => (rest, false),
        };
        if self.is_choice && !explicit {
            return false;
        }
        while let [qualifier, after @ ..] = rest {
            rest = match qualifier {
                b'e' => return delimited(after).is_some(),
                b'+' => return !after.is_empty(),
                // A variable can hold any qualifier.
                b'$' | b'`' => return true,
                b'[' => match delimited(rest) {
                    Some((subscript, _)) if subscript.iter().any(|byte| b"$`".contains(byte)) => return true,
                    Some((_, after)) => after,
                    None => return false,
                },
                // Sort keys, which can be code too.
                b'o' | b'O' => match after {
                    [b'e' | b'+', ..] | [] => after,
                    [_, after @ ..] => after,
                },
                b'a' | b'm' | b'c' | b'L' | b'l' | b'd' | b'Y' => after_number(after),
                b'u' | b'g' | b'f' | b'P' => match after {
                    [b'0'..=b'9' | b'+' | b'-' | b'=' | b'$', ..] => after_number(after),
                    _ => match delimited(after) {
                        Some((_, after)) => after,
                        None => return false,
                    },
                },
                b'/' | b'F' | b'.' | b'@' | b'=' | b'p' | b'*' | b'%' | b'b' | b'r' | b'w' | b'x' | b'A' | b'I'
                | b'E' | b'R' | b'W' | b'X' | b's' | b'S' | b't' | b'U' | b'G' | b'N' | b'D' | b'n' | b'M' | b'T'
                | b'^' | b'-' | b',' => after,
                _ => return false,
            };
        }
        false
    }
}

/// Skip a number with its unit and sign: `h-1`, `k+10`, `755`.
fn after_number(text: &[u8]) -> &[u8] {
    let unit = text.iter().take_while(|byte| b"MwhmskKgGtTpP".contains(byte)).count().min(1);
    let signed = &text[unit..];
    let sign = usize::from(matches!(signed.first(), Some(b'+' | b'-' | b'=')));
    let digits = signed[sign..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    &signed[sign + digits..]
}

/// The text between the delimiter that starts `text` and its partner, and what
/// follows. `None` when it never closes.
fn delimited(text: &[u8]) -> Option<(&[u8], &[u8])> {
    let (open, body) = text.split_first()?;
    let close = match open {
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        b'(' => b')',
        other => *other,
    };
    let end = body.iter().position(|byte| *byte == close)?;
    Some((&body[..end], &body[end + 1..]))
}
