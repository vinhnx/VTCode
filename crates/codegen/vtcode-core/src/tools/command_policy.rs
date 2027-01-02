use crate::config::CommandsConfig;
use regex::Regex;
use std::path::Path;
use tracing::warn;

#[derive(Clone)]
pub struct CommandPolicyEvaluator {
    allow: RuleSet,
    deny: RuleSet,
    /// No allow rule is configured, so anything not denied may run.
    allow_everything_else: bool,
}

impl CommandPolicyEvaluator {
    pub(crate) fn from_config(config: &CommandsConfig) -> Self {
        use crate::utils::merge_env_patterns as merge;

        let allow_prefixes = merge(&config.allow_list, "VTCODE_COMMANDS_ALLOW_LIST");
        let allow_regex = merge(&config.allow_regex, "VTCODE_COMMANDS_ALLOW_REGEX");
        let allow_glob = merge(&config.allow_glob, "VTCODE_COMMANDS_ALLOW_GLOB");
        let deny_regex = merge(&config.deny_regex, "VTCODE_COMMANDS_DENY_REGEX");
        let deny_glob = merge(&config.deny_glob, "VTCODE_COMMANDS_DENY_GLOB");
        // Deny prefix entries are matched against policy segments whose
        // leading `KEY=value` / `env` words are already stripped, so an entry
        // authored with an assignment prefix (`FOO=1 rm`) would never match.
        // Normalize the entry the same way; this is fail-safe because it can
        // only widen deny matching, never narrow it.
        let deny_prefixes = merge(&config.deny_list, "VTCODE_COMMANDS_DENY_LIST")
            .into_iter()
            .map(|pattern| {
                let words: Vec<String> = pattern.split_whitespace().map(str::to_string).collect();
                crate::tools::command_args::command_words_after_environment_prefix(&words).join(" ")
            })
            .collect();

        Self {
            // Judged on the configured patterns: an allow rule that does not
            // compile must not open everything.
            allow_everything_else: allow_prefixes.is_empty() && allow_regex.is_empty() && allow_glob.is_empty(),
            allow: RuleSet {
                prefixes: allow_prefixes,
                regexes: compile_patterns(&allow_regex, &allow_glob),
            },
            deny: RuleSet {
                prefixes: deny_prefixes,
                regexes: compile_patterns(&deny_regex, &deny_glob),
            },
        }
    }

    pub(crate) fn allows(&self, command: &[String]) -> bool {
        if command.is_empty() {
            return false;
        }
        // Preserve argv boundaries when checking a direct executable. Joining
        // raw arguments would let punctuation inside an argument (for example
        // Python's `;` or a quoted string) look like shell operators. Explicit
        // shell wrappers are handled separately so their script still receives
        // segment-level validation.
        let command_text =
            shell_script_from_argv(command).unwrap_or_else(|| shell_words::join(command.iter().map(String::as_str)));
        self.allows_text(&command_text)
    }

    pub(crate) fn allows_text(&self, command_text: &str) -> bool {
        let cmd = command_text.trim();
        if cmd.is_empty() {
            return false;
        }

        // Deny takes precedence. Every shell segment is evaluated so chained,
        // piped, or list-joined commands cannot ride on an earlier match.
        let segments = policy_segments(cmd);
        let denied = segments
            .iter()
            .flat_map(|segment| std::iter::once(&segment.text).chain(&segment.without_expansions))
            .any(|text| self.deny.matches(text));
        if denied {
            return false;
        }
        if self.allow_everything_else {
            return true;
        }

        // Each segment must independently match an allow rule. The harness's
        // exact, statically validated pipefail setup only makes status
        // stricter, so it needs no executable grant; the deny rules above
        // still cover it.
        let verifier_setup = crate::tools::tool_intent::activity::pipefail_verifier_pipeline(cmd).is_some();
        segments.iter().enumerate().all(|(index, segment)| {
            (index == 0 && verifier_setup && segment.text == "set -o pipefail") || self.allow.matches(&segment.text)
        })
    }
}

