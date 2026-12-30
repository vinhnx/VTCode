//! Scripts that a command hands to a shell as text.

use std::borrow::Cow;

use super::{other_readings, unwrap_command_prefix};
use crate::command_safety::vanishing_words::unquote;

/// Most `eval`, `trap`, and `emulate` words in one nested script. Each can hold another
/// script, so the limit bounds the recursion.
const MAX_BUILTIN_SCRIPTS: usize = 16;

pub(in crate::command_safety) fn nests_too_many_scripts(script: &str) -> bool {
    let count: usize = ["eval", "trap", "emulate"]
        .iter()
        .map(|builtin| script.matches(builtin).count())
        .sum();
    count > MAX_BUILTIN_SCRIPTS
}

/// The script that `command` hands to a shell, without its outer quotes:
/// `sh -c '…'`, `eval …`, `trap '…' EXIT`, or `emulate zsh -c '…'`.
pub(super) fn nested_script(command: &[String]) -> Option<Cow<'_, str>> {
    nested_shell_script(command)
        .map(strip_nested_script_quotes)
        .or_else(|| builtin_script(command).map(Cow::Owned))
}

/// The words that `eval`, `trap`, or `emulate` runs as a script once they are
/// joined with spaces. A repeated `eval` runs the same words.
pub(in crate::command_safety) fn script_words(command: &[String]) -> Option<&[String]> {
    let (builtin, mut words) = command.split_first()?;
    match builtin.as_str() {
        "eval" => {
            while let [word, rest @ ..] = words
                && matches!(word.as_str(), "eval" | "--")
            {
                words = rest;
            }
        }
        "trap" => {
            if words.first().is_some_and(|word| word == "--") {
                words = &words[1..];
            }
            // Signals follow the handler, and `-` resets them.
            words = words.get(..1).filter(|handler| handler[0] != "-")?;
        }
        "emulate" => {
            let flag = words
                .iter()
                .position(|word| word.starts_with('-') && !word.starts_with("--") && word.ends_with('c'))?;
            words = words.get(flag + 1..flag + 2)?;
        }
        _ => return None,
    }
    (!words.is_empty()).then_some(words)
}

/// [`script_words`] joined, without the quotes that a parsed script keeps.
fn builtin_script(command: &[String]) -> Option<String> {
    let words: Vec<String> = script_words(command)?.iter().map(|word| unquote(word)).collect();
    let script = words.join(" ");
    // `trap '' INT` ignores the signal.
    (!script.trim().is_empty()).then_some(script)
}

/// [`builtin_script`] for a command that may wrap or quote the builtin.
pub(in crate::command_safety) fn builtin_scripts(command: &[String]) -> Vec<String> {
    std::iter::once(command)
        .chain(other_readings(command).iter().map(Vec::as_slice))
        .filter_map(|reading| builtin_script(unwrap_command_prefix(reading)?))
        .collect()
}

/// Return the inline script of a `bash`/`sh`/`zsh -c` style command.
///
/// The returned slice is raw argument text, so it may still carry the shell
/// quotes around the script; run it through [`strip_nested_script_quotes`]
/// before analyzing its contents. Delegates to the one canonical recognizer
/// so the approval layer and the sandbox preflight cannot disagree about which
/// flags carry a script (`-lic`, `-icl`, `-x -c`, `env bash -c`, …).
pub(super) fn nested_shell_script(command: &[String]) -> Option<&str> {
    crate::command_safety::shell_parser::shell_inline_script(command)
}

/// Read a nested `-c` script without the quotes that made it one argument.
///
/// `parse_shell_commands` preserves raw argument text, so a nested script
/// arrives as `'…'`, `"…"`, or a mix. The shell removes those quotes before
/// running the script, so analyzing the quoted blob would both miss the real
/// commands and mistake quoted glob characters for a dynamic executable. A
/// script of several words comes from argv and has only its own quotes.
pub(in crate::command_safety) fn strip_nested_script_quotes(script: &str) -> Cow<'_, str> {
    let is_one_word =
        script.contains(['\'', '"', '\\']) && shell_words::split(script).is_ok_and(|words| words.len() == 1);
    if is_one_word {
        Cow::Owned(unquote(script))
    } else {
        Cow::Borrowed(script)
    }
}
