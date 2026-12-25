//! The exact shell text a command run executes.
//!
//! The executor and the approval prompt share this so the reviewed command is
//! the command that runs. Tokenizing and re-joining would quote operators
//! (`'&&'`), fold newlines, and make different scripts look the same.

use serde_json::Value;

/// Keep the caller's shell structure and append only the argv suffix that
/// `raw` does not already contain.
pub(crate) fn build_shell_command_string(raw: Option<&str>, parts: &[String]) -> String {
    let fallback = || shell_words::join(parts.iter().map(String::as_str));
    let Some(raw) = raw else {
        return fallback();
    };
    let Ok(raw_parts) = shell_words::split(raw) else {
        return fallback();
    };
    if parts.len() <= raw_parts.len() || !parts.starts_with(&raw_parts) {
        return raw.to_string();
    }
    let suffix = shell_words::join(parts[raw_parts.len()..].iter().map(String::as_str));
    format!("{raw} {suffix}")
}

/// The script a run with these arguments executes, or `None` when they carry
/// no command. A `raw_command` spelling is kept, exactly as at execution, where
/// one that contradicts the command is refused.
/// Text the executor would refuse to tokenize is returned unchanged, so a
/// reviewer still sees it.
pub fn executed_command_text(args: &Value) -> Option<String> {
    let command = super::normalized_command_value(args).ok().flatten();
    let raw = args
        .get("raw_command")
        .and_then(Value::as_str)
        .or_else(|| command.as_ref().and_then(Value::as_str));
    match super::command_words(args) {
        Ok(Some(parts)) => Some(build_shell_command_string(raw, &parts)),
        Ok(None) => None,
        Err(_) => raw.map(str::to_owned),
    }
}