/// Rules of one kind, allow or deny.
#[derive(Clone)]
struct RuleSet {
    prefixes: Vec<String>,
    /// Configured regexes and compiled globs.
    regexes: Vec<Regex>,
}

impl RuleSet {
    fn matches(&self, command: &str) -> bool {
        self.prefixes
            .iter()
            .any(|prefix| !prefix.is_empty() && command.starts_with(prefix))
            || self.regexes.iter().any(|regex| regex.is_match(command))
    }
}

/// Return the script carried by an explicit shell invocation.
///
/// The exec tool accepts both a regular argv request (`["printf", "ok"]`) and
/// an already-constructed shell request (`["/bin/sh", "-lc", "printf ok"]`).
/// Command policy must inspect the script in the latter form; matching the
/// wrapper itself would reject safe commands and could also hide a denied
/// command behind the shell name.
fn shell_script_from_argv(command: &[String]) -> Option<String> {
    let program = command.first()?;
    let basename = Path::new(program).file_name()?.to_str()?.to_ascii_lowercase();
    let shell_kind = shell_invocation_kind(basename.as_str())?;

    let flag_index = command.iter().enumerate().skip(1).find_map(|(index, argument)| {
        let is_command_flag = match shell_kind {
            ShellInvocationKind::Posix => {
                argument == "-c"
                    || (argument.starts_with('-')
                        && !argument.starts_with("--")
                        && argument.as_bytes().get(1..).is_some_and(|flags| flags.contains(&b'c')))
            }
            ShellInvocationKind::Cmd => argument.eq_ignore_ascii_case("/c") || argument.eq_ignore_ascii_case("/k"),
            ShellInvocationKind::PowerShell => {
                matches!(argument.to_ascii_lowercase().as_str(), "-command" | "-c" | "-encodedcommand" | "-e")
            }
        };
        is_command_flag.then_some(index)
    })?;

    command.get(flag_index + 1).cloned()
}

/// Return whether argv explicitly names a supported shell, even when it does
/// not carry a `-c` script. Callers use this to preserve the user's shell
/// boundary while selecting the policy representation.
pub(crate) fn is_shell_argv(command: &[String]) -> bool {
    command
        .first()
        .and_then(|program| Path::new(program).file_name())
        .and_then(|name| name.to_str())
        .is_some_and(|name| shell_invocation_kind(name.to_ascii_lowercase().as_str()).is_some())
}

#[derive(Clone, Copy)]
enum ShellInvocationKind {
    Posix,
    Cmd,
    PowerShell,
}

/// Single source of truth for the shells command policy understands.
///
/// Both [`shell_script_from_argv`] and [`is_shell_argv`] branch on this, so a
/// newly supported shell cannot be added to one path but missed in the other
/// (which would hide a denied command behind the shell name or reject a safe
/// command). Input must already be lowercased.
fn shell_invocation_kind(lowered_basename: &str) -> Option<ShellInvocationKind> {
    // The POSIX-style name list lives in `vtcode-safety` so command policy, the
    // approval layer, and the sandbox preflight cannot disagree about which
    // programs carry an inline `-c` script.
    if crate::command_safety::is_inline_script_shell(lowered_basename) {
        return Some(ShellInvocationKind::Posix);
    }
    match lowered_basename {
        "cmd" | "cmd.exe" => Some(ShellInvocationKind::Cmd),
        "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe" => Some(ShellInvocationKind::PowerShell),
        _ => None,
    }
}

/// One command of a shell script, as the text policy rules match against.
struct PolicySegment {
    text: String,
    /// The text without the unquoted expansions that an unset variable would
    /// remove. `git ${X} push` can run `git push`, so deny rules match these
    /// readings too. Allow rules never do: that would widen them.
    without_expansions: Vec<String>,
}

