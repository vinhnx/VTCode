use super::normalize_permission_rule;
use crate::config::constants::tools;

/// Whether an allow rule is a blanket shell or delegation grant.
///
/// Auto permission review drops these rules when
/// [`vtcode_config::core::permissions::AutoPermissionConfig::drop_broad_allow_rules`]
/// is enabled. Command-specific interpreter and nested-run rules are handled
/// against the concrete request by [`command_is_broad_code_execution`].
#[must_use]
pub(super) fn is_broad_code_execution_allow_rule(raw: &str) -> bool {
    let normalized = normalize_permission_rule(raw).trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }

    if matches!(
        normalized.as_str(),
        "bash"
            | "bash(*)"
            | tools::UNIFIED_EXEC
            | tools::LEGACY_UNIFIED_EXEC
            | tools::LEGACY_COMMAND_SESSION
            | tools::EXEC_PTY_CMD
            | tools::EXEC_ALIAS
            | tools::CONTAINER_EXEC_ALIAS
            | tools::AGENT
            | tools::SPAWN_AGENT
            | tools::SPAWN_BACKGROUND_SUBPROCESS
    ) {
        return true;
    }

    let Some(specifier) = normalized.strip_prefix("bash(").and_then(|rule| rule.strip_suffix(')')) else {
        return false;
    };
    let mut question_marks = 0_usize;
    !specifier.is_empty()
        && specifier.chars().all(|character| match character {
            '*' => true,
            '?' => {
                question_marks += 1;
                true
            }
            _ => false,
        })
        && question_marks <= 1
        && (question_marks == 0 || specifier.contains('*'))
}

/// Whether a concrete shell command invokes an interpreter or a nested package
/// runner. Such commands execute arbitrary code and must not bypass auto
/// permission review through a command-specific allow rule.
#[must_use]
pub(super) fn command_is_broad_code_execution(command: &str) -> bool {
    command_words_are_broad(&command_words(command))
}

fn command_words_are_broad(words: &[&str]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    if words
        .iter()
        .any(|word| word.contains([';', '&', '|', '<', '>', '\n', '\r', '`']) || word.contains("$("))
    {
        return true;
    }
    let wrapper = executable_basename(first).to_ascii_lowercase();
    let unquoted_first = unquote_token(first);
    if unquoted_first != *first {
        let basename = executable_basename(unquoted_first).to_ascii_lowercase();
        if basename_is_interpreter(&basename) {
            return true;
        }
        if matches!(basename.as_str(), "npm" | "pnpm" | "yarn" | "cargo" | "uv") {
            let mut wrapped = Vec::with_capacity(words.len());
            wrapped.push(unquoted_first);
            wrapped.extend_from_slice(&words[1..]);
            return nested_run_words_are_broad(&wrapped);
        }
        if WRAPPER_EXECUTABLES.contains(&basename.as_str()) {
            let mut wrapped = Vec::with_capacity(words.len());
            wrapped.push(unquoted_first);
            wrapped.extend_from_slice(&words[1..]);
            return command_words_are_broad(&wrapped);
        }
        if unquoted_first.contains(char::is_whitespace) {
            return command_words_are_broad(&command_words(unquoted_first));
        }
    }
    if WRAPPER_EXECUTABLES.contains(&wrapper.as_str()) {
        return wrapped_command_start(words, &wrapper).is_some_and(|start| command_words_are_broad(&words[start..]));
    }
    INTERPRETER_PREFIXES
        .iter()
        .any(|prefix| interpreter_pattern_has_prefix(first, prefix))
        || nested_run_words_are_broad(words)
}

const INTERPRETER_PREFIXES: &[&str] = &[
    "python",
    "python3",
    "node",
    "nodejs",
    "ruby",
    "perl",
    "php",
    "deno",
    "bun",
    "bash",
    "sh",
    "zsh",
    "fish",
    "pwsh",
    "powershell",
];

const WRAPPER_EXECUTABLES: &[&str] = &[
    "env", "sudo", "command", "exec", "nohup", "time", "stdbuf", "nice", "xargs", "timeout", "xvfb-run", "setsid",
    "su", "runuser", "doas", "pkexec",
];

fn wrapped_command_start(words: &[&str], wrapper: &str) -> Option<usize> {
    let mut index = 1;
    let mut skipped_timeout_duration = false;
    while index < words.len() {
        let word = unquote_token(words[index]);
        if wrapper_terminal_option(wrapper, word) {
            return None;
        }
        if word == "--" {
            return (index + 1 < words.len()).then_some(index + 1);
        }
        if wrapper == "env" && word.contains('=') {
            index += 1;
            continue;
        }
        if matches!(wrapper, "su" | "runuser") && matches!(word, "-c" | "--command") {
            return (index + 1 < words.len()).then_some(index + 1);
        }
        if word.starts_with('-') {
            index += if wrapper_option_takes_value(wrapper, word) {
                2
            } else {
                1
            };
            continue;
        }
        if wrapper == "timeout" && !skipped_timeout_duration {
            skipped_timeout_duration = true;
            index += 1;
            continue;
        }
        return Some(index);
    }
    None
}

