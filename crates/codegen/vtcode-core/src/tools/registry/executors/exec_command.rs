//! Command construction for the exec tool family.
//!
//! Turns a tool payload into the concrete argv (or shell invocation) that gets
//! executed: command/args parsing, env override extraction, shell preference
//! resolution, and session-id generation. Split out of `exec_support.rs` so the
//! "how to run it" concerns live apart from response building and session book-
//! keeping.

use super::exec_support::validate_exec_session_id;
use crate::config::PtyConfig;
use crate::exec::code_executor::Language;
use crate::tools::registry::execution_attempts::COMMAND_SESSION_ID;
use crate::tools::shell::resolve_fallback_shell;
use anyhow::{Context, Result, anyhow};
use hashbrown::HashMap;
use serde_json::Value;
use std::path::PathBuf;

pub(super) struct PreparedExecCommand {
    pub(super) command: Vec<String>,
    pub(super) requested_command: Vec<String>,
    pub(super) display_command: String,
    pub(super) requested_command_display: String,
    /// The shell script the command executes.
    ///
    /// A compound command such as `cd /Volumes/Backup && rm --recursive Photos`
    /// keeps its shell structure only here: the tokenized argv alone cannot
    /// express the operator, so safety checks need the script text.
    pub(super) shell_script: String,
}

pub(super) fn parse_command_parts(
    payload: &serde_json::Map<String, Value>,
    missing_error: &str,
    empty_error: &str,
) -> Result<(Vec<String>, Option<String>)> {
    let normalized_payload = (!payload.contains_key("command")
        && (payload.contains_key("cmd")
            || payload.contains_key("raw_command")
            || payload.contains_key("command.0")
            || payload.contains_key("command.1")))
    .then(|| {
        crate::tools::command_args::normalize_shell_args(&Value::Object(payload.clone()))
            .map_err(|error| anyhow!(error))
    })
    .transpose()?;
    let payload = normalized_payload.as_ref().and_then(Value::as_object).unwrap_or(payload);

    let (mut parts, raw_command) = match payload.get("command") {
        Some(Value::String(command)) => {
            let parts = shell_words::split(command).context("Failed to parse command string")?;
            (parts, Some(command.to_string()))
        }
        Some(Value::Array(values)) => {
            let parts = values
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(|part| part.to_string())
                        .ok_or_else(|| anyhow!("command array must contain only strings"))
                })
                .collect::<Result<Vec<_>>>()?;
            (parts, None)
        }
        _ => match crate::tools::command_args::parse_indexed_command_parts(payload).map_err(|error| anyhow!(error))? {
            Some(indexed_parts) => (indexed_parts, None),
            None => return Err(anyhow!("{missing_error}")),
        },
    };

    if let Some(args_value) = payload.get("args") {
        let args_array = args_value.as_array().ok_or_else(|| anyhow!("args must be an array"))?;
        for value in args_array {
            let part = value.as_str().ok_or_else(|| anyhow!("args array must contain only strings"))?;
            parts.push(part.to_string());
        }
    }

    let collision_command = raw_command.as_deref().or_else(|| parts.first().map(String::as_str));
    if collision_command.is_some_and(crate::tools::names::is_apply_patch_shell_collision_command) {
        return Err(anyhow!(
            "apply_patch is a tool, not a shell executable. {}",
            crate::tools::apply_patch::APPLY_PATCH_ARGUMENT_CORRECTION
        ));
    }

    if parts.is_empty() {
        return Err(anyhow!("{empty_error}"));
    }

    // The shell runs `raw_command`, while policy checks read the command.
    if let Some(raw) = payload.get("raw_command").and_then(Value::as_str)
        && !raw_command_agrees(raw, raw_command.as_deref(), &parts)
    {
        return Err(anyhow!("raw_command does not match command; send the command once, without raw_command"));
    }

    Ok((parts, raw_command))
}

/// Whether `raw` is another spelling of the same command. Tokens are compared
/// only for text without shell syntax, because tokenizing `'&&'` and `&&` gives
/// the same words.
fn raw_command_agrees(raw: &str, command: Option<&str>, parts: &[String]) -> bool {
    let is_literal = |text: &str| text.chars().all(|c| c.is_alphanumeric() || " '\"-_./:,@%+".contains(c));
    command.is_some_and(|command| command.trim() == raw.trim())
        || raw == crate::tools::command_args::build_shell_command_string(command, parts)
        || (is_literal(raw)
            && command.is_none_or(is_literal)
            && shell_words::split(raw).is_ok_and(|words| words == parts))
}