/// Split a command string into its shell segments so prefix/regex policy
/// rules apply to every chained, piped, or list-joined command rather than
/// only to the first. Falls back to the whole string when the parser cannot
/// handle the syntax, preserving the previous whole-string behavior.
fn policy_segments(command_text: &str) -> Vec<PolicySegment> {
    match crate::command_safety::shell_parser::parse_shell_commands(command_text) {
        Ok(segments) if !segments.is_empty() => segments
            .into_iter()
            .map(|argv| {
                // The shell parser keeps leading `KEY=value` assignments as
                // words so intent/activity classification can inspect injection
                // keys. For policy matching they are the command's environment,
                // not its executable: strip them so `FOO=bar rg …` still matches
                // the allow rule for `rg` (shared helper, single source of truth).
                let words = crate::tools::command_args::command_words_after_environment_prefix(&argv);
                PolicySegment {
                    text: words.join(" "),
                    without_expansions: crate::command_safety::without_vanishing_words(words)
                        .iter()
                        .map(|words| words.join(" "))
                        .collect(),
                }
            })
            .collect(),
        _ => vec![PolicySegment {
            text: command_text.to_string(),
            without_expansions: Vec::new(),
        }],
    }
}

fn compile_patterns(regexes: &[String], globs: &[String]) -> Vec<Regex> {
    let globs = globs.iter().map(|glob| {
        let escaped = regex::escape(glob);
        format!("^{}$", escaped.replace(r"\*", ".*").replace(r"\?", "."))
    });
    regexes
        .iter()
        .cloned()
        .chain(globs)
        .filter_map(|pattern| {
            Regex::new(&pattern)
                .inspect_err(|error| warn!(%error, %pattern, "Ignoring invalid command pattern"))
                .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CommandsConfig;

    #[test]
    fn verifier_pipefail_setup_preserves_stage_permissions_and_denials() {
        let config = CommandsConfig {
            allow_list: vec!["cargo check".into(), "grep".into()],
            allow_regex: vec![],
            allow_glob: vec![],
            deny_list: vec![],
            deny_regex: vec![],
            deny_glob: vec![],
            ..Default::default()
        };
        let evaluator = CommandPolicyEvaluator::from_config(&config);
        let valid = "set -o pipefail && cargo check | grep warning";
        assert!(evaluator.allows_text(valid));
        for denied in [
            "set -o pipefail && cargo build | grep warning",
            "set -o pipefail && cargo check | wc -l",
            "set -o pipefail && cargo check | grep warning; true",
            "set +o pipefail && cargo check | grep warning",
            "set -o pipefail && cargo check | grep $(touch marker)",
        ] {
            assert!(!evaluator.allows_text(denied), "{denied}");
        }
        for denied_stage in ["set", "cargo", "grep"] {
            let mut denied = config.clone();
            denied.deny_list.push(denied_stage.into());
            assert!(!CommandPolicyEvaluator::from_config(&denied).allows_text(valid), "{denied_stage}");
        }
    }

    #[test]
    fn glob_allows_cargo_commands() {
        let mut config = CommandsConfig::default();
        config.allow_list.clear();
        config.allow_regex.clear();
        config.allow_glob = vec!["cargo *".to_string()];
        let evaluator = CommandPolicyEvaluator::from_config(&config);
        assert!(evaluator.allows_text("cargo fmt"));
        assert!(evaluator.allows(&["cargo".into(), "check".into()]));
    }

    /// Environment-assignment prefixes are the command's environment, not its
    /// executable: `FOO=bar rg …` / `IFS= read …` must still match the allow
    /// rule for the real program. Regression guard for the shell parser keeping
    /// `KEY=value` words so intent/activity classification can inspect them.
    #[test]
    fn environment_prefix_does_not_block_allow_rules() {
        let prefix = CommandsConfig {
            allow_list: vec!["rg".into(), "read".into(), "printf".into()],
            ..Default::default()
        };
        let prefixed = CommandPolicyEvaluator::from_config(&prefix);
        assert!(prefixed.allows(&["LANG=C".into(), "rg".into(), "foo".into()]));
        assert!(prefixed.allows(&["IFS=".into(), "read".into(), "-r".into(), "line".into()]));
        // An explicit shell wrapper carries the prefix inside its script.
        assert!(prefixed.allows_text("LANG=C rg foo"));

        // A denied program stays denied even behind an assignment prefix.
        let deny = CommandsConfig {
            allow_list: vec!["rg".into()],
            deny_list: vec!["rm".into()],
            ..Default::default()
        };
        let denying = CommandPolicyEvaluator::from_config(&deny);
        assert!(denying.allows(&["LANG=C".into(), "rg".into()]));
        assert!(!denying.allows(&["FOO=1".into(), "rm".into(), "-rf".into(), "/".into()]));
    }

    /// A deny entry authored *with* an assignment prefix (`FOO=1 rm`) must
    /// still match: deny entries are compared against segments whose leading
    /// `KEY=value` words are stripped, so the entry is normalized the same way
    /// at construction. Fail-safe direction: this can only widen deny
    /// matching, never narrow it.
    #[test]
    fn deny_entry_with_env_prefix_matches_stripped_segment() {
        let config = CommandsConfig {
            allow_list: vec!["rg".into()],
            deny_list: vec!["FOO=1 rm".into(), "env rm".into()],
            ..Default::default()
        };
        let evaluator = CommandPolicyEvaluator::from_config(&config);
        // Both prefix forms of the deny entry collapse onto the bare program.
        assert!(!evaluator.allows(&["FOO=1".into(), "rm".into(), "-rf".into(), "/".into()]));
        assert!(!evaluator.allows(&["env".into(), "rm".into(), "x".into()]));
        assert!(!evaluator.allows_text("FOO=1 rm -rf /"));
        // The allow rule for `rg` is unaffected by deny-entry normalization.
        assert!(evaluator.allows(&["rg".into(), "foo".into()]));
        assert!(evaluator.allows(&["LANG=C".into(), "rg".into(), "foo".into()]));
    }

    #[test]
    fn an_expansion_that_may_vanish_does_not_hide_a_denied_command() {
        let config = CommandsConfig {
            allow_list: vec!["git".into()],
            deny_list: vec!["git push".into()],
            deny_glob: vec!["git clean *".into()],
            deny_regex: vec!["^git stash drop".into()],
            ..Default::default()
        };
        let evaluator = CommandPolicyEvaluator::from_config(&config);
        for denied in [
            "git ${X} push origin main",
            "git $X push",
            "git status && git ${X} clean -fd",
            "git ${X} stash drop",
            "git ${X+\"}\"}push origin main",
            "git ${X+\"'\"}push origin main",
            "git $(: \")\")push origin main",
        ] {
            assert!(!evaluator.allows_text(denied), "{denied}");
        }
        for allowed in ["git ${X} status", "git log ${X} push", "git \"$X\" push"] {
            assert!(evaluator.allows_text(allowed), "{allowed}");
        }
        // Dropping the expansion must never widen an allow rule.
        let narrow = CommandPolicyEvaluator::from_config(&CommandsConfig {
            allow_list: vec!["git status".into()],
            allow_regex: vec![],
            allow_glob: vec![],
            ..Default::default()
        });
        assert!(narrow.allows_text("git status ${X}"));
        assert!(!narrow.allows_text("git ${X} status"));
    }

    #[test]
    fn glob_supports_question_mark() {
        let mut config = CommandsConfig::default();
        config.allow_list.clear();
        config.allow_regex.clear();
        config.allow_glob = vec!["go test ./pkg/?".to_string()];
        let evaluator = CommandPolicyEvaluator::from_config(&config);
        assert!(evaluator.allows_text("go test ./pkg/a"));
        assert!(!evaluator.allows_text("go test ./pkg/ab"));
    }

    #[test]
    fn glob_allows_node_ecosystem_commands() {
        let mut config = CommandsConfig::default();
        config.allow_list.clear();
        config.allow_regex.clear();
        config.allow_glob = vec!["npm *".to_string(), "bun *".to_string()];
        let evaluator = CommandPolicyEvaluator::from_config(&config);
        assert!(evaluator.allows_text("npm install"));
        assert!(evaluator.allows_text("npm run build"));
        assert!(evaluator.allows_text("bun install"));
        assert!(evaluator.allows_text("bun run check"));
    }

    #[test]
    fn allow_list_allows_exact_git_and_cargo_commands() {
        let mut config = CommandsConfig::default();
        // Clear default allow_list to reduce noise
        config.allow_list.clear();
        config.allow_list.push("git".to_string());
        config.allow_list.push("cargo".to_string());
        let evaluator = CommandPolicyEvaluator::from_config(&config);
        assert!(evaluator.allows_text("git"));
        assert!(evaluator.allows_text("cargo"));
        assert!(evaluator.allows(&["git".into()]));
        assert!(evaluator.allows(&["cargo".into()]));
    }

    #[test]
    fn shell_wrapper_policy_evaluates_inner_script() {
        let evaluator = CommandPolicyEvaluator::from_config(&CommandsConfig::default());
        assert!(evaluator.allows(&["/bin/sh".into(), "-lc".into(), "printf vtcode-terminal".into(),]));
        assert!(!evaluator.allows(&["/bin/sh".into(), "-lc".into(), "rm -rf /".into(),]));
    }

    #[test]
    fn shell_argv_and_script_extraction_share_one_shell_table() {
        // Every supported shell is recognized with and without a `-c` script;
        // near-miss names (`shim`) and regular programs are not shells.
        for shell in [
            "sh",
            "bash",
            "zsh",
            "dash",
            "ksh",
            "cmd",
            "cmd.exe",
            "powershell",
            "powershell.exe",
            "pwsh",
            "pwsh.exe",
        ] {
            assert!(is_shell_argv(&[shell.to_string()]), "{shell}");
            assert!(is_shell_argv(&[format!("/bin/{shell}")]), "/bin/{shell} should resolve by basename");
            assert!(is_shell_argv(&[shell.to_ascii_uppercase()]), "{shell} matches case-insensitively");
        }
        for program in ["rg", "git", "shim", "bashful", ""] {
            assert!(!is_shell_argv(&[program.to_string()]), "{program} is not a shell");
        }
        // A bare shell names the boundary without carrying a script.
        assert!(is_shell_argv(&["bash".to_string()]));
        assert_eq!(shell_script_from_argv(&["bash".to_string()]), None);
        assert_eq!(
            shell_script_from_argv(&["/bin/bash".to_string(), "-lc".to_string(), "echo hi".to_string()]),
            Some("echo hi".to_string())
        );
        assert_eq!(shell_script_from_argv(&["rg".to_string(), "foo".to_string()]), None);
    }

    #[test]
    fn no_allow_rules_allow_everything_but_an_invalid_one_does_not() {
        let mut config = CommandsConfig {
            allow_list: vec![],
            allow_regex: vec![],
            allow_glob: vec![],
            deny_list: vec!["rm".into()],
            ..Default::default()
        };
        let open = CommandPolicyEvaluator::from_config(&config);
        assert!(open.allows_text("anything goes"));
        assert!(!open.allows_text("anything goes | rm x"));
        config.allow_regex = vec!["(".into()];
        assert!(!CommandPolicyEvaluator::from_config(&config).allows_text("anything goes"));
    }

    #[test]
    fn allow_regexes_grant_matching_commands() {
        let evaluator = CommandPolicyEvaluator::from_config(&CommandsConfig {
            allow_list: vec![],
            allow_regex: vec![r"^cargo\s+fmt".into()],
            allow_glob: vec![],
            ..Default::default()
        });
        assert!(evaluator.allows_text("cargo  fmt"));
        assert!(!evaluator.allows_text("cargo build"));
    }
}
