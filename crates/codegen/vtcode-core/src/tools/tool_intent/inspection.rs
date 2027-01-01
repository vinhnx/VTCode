//! Command shapes admitted in an unattended, inspection-only session.
//!
//! `vtcode review` runs without a person to approve calls and reads code its
//! author may not trust. The planning classifier is too wide for that: it
//! counts builds, tests, and `./tool --version` as read-only, and each of
//! those runs code from the workspace. This gate starts from the same
//! classifier and also requires a known inspection program.

use super::readonly::{command_words_are_readonly, is_readonly_base_command, static_shell_command_words};
use crate::tools::command_args::shell_command_text_with_args;
use serde_json::Value;

/// Explain why a command call is not a pure inspection, or `None` when it is.
#[must_use]
pub(crate) fn inspection_command_rejection(args: &Value) -> Option<String> {
    if let Some(option) = expanded_execution_option(args) {
        return Some(format!("`{option}` is not available"));
    }
    let Some(commands) = shell_command_text_with_args(args).and_then(|text| static_shell_command_words(&text)) else {
        return Some(
            "the command uses shell syntax that cannot be proven static (unquoted globs, `$` expansions, \
             substitutions, file redirections, or `&`)"
                .to_owned(),
        );
    };
    commands
        .iter()
        .find(|words| !is_inspection_command(words))
        .map(|words| format!("`{}` is not an inspection command", shell_words::join(words)))
}

/// Call options that widen what an otherwise harmless command can do.
fn expanded_execution_option(args: &Value) -> Option<&'static str> {
    let enabled = |key: &str| args.get(key).and_then(Value::as_bool) == Some(true);
    let present = |key: &str| args.get(key).is_some_and(|value| !value.is_null());
    if args
        .get("sandbox_permissions")
        .is_some_and(|value| !value.is_null() && value.as_str() != Some("use_default"))
    {
        return Some("sandbox_permissions");
    }
    if present("additional_permissions") {
        return Some("additional_permissions");
    }
    if present("shell") {
        return Some("shell");
    }
    // A terminal makes git and other tools start the configured pager.
    ["tty", "background", "stdin"].into_iter().find(|key| enabled(key))
}

/// The program must be named bare: a path (`./git`) or an environment prefix
/// can select a program or a hook that the workspace supplies.
fn is_inspection_command(words: &[String]) -> bool {
    let Some(program) = words.first().map(String::as_str) else {
        return false;
    };
    if program == "gh" {
        return is_pull_request_read(words);
    }
    (matches!(program, "git" | "command") || is_readonly_base_command(program)) && command_words_are_readonly(words)
}

/// `gh pr view` / `gh pr diff`, without the flag that opens a browser.
fn is_pull_request_read(words: &[String]) -> bool {
    matches!(words, [_, group, action, ..] if group == "pr" && matches!(action.as_str(), "view" | "diff"))
        && !words.iter().skip(3).any(|word| {
            word.starts_with("--web") || (word.starts_with('-') && !word.starts_with("--") && word.contains('w'))
        })
}

#[cfg(test)]
mod tests {
    use super::inspection_command_rejection;
    use serde_json::json;

    #[test]
    fn admits_the_commands_the_review_prompt_asks_for() {
        for command in [
            "git diff",
            "git diff --cached",
            "git status --short",
            "git rev-parse --verify HEAD",
            "git show HEAD",
            "git diff main...HEAD",
            "git -C sub log --oneline",
            "gh pr view 12",
            "gh pr diff https://github.com/o/r/pull/12",
            "cat src/main.rs | head -40",
            "sed -n '1,80p' src/main.rs",
            "rg -n 'fn main' src && ls -la",
        ] {
            assert_eq!(inspection_command_rejection(&json!({"cmd": command})), None, "{command}");
        }
    }

    #[test]
    fn refuses_writers_launchers_and_project_code() {
        for command in [
            "",
            "rm -rf src",
            "git commit -m x",
            "git diff --output=out.txt",
            "git grep -Osh pattern",
            "git -c core.pager=sh log",
            "git --git-dir=embedded status",
            "git --git-dir embedded status",
            "git diff > out.txt",
            "cat $(touch out)",
            "ls && touch out",
            // Read-only for planning, but these run code from the workspace.
            "cargo check",
            "cargo test",
            "npm test",
            "./tool --version",
            "./git diff",
            "/tmp/evil/cat README.md",
            "GIT_EXTERNAL_DIFF=./evil git diff",
            "env PATH=. git diff",
            "gh pr merge 12",
            "gh pr view 12 --web",
            "gh pr diff 12 -w",
            "gh api repos/o/r",
        ] {
            assert!(inspection_command_rejection(&json!({"cmd": command})).is_some(), "{command}");
        }
    }

    #[test]
    fn refuses_options_that_widen_execution() {
        for args in [
            json!({"cmd": "git diff", "sandbox_permissions": "bypass_sandbox"}),
            json!({"cmd": "git diff", "sandbox_permissions": 1}),
            json!({"cmd": "git diff", "additional_permissions": {"fs_write": ["/"]}}),
            json!({"cmd": "git diff", "shell": "./evil"}),
            json!({"cmd": "git diff", "tty": true}),
            json!({"cmd": "git diff", "background": true}),
            json!({"cmd": "cat", "stdin": true}),
        ] {
            assert!(inspection_command_rejection(&args).is_some(), "{args}");
        }
        let plain = json!({"cmd": "git diff", "sandbox_permissions": "use_default", "tty": false, "workdir": "."});
        assert_eq!(inspection_command_rejection(&plain), None);
    }
}