pub(super) fn parse_exec_env_overrides(payload: &serde_json::Map<String, Value>) -> Result<HashMap<String, String>> {
    let Some(env_value) = payload.get("env") else {
        return Ok(HashMap::new());
    };

    match env_value {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| {
                let value = value.as_str().ok_or_else(|| anyhow!("env values must be strings"))?;
                Ok((key.clone(), value.to_string()))
            })
            .collect(),
        Value::Array(entries) => {
            let mut env = HashMap::new();
            for entry in entries {
                let object = entry.as_object().ok_or_else(|| anyhow!("env entries must be objects"))?;
                let name = object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| anyhow!("env entries must include a non-empty name"))?;
                let value = object
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("env entries must include a string value"))?;
                env.insert(name.to_string(), value.to_string());
            }
            Ok(env)
        }
        _ => Err(anyhow!("env must be an object or array of {{name, value}} entries")),
    }
}

pub(super) fn resolve_shell_preference(pref: Option<&str>, config: &PtyConfig) -> String {
    pref.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            config
                .preferred_shell
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(resolve_fallback_shell)
}

pub(super) fn resolve_shell_preference_with_zsh_fork(pref: Option<&str>, config: &PtyConfig) -> Result<String> {
    if let Some(zsh_path) = config.zsh_fork_shell_path()? {
        return Ok(zsh_path.to_string());
    }

    Ok(resolve_shell_preference(pref, config))
}

fn normalized_shell_name(shell: &str) -> String {
    PathBuf::from(shell)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(shell)
        .to_lowercase()
}

/// The shell script a command executes.
///
/// `raw_command` is the command string the caller provided and `parts` its
/// tokenized form. The script keeps the caller's shell structure, which the
/// tokenized argv alone cannot express. `parse_command_parts` already refused a
/// `raw_command` payload field that contradicts the command, so the approval
/// path and the execution path classify the same script.
pub(super) fn shell_script_text(
    payload: &serde_json::Map<String, Value>,
    raw_command: Option<&str>,
    parts: &[String],
) -> String {
    let raw = payload.get("raw_command").and_then(|value| value.as_str()).or(raw_command);
    crate::tools::command_args::build_shell_command_string(raw, parts)
}

fn shell_command_flag(shell_program: &str, normalized_shell: &str) -> String {
    if should_use_windows_command_tokenizer(Some(shell_program)) {
        match normalized_shell {
            "cmd" | "cmd.exe" => "/C".to_string(),
            "powershell" | "powershell.exe" | "pwsh" => "-Command".to_string(),
            _ => "-c".to_string(),
        }
    } else {
        "-c".to_string()
    }
}

fn command_display_for_shell(parts: &[String], shell_program: &str) -> String {
    if should_use_windows_command_tokenizer(Some(shell_program)) {
        join_windows_command(parts)
    } else {
        shell_words::join(parts.iter().map(|part| part.as_str()))
    }
}

pub(super) fn prepare_exec_command(
    payload: &serde_json::Map<String, Value>,
    shell_program: &str,
    login_shell: bool,
    mut command: Vec<String>,
    auto_raw_command: Option<String>,
) -> PreparedExecCommand {
    let requested_command = command.clone();

    let normalized_shell = normalized_shell_name(shell_program);
    let existing_shell = command.first().map(|existing| normalized_shell_name(existing));

    let command_string = shell_script_text(payload, auto_raw_command.as_deref(), &command);
    // Re-joining shell-split tokens quotes operators (`'2>&1' '|'`), so a
    // wrapped request is displayed as the script text that actually runs.
    let wraps_in_shell = existing_shell != Some(normalized_shell.clone());
    let requested_command_display = if wraps_in_shell {
        command_string.clone()
    } else {
        command_display_for_shell(&requested_command, shell_program)
    };

    if wraps_in_shell {
        let mut shell_invocation = Vec::with_capacity(4);
        shell_invocation.push(shell_program.to_string());

        if login_shell && !should_use_windows_command_tokenizer(Some(shell_program)) {
            shell_invocation.push("-l".to_string());
        }

        shell_invocation.push(shell_command_flag(shell_program, &normalized_shell));
        shell_invocation.push(command_string.clone());
        command = shell_invocation;
    }

    PreparedExecCommand {
        display_command: command_display_for_shell(&command, shell_program),
        requested_command_display,
        command,
        requested_command,
        shell_script: command_string,
    }
}

pub(super) fn code_language_from_args(args: &Value) -> Language {
    let language_str = args
        .get("language")
        .or_else(|| args.get("lang"))
        .and_then(|v| v.as_str())
        .unwrap_or("python3");

    match language_str {
        "python3" | "python" => Language::Python3,
        "javascript" | "js" => Language::JavaScript,
        _ => Language::Python3,
    }
}

/// Check if a command is a file display command that should have limited output.
/// Returns suggested max_tokens if the command is a file display command without explicit limits.
pub fn suggest_max_tokens_for_command(cmd: &str) -> Option<usize> {
    let trimmed = cmd.trim().to_lowercase();

    if trimmed.contains("head") || trimmed.contains("tail") || trimmed.contains("| ") {
        return None;
    }

    let file_display_cmds = ["cat ", "bat ", "type "];

    for prefix in &file_display_cmds {
        if trimmed.starts_with(prefix) {
            return Some(250);
        }
    }

    None
}