fn wrapper_terminal_option(wrapper: &str, word: &str) -> bool {
    if matches!(word, "--help" | "--version") {
        return true;
    }
    wrapper == "command" && matches!(word, "-v" | "-V" | "-h")
}

fn wrapper_option_takes_value(wrapper: &str, word: &str) -> bool {
    match wrapper {
        "env" => matches!(word, "-u" | "--unset"),
        "sudo" => matches!(
            word,
            "-u" | "--user"
                | "-g"
                | "--group"
                | "-h"
                | "--host"
                | "-p"
                | "--prompt"
                | "-C"
                | "--close-from"
                | "-D"
                | "--chdir"
        ),
        "timeout" => matches!(word, "-s" | "--signal" | "-k" | "--kill-after"),
        "xvfb-run" => matches!(word, "-e" | "--error-file" | "-n" | "--server-num" | "-s" | "--server-args"),
        "stdbuf" => matches!(word, "-i" | "--input" | "-o" | "--output" | "-e" | "--error"),
        "nice" => matches!(word, "-n" | "--adjustment"),
        "su" | "runuser" => matches!(word, "-u" | "--user" | "-c" | "--command" | "-s" | "--shell" | "-g" | "--group"),
        "doas" => matches!(word, "-u" | "-C"),
        _ => false,
    }
}

fn executable_basename(word: &str) -> &str {
    let token = unquote_token(word);
    let basename = token.rsplit(['/', '\\']).next().unwrap_or(token);
    basename
        .strip_suffix(".cmd")
        .or_else(|| basename.strip_suffix(".exe"))
        .or_else(|| basename.strip_suffix(".bat"))
        .or_else(|| basename.strip_suffix(".ps1"))
        .unwrap_or(basename)
}

fn basename_is_interpreter(basename: &str) -> bool {
    let basename = basename.to_ascii_lowercase();
    INTERPRETER_PREFIXES.iter().any(|prefix| {
        basename
            .strip_prefix(prefix)
            .is_some_and(|rest| interpreter_suffix_is_broad(rest, false))
    })
}

fn interpreter_pattern_has_prefix(command: &str, prefix: &str) -> bool {
    let (token, args) = split_executable_token(command);
    let token = unquote_token(token);
    let basename = token.rsplit(['/', '\\']).next().unwrap_or(token).to_ascii_lowercase();
    let Some(rest) = basename.strip_prefix(prefix) else {
        return false;
    };
    interpreter_suffix_is_broad(rest, !args.is_empty())
}

fn nested_run_words_are_broad(words: &[&str]) -> bool {
    let Some(token) = words.first() else {
        return false;
    };
    let basename = executable_basename(token).to_ascii_lowercase();
    let subcommands = match basename.as_str() {
        "npm" | "pnpm" | "yarn" => &["run", "run-script"][..],
        "cargo" | "uv" => &["run"][..],
        _ => return false,
    };
    let words = &words[1..];
    let mut reaches_run = vec![false; words.len() + 1];
    for index in (0..words.len()).rev() {
        let word = unquote_token(words[index]);
        reaches_run[index] = if word.starts_with('+') {
            reaches_run[index + 1]
        } else if word.starts_with('-') {
            if word.contains('=') {
                reaches_run[index + 1]
            } else {
                // Unknown option arity is ambiguous: explore both parses so a
                // value named `run` cannot hide a later real subcommand. This
                // may add classifier review, but it cannot bypass the filter.
                match global_option_kind(&basename, word) {
                    GlobalOptionKind::Value => reaches_run.get(index + 2).copied().unwrap_or(false),
                    GlobalOptionKind::Boolean => reaches_run[index + 1],
                    GlobalOptionKind::Unknown => {
                        reaches_run[index + 1] || reaches_run.get(index + 2).copied().unwrap_or(false)
                    }
                }
            }
        } else {
            subcommands.contains(&word)
        };
    }
    reaches_run[0]
}

enum GlobalOptionKind {
    Value,
    Boolean,
    Unknown,
}

