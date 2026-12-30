//! Forms that make a shell run text stored in a variable or a quoted word.
//!
//! The text itself is only data to the other checks. Text that comes from
//! outside the script cannot be seen here at all, so these checks remove the
//! means to run it where a script seldom needs them, and otherwise look for
//! the code.

use super::ast::{BashNode, BashTree};
use super::live_text::{LiveText, readings, scan, substitution_after};
use std::ops::ControlFlow;

/// Zsh options that make the value of a variable code: as a glob, whose
/// qualifiers can run commands, or as a prompt.
const VALUE_IS_CODE_OPTIONS: &[&str] = &["globsubst", "promptsubst", "promptvars"];

/// Programs that may mention such an option: they cannot change the shell.
const TEXT_PROGRAMS: &[&str] = &[
    "awk", "cat", "echo", "egrep", "fgrep", "find", "git", "grep", "head", "less", "ls", "man", "rg", "sed", "sort",
    "tail", "wc",
];

/// Whether `command` turns on an option of [`VALUE_IS_CODE_OPTIONS`], or may do
/// so through a pattern or a variable.
pub(crate) fn enables_stored_code(command: &[String]) -> bool {
    let Some((program, arguments)) = command.split_first() else {
        return false;
    };
    let is_shell = super::is_inline_script_shell(program);
    match program.as_str() {
        "setopt" | "unsetopt" => {
            let enables = program == "setopt";
            arguments.iter().any(|argument| {
                argument.contains(['$', '`', '*', '?', '[', '{']) || names_code_option(argument, enables)
            })
        }
        "set" | "emulate" => names_enabled_option(arguments),
        _ if is_shell => names_enabled_option(arguments),
        _ => false,
    }
}

/// Whether `-o name`, `-oname`, `+o noname`, or `--name` enables such an option.
fn names_enabled_option(arguments: &[String]) -> bool {
    arguments.iter().enumerate().any(|(index, argument)| {
        if let Some(name) = argument.strip_prefix("--") {
            return names_code_option(&name.replace('-', "_"), true);
        }
        let enables = argument.starts_with('-');
        let Some((_, attached)) = argument.strip_prefix(['-', '+']).and_then(|flags| flags.split_once('o')) else {
            return false;
        };
        let name = if attached.is_empty() {
            arguments.get(index + 1)
        } else {
            None
        };
        let name = name.map_or(attached, String::as_str);
        name.contains(['$', '`', '{']) || names_code_option(name, enables)
    })
}

/// Zsh ignores case and underscores in option names, and `no` inverts one.
fn names_code_option(name: &str, enables: bool) -> bool {
    let name = name.replace('_', "").to_ascii_lowercase();
    match name.strip_prefix("no") {
        Some(inverted) => !enables && VALUE_IS_CODE_OPTIONS.contains(&inverted),
        None => enables && VALUE_IS_CODE_OPTIONS.contains(&name.as_str()),
    }
}

/// Offset of the first text in `script` that a shell can run although it is
/// stored or quoted.
pub(crate) fn find_stored_code(script: &str) -> Option<usize> {
    let script = &without_literal_heredocs(script);
    find_option_name(script)
        .or_else(|| find_option_assignment(script))
        .or_else(|| script.find("@P}"))
        // A trace prompt runs its substitutions before every command.
        .or_else(|| {
            let is_set = |at: &usize| !script[..*at].ends_with(['$', '{']);
            let prompt = script.match_indices("PS4").map(|(at, _)| at).find(is_set)?;
            substitution_after(script, 0).map(|_| prompt)
        })
        .or_else(|| find_quoted_subscript(script))
        .or_else(|| find_built_subscript(script))
}

/// `script` with the bodies of quoted heredocs blanked: those are file text.
fn without_literal_heredocs(script: &str) -> String {
    let mut bytes = script.as_bytes().to_vec();
    if script.contains("<<")
        && let Some(reading) = readings(script).first()
    {
        let _end = scan(script, *reading, |event| {
            if let LiveText::HeredocBodies { newline, end, all_literal: true } = event {
                bytes[newline + 1..end].fill(b' ');
            }
            ControlFlow::Continue(())
        });
    }
    String::from_utf8(bytes).unwrap_or_else(|_| script.to_owned())
}

