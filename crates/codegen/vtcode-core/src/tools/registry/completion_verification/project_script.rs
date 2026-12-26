//! A project's own check scripts as verification evidence.
//!
//! A script name proves nothing about what the script does. Recognition here
//! only lets its exit status count as evidence: shell classification, planning
//! rules, and permissions still treat the call as an arbitrary command, and a
//! run that changes the workspace still leaves verification pending.

use std::path::Path;

use super::ToolRegistry;
use crate::tools::{command_args, tool_intent::readonly};

impl ToolRegistry {
    /// Whether `command` runs one of this project's check scripts and is not
    /// already a declared check, whose accounting has its own rules.
    pub(super) fn is_undeclared_project_check(&self, command: &str) -> bool {
        runs_project_check_script(command, self.workspace_root())
            && !self.harness_context.completion_verification.lock().requires_command(command)
    }
}

/// Accept one script, run alone and without arguments: arguments can select
/// another target or a mode that checks nothing, and any other command in the
/// line can hide the script's exit status.
fn runs_project_check_script(command: &str, workspace: &Path) -> bool {
    let Some(commands) = readonly::static_shell_command_words(command)
        .or_else(|| readonly::static_shell_command_words_with_output_plumbing(command))
    else {
        return false;
    };
    let [words] = commands.as_slice() else {
        return false;
    };
    let words = if words.first().is_some_and(|word| word == "uv") {
        command_args::uv_run_command_words(words).unwrap_or_default()
    } else {
        words.as_slice()
    };
    let (interpreter, script) = match words {
        [script] if script.contains('/') => (None, script),
        [interpreter, script]
            if matches!(interpreter.as_str(), "python" | "python3" | "bash" | "sh" | "node" | "ruby") =>
        {
            (Some(interpreter.as_str()), script)
        }
        _ => return false,
    };
    is_check_name(script, interpreter) && is_project_file(script, workspace)
}

fn is_check_name(script: &str, interpreter: Option<&str>) -> bool {
    let path = Path::new(script);
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    match stem.split(['_', '-']).next() {
        Some("check" | "verify") => true,
        // Running a pytest-style file directly defines its tests, runs none,
        // and exits 0. `python3 -m unittest` and `pytest` remain verifiers.
        Some("test") => {
            !matches!(interpreter, Some("python" | "python3")) && path.extension().is_none_or(|ext| ext != "py")
        }
        _ => false,
    }
}

/// Resolve symlinks so a link inside the project cannot name a file outside it.
fn is_project_file(script: &str, workspace: &Path) -> bool {
    let (Ok(script), Ok(workspace)) =
        (vtcode_commons::canonicalize(workspace.join(script)), vtcode_commons::canonicalize(workspace))
    else {
        return false;
    };
    script.starts_with(&workspace) && script.is_file()
}
