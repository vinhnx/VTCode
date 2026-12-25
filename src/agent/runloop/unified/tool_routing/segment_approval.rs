//! Saved approvals matched per command, for scripts of several commands.

use super::*;

/// Programs that no argument can make write a file or run another program.
/// Narrower than the read-only list, which validates the options it sees:
/// `find -delete`, `sort -o`, `sed -i` and `rg --pre` are why.
const PROGRAMS_WITHOUT_SIDE_EFFECTS: &[&str] = &[
    "basename", "cat", "cd", "cut", "df", "dirname", "du", "echo", "egrep", "false", "fgrep", "grep", "head", "jq",
    "ls", "nl", "pwd", "realpath", "stat", "tail", "tr", "true", "uname", "wc", "which", "whoami",
];

/// Read-only programs whose options the classifier validates, so an expansion
/// is safe where it cannot add an option. `sed` and `awk` stay out: their
/// script operand is code. So does `uniq`: its second operand is a file it writes.
const PROGRAMS_READ_ONLY_BY_OPTION: &[&str] = &["fd", "find", "rg", "sort"];

/// `command` with every expansion replaced by a letter, or `None` when one can
/// start a word, and so become an option, or split into more words.
fn without_inert_expansions(command: &str) -> Option<String> {
    let mut literal = String::with_capacity(command.len());
    let mut rest = command.chars().peekable();
    let (mut quote, mut word) = (None, String::new());
    while let Some(character) = rest.next() {
        literal.push(character);
        match character {
            '\\' if quote != Some('\'') => return None,
            '\'' | '"' if quote.is_none() => quote = Some(character),
            _ if quote == Some(character) => quote = None,
            '$' if quote != Some('\'') => {
                if quote.is_none() || word.is_empty() || word.starts_with('-') {
                    return None;
                }
                let braced = rest.next_if_eq(&'{').is_some();
                let mut name = String::new();
                while let Some(part) = rest.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    name.push(part);
                }
                if name.is_empty() || (braced && rest.next_if_eq(&'}').is_none()) {
                    return None;
                }
                literal.pop();
                literal.push('x');
            }
            _ if quote.is_none() && character.is_whitespace() => word.clear(),
            _ => word.push(character),
        }
    }
    Some(literal)
}

/// Whether `command` can only read, whatever its expansions hold.
fn only_reads(command: &str) -> bool {
    use vtcode_core::tools::tool_intent::{is_readonly_base_command, is_readonly_command_session_command};

    let Some(program) = command.split_whitespace().next() else {
        return false;
    };
    if !vtcode_core::command_safety::shell_parser::is_plain_command(command) {
        return false;
    }
    let classified = |text: &str| is_readonly_command_session_command(&serde_json::json!({ "command": text }));
    PROGRAMS_WITHOUT_SIDE_EFFECTS.contains(&program)
        || (!command.contains('$') && is_readonly_base_command(program) && classified(command))
        || (PROGRAMS_READ_ONLY_BY_OPTION.contains(&program)
            && without_inert_expansions(command).is_some_and(|text| classified(&text)))
}

/// Whether running `command` changes what the commands around it act on.
fn changes_directory(command: &str) -> bool {
    matches!(command.split_whitespace().next(), Some("cd" | "pushd" | "popd"))
}

/// One key per command the script runs, or `None` when saved approvals of
/// single commands cannot stand for the whole script.
fn segmented_shell_approval_keys(normalized_tool_name: &str, tool_args: Option<&Value>) -> Option<Vec<String>> {
    let scope_signature = extract_shell_permission_scope_signature(normalized_tool_name, tool_args)?;
    let command_words = extract_shell_approval_command_words(normalized_tool_name, tool_args)?;
    let script = match command_words.as_slice() {
        // Only a system shell in its plain form: a workspace `./bash`, an
        // environment prefix, or a trailing argument changes what runs.
        [shell, flags, script]
            if matches!(flags.as_str(), "-c" | "-lc")
                && matches!(
                    shell
                        .strip_prefix("/usr/bin/")
                        .or_else(|| shell.strip_prefix("/bin/"))
                        .unwrap_or(shell),
                    "sh" | "bash" | "zsh"
                ) =>
        {
            script.clone()
        }
        _ => extract_shell_command_text(normalized_tool_name, tool_args)?,
    };
    let commands = vtcode_core::command_safety::shell_parser::approvable_commands(&script)?;
    // Dropping the commands past the limit would run them unreviewed.
    if commands.len() > MAX_SEGMENTED_APPROVAL_KEYS {
        return None;
    }
    // The surrounding script decides what `$f` means and which directory a
    // command runs in, so the same text can act on another file, pass another
    // option, or feed `| xargs rm`. Reuse then needs a script that only reads.
    if commands
        .iter()
        .any(|command| command.contains(['$', '`']) || changes_directory(command))
        && !commands.iter().all(|command| only_reads(command))
    {
        return None;
    }
    Some(
        commands
            .into_iter()
            .map(|command| format!("{command}|{scope_signature}"))
            .collect(),
    )
}

pub(super) fn strip_default_scope_suffix(key: &str) -> Option<&str> {
    vtcode_core::tool_policy::strip_default_approval_scope(key)
}

pub(super) async fn persisted_segment_approval_hit_key(
    tool_registry: &ToolRegistry,
    normalized_tool_name: &str,
    tool_args: Option<&Value>,
) -> Option<String> {
    let keys = segmented_shell_approval_keys(normalized_tool_name, tool_args)?;

    for key in &keys {
        let has_match = tool_registry.has_persisted_approval(key).await || {
            let no_scope = strip_default_scope_suffix(key);
            if let Some(no_scope_key) = no_scope {
                tool_registry.has_persisted_approval(no_scope_key).await
            } else {
                false
            }
        };
        if !has_match {
            return None;
        }
    }

    Some(keys.join(", "))
}

pub(super) async fn persist_segment_approval_cache_keys(
    tool_registry: &ToolRegistry,
    tool_name: &str,
    normalized_tool_name: &str,
    tool_args: Option<&Value>,
) {
    let Some(approval_keys) = segmented_shell_approval_keys(normalized_tool_name, tool_args) else {
        return;
    };

    for approval_key in approval_keys {
        persist_approval_key_with_default_scope(
            tool_registry,
            tool_name,
            &approval_key,
            "Failed to persist segmented shell approval cache entry",
        )
        .await;
    }
}