/// Zsh has many ways to set an option by name (`setopt`, `options=(…)`,
/// `printf -v 'options[…]'`, an alias), so every mention counts, except in a
/// command that cannot change the shell.
fn find_option_name(script: &str) -> Option<usize> {
    let offset = option_name_offset(script)?;
    let Ok(tree) = BashTree::parse(script) else {
        return Some(offset);
    };
    if tree.has_error() {
        return Some(offset);
    }
    let mut bytes = script.as_bytes().to_vec();
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        if matches!(node.kind(), "command" | "comment") && cannot_set_option(node) {
            bytes[node.start_byte()..node.start_byte() + node.text().len()].fill(b' ');
        } else {
            pending.extend(node.children());
        }
    }
    option_name_offset(&String::from_utf8(bytes).ok()?)
}

/// Offset of a zsh option name of [`VALUE_IS_CODE_OPTIONS`], in any case and
/// with quotes or underscores inside.
fn option_name_offset(text: &str) -> Option<usize> {
    let (offsets, letters): (Vec<usize>, Vec<u8>) = text
        .bytes()
        .enumerate()
        .filter(|(_, byte)| !matches!(byte, b'_' | b'\'' | b'"' | b'\\'))
        .map(|(at, byte)| (at, byte.to_ascii_lowercase()))
        .unzip();
    VALUE_IS_CODE_OPTIONS
        .iter()
        .filter_map(|option| letters.windows(option.len()).position(|window| window == option.as_bytes()))
        .min()
        .map(|index| offsets[index])
}

fn cannot_set_option(node: BashNode<'_>) -> bool {
    if node.kind() == "comment" {
        return true;
    }
    let Some(command) = super::extract_command_from_node(node) else {
        return false;
    };
    let mut nested = node.children();
    while let Some(child) = nested.pop() {
        if child.kind() == "command" {
            return false;
        }
        nested.extend(child.children());
    }
    match command.first().map_or("", String::as_str) {
        // `setopt noglobsubst` turns it off.
        "setopt" | "unsetopt" | "set" => !enables_stored_code(&command) && !command.iter().any(|word| word == "-A"),
        program => TEXT_PROGRAMS.contains(&program),
    }
}

/// The zsh parameter `options` sets options too, and `$o` in it can name any.
fn find_option_assignment(script: &str) -> Option<usize> {
    script.match_indices("options").map(|(at, _)| at).find(|&at| {
        let after = &script[at + "options".len()..];
        if let Some(subscript) = after.strip_prefix('[') {
            let key = subscript.split(']').next().unwrap_or(subscript);
            return key.contains('$') && !script[..at].ends_with("${");
        }
        after
            .trim_start_matches('+')
            .strip_prefix("=(")
            .is_some_and(|value| value.split(')').next().unwrap_or(value).contains('$'))
    })
}

/// Bash evaluates the subscript in `a[$(cmd)]` wherever it reads a number or a
/// variable name, even from a value. `declare -a` reads `($(cmd))` like that.
fn find_quoted_subscript(script: &str) -> Option<usize> {
    let _any = substitution_after(script, 0)?;
    let bytes = script.as_bytes();
    let declares = ["declare", "typeset", "local", "readonly", "export"]
        .iter()
        .any(|name| script.contains(name));
    (1..bytes.len()).find(|&at| {
        let before = bytes[at - 1];
        let close = match bytes[at] {
            b'[' if before.is_ascii_alphanumeric() || before == b'_' => b']',
            b'(' if declares && b"='\"".contains(&before) => b')',
            _ => return false,
        };
        let mut depth = 0_usize;
        let end = bytes[at..].iter().position(|byte| {
            depth += usize::from(*byte == bytes[at]);
            depth -= usize::from(*byte == close);
            depth == 0
        });
        end.is_some_and(|length| holds_substitution(&script[at + 1..at + length]))
    })
}

/// `x='$(cmd)'; y="a[$x]"` builds the same subscript in two steps.
fn find_built_subscript(script: &str) -> Option<usize> {
    let _any = substitution_after(script, 0)?;
    let tree = BashTree::parse(script).ok()?;
    let mut stored = false;
    let mut subscript = None;
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        if node.kind() == "variable_assignment" {
            let text = node.text();
            stored |= holds_substitution(text);
            if text.split_once('[').is_some_and(|(_, rest)| rest.contains('$')) {
                subscript = Some(node.start_byte());
            }
        }
        pending.extend(node.children());
    }
    subscript.filter(|_| stored)
}

/// Whether `text` holds a whole `$(…)` or a pair of backticks. A lone one is
/// part of a pattern such as `[^`]`.
fn holds_substitution(text: &str) -> bool {
    text.split_once("$(").is_some_and(|(_, rest)| rest.contains(')')) || text.matches('`').count() > 1
}