fn should_use_windows_command_tokenizer(shell: Option<&str>) -> bool {
    if cfg!(windows) {
        if let Some(s) = shell {
            let lower = s.to_lowercase();
            return lower.contains("cmd") || lower.contains("powershell") || lower.contains("pwsh");
        }
        return true;
    }
    false
}

fn join_windows_command(parts: &[String]) -> String {
    parts.join(" ")
}

pub(super) fn parse_pty_dimension(name: &str, value: Option<&Value>, default: u16) -> Result<u16> {
    match value {
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| anyhow!("{name} must be a number"))?;
            Ok(n as u16)
        }
        None => Ok(default),
    }
}

fn generate_session_id(prefix: &str) -> String {
    format!("{}-{}", prefix, &uuid::Uuid::new_v4().to_string()[..8])
}

pub(super) fn resolve_exec_run_session_id(payload: &serde_json::Map<String, Value>) -> Result<String> {
    if let Some(requested) = crate::tools::command_args::session_id_text_from_payload(payload) {
        return validate_exec_session_id(requested, "exec_command run").map(str::to_string);
    }
    let assigned = COMMAND_SESSION_ID.try_with(Clone::clone).ok().flatten();
    Ok(assigned.unwrap_or_else(|| generate_session_id("run")))
}

#[cfg(test)]
mod patch_shell_rejection_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patch_shell_parser_rejects_direct_and_quoted_names_before_launch() {
        for command in [
            "apply_patch <<'PATCH'\n*** Begin Patch\n*** End Patch\nPATCH",
            "'applypatch' foo",
            "/tmp/apply_patch foo",
        ] {
            let args = json!({"command":command});
            let error =
                parse_command_parts(args.as_object().unwrap(), "missing", "empty").expect_err("reject before launch");
            assert!(error.to_string().contains("apply_patch is a tool"));
        }
        assert!(
            parse_command_parts(json!({"command":"printf '%s' apply_patch"}).as_object().unwrap(), "missing", "empty")
                .is_ok()
        );
    }

    /// The reviewer reads `executed_command_text` and the launch uses the parsed
    /// parts, so both must pick the same command from ambiguous arguments.
    #[test]
    fn the_reviewed_text_is_the_script_the_executor_builds() {
        for args in [
            json!({"command": ["rm", "-rf", "x"], "cmd": "echo hi there"}),
            json!({"command": "rm x", "cmd": "echo hi there"}),
            json!({"command.0": "rm", "command.1": "x", "cmd": "echo hi"}),
            json!({"command.1": "rm", "command.2": "x"}),
            json!({"cmd": "echo a && rm b", "args": ["c d"]}),
            json!({"raw_command": "echo a && rm b"}),
            json!({"cmd": "git status", "raw_command": "git status"}),
            json!({"command": ["ls", "a b"], "raw_command": "ls 'a b'"}),
        ] {
            let payload = args.as_object().expect("payload object");
            let (parts, raw) = parse_command_parts(payload, "missing", "empty").expect("valid command");
            let executed = shell_script_text(payload, raw.as_deref(), &parts);
            assert_eq!(
                crate::tools::command_args::executed_command_text(&args).as_deref(),
                Some(executed.as_str()),
                "{args}"
            );
        }
    }

    #[test]
    fn a_raw_command_that_contradicts_the_command_is_refused() {
        for args in [
            json!({"command": "ls src", "raw_command": "rm -rf x"}),
            json!({"cmd": "ls src", "raw_command": "rm -rf x"}),
            json!({"command": ["ls", "src"], "raw_command": "rm -rf x"}),
            json!({"command": ["echo", "&&", "rm", "x"], "raw_command": "echo && rm x"}),
            json!({"command": "echo '&&' rm x", "raw_command": "echo && rm x"}),
            json!({"command": ["ls", "*"], "raw_command": "ls *"}),
            json!({"command.0": "ls", "command.1": "src", "raw_command": "rm -rf x"}),
            json!({"command": "ls", "args": ["src"], "raw_command": "ls src; rm x"}),
        ] {
            let payload = args.as_object().expect("payload object");
            let error = parse_command_parts(payload, "missing", "empty").expect_err("contradiction must not launch");
            assert!(error.to_string().contains("raw_command"), "{args}: {error}");
        }
        for args in [
            json!({"command": "ls src && pwd", "raw_command": "ls src && pwd"}),
            json!({"command": ["ls", "-la", "src"], "raw_command": "ls  -la src"}),
            json!({"command": "ls", "args": ["src"], "raw_command": "ls"}),
            json!({"command": "ls", "args": ["src"], "raw_command": "ls src"}),
        ] {
            let payload = args.as_object().expect("payload object");
            assert!(parse_command_parts(payload, "missing", "empty").is_ok(), "{args}");
        }
    }
}