fn global_option_kind(runner: &str, word: &str) -> GlobalOptionKind {
    const BOOLEAN_OPTIONS: &[&str] = &[
        "--silent",
        "--quiet",
        "--verbose",
        "--no-progress",
        "--offline",
        "--frozen-lockfile",
        "--json",
        "--help",
        "--version",
        "-h",
        "-V",
        "-q",
        "-v",
        "--workspace-root",
        "--use-yarnrc",
    ];
    if BOOLEAN_OPTIONS.contains(&word) {
        return GlobalOptionKind::Boolean;
    }
    let value_options: &[&str] = match runner {
        "npm" => &[
            "--prefix",
            "--workspace",
            "-w",
            "--userconfig",
            "--cache",
            "--registry",
            "--loglevel",
            "--location",
            "--omit",
        ],
        "pnpm" => &["--dir", "--prefix", "--registry", "--loglevel"],
        "yarn" => &["--cwd", "--prefix", "--registry", "--loglevel"],
        "cargo" => &[
            "--manifest-path",
            "--target",
            "--target-dir",
            "--features",
            "--config",
            "--env",
            "--color",
            "-j",
            "--jobs",
        ],
        "uv" => &["--directory", "--project", "--config-file", "--color", "--python"],
        _ => &[],
    };
    if value_options.contains(&word) {
        GlobalOptionKind::Value
    } else {
        GlobalOptionKind::Unknown
    }
}

fn unquote_token(token: &str) -> &str {
    token
        .strip_prefix('"')
        .and_then(|token| token.strip_suffix('"'))
        .or_else(|| token.strip_prefix('\'').and_then(|token| token.strip_suffix('\'')))
        .unwrap_or(token)
}

fn split_executable_token(specifier: &str) -> (&str, &str) {
    let mut index = 0;
    let mut quote = None;
    let mut escaped = false;
    while index < specifier.len() {
        let Some(next) = specifier[index..].chars().next() else {
            break;
        };
        if escaped {
            escaped = false;
            index += next.len_utf8();
            continue;
        }
        if let Some(active_quote) = quote {
            if next == active_quote {
                quote = None;
            }
            index += next.len_utf8();
            continue;
        }
        if next == '['
            && let Some(after_class) = consume_glob_class(&specifier[index..])
        {
            index = specifier.len() - after_class.len();
            continue;
        }
        match next {
            '\'' | '"' => quote = Some(next),
            '\\' => escaped = true,
            character if character.is_whitespace() => return specifier.split_at(index),
            _ => {}
        }
        index += next.len_utf8();
    }
    (specifier, "")
}

fn command_words(mut input: &str) -> Vec<&str> {
    let mut words = Vec::new();
    loop {
        input = input.trim_start();
        if input.is_empty() {
            return words;
        }
        let (word, rest) = split_executable_token(input);
        words.push(word);
        input = rest;
    }
}

fn interpreter_suffix_is_broad(mut rest: &str, has_args: bool) -> bool {
    let mut consumed_wildcard = false;
    let mut consumed_version = false;
    let mut consumed_abi = false;
    let mut consumed_exe = false;
    loop {
        while let Some(next) = rest.chars().next() {
            if next == '?' {
                rest = &rest[next.len_utf8()..];
                consumed_wildcard = true;
                continue;
            }
            if next == '[' {
                let Some(after_class) = consume_glob_class(rest) else {
                    return false;
                };
                rest = after_class;
                consumed_wildcard = true;
                continue;
            }
            break;
        }

        if !consumed_version && rest.starts_with(|character: char| character.is_ascii_digit()) {
            rest = &rest[1..];
            while rest.starts_with(|character: char| character.is_ascii_digit()) {
                rest = &rest[1..];
            }
            while rest.starts_with('.') && rest[1..].starts_with(|character: char| character.is_ascii_digit()) {
                rest = &rest[1..];
                while rest.starts_with(|character: char| character.is_ascii_digit()) {
                    rest = &rest[1..];
                }
            }
            consumed_version = true;
            continue;
        }

        if consumed_version && !consumed_abi && matches!(rest.chars().next(), Some('m' | 'd')) {
            rest = &rest[1..];
            consumed_abi = true;
            continue;
        }

        if !consumed_exe && let Some(after_exe) = rest.strip_prefix(".exe") {
            rest = after_exe;
            consumed_exe = true;
            continue;
        }
        break;
    }

    match rest.chars().next() {
        None => has_args || !consumed_wildcard,
        Some('*') => true,
        Some(_) => false,
    }
}

fn consume_glob_class(rest: &str) -> Option<&str> {
    let mut class_start = 1;
    if matches!(rest.as_bytes().get(class_start).copied(), Some(b'!')) {
        class_start += 1;
    }
    if rest.as_bytes().get(class_start) == Some(&b']') {
        class_start += 1;
    }
    let close = rest[class_start..].find(']')?;
    Some(&rest[class_start + close + 1..])
}

#[cfg(test)]
mod tests;
