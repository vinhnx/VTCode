//! Guidance lines selected by the session's shell profile and capability level.

use crate::config::types::{CapabilityLevel, ResolvedShellPromptProfile};

/// Read-only capability line shared by the capability-level and
/// tool-fallback arms of `capability_mode_line`.
const CAPABILITY_READ_ONLY_LINE: &str =
    "- Capabilities: read-only. Analyze and search, but do not modify files or run shell commands.";

/// Policy line shared by both shell profiles: the profile governs syntax
/// examples only, and VT Code never translates flags across shells.
const SHELL_PROFILE_POLICY_SUFFIX: &str = "- The shell profile controls prompt examples and expected command syntax only; command policy, sandboxing, and approvals remain separate runtime checks. VT Code does not translate GNU-to-BSD, BSD-to-GNU, Unix-to-PowerShell, or PowerShell-to-Unix command flags.";

pub(crate) fn render_shell_profile_guidance(shell_profile: ResolvedShellPromptProfile) -> String {
    let profile_lines = match shell_profile {
        ResolvedShellPromptProfile::UnixLike => {
            "- Active shell profile: `unix_like`.\n- On macOS, write BSD-compatible flags for BSD tools. VT Code does not rewrite GNU flags for macOS BSD tools.\n- Commands run under the user's login shell, which may be zsh: avoid bash-only syntax such as `${PIPESTATUS[...]}` (it expands empty outside bash); rely on the harness-reported exit status instead of capturing codes through pipes."
        }
        ResolvedShellPromptProfile::PowerShell => {
            "- Active shell profile: `powershell`.\n- On native Windows, use WSL when you need Unix-like workflows or Unix command examples."
        }
    };
    format!("## Shell Profile\n{profile_lines}\n{SHELL_PROFILE_POLICY_SUFFIX}")
}

pub(super) fn shell_browse_guidance(shell_profile: ResolvedShellPromptProfile, has_search: bool) -> String {
    // Sessions show `exec_command` + `rg` crowding out `code_search`
    // (observed 654 exec vs 15 code_search in one run): `rg` scans text
    // while `code_search` resolves definitions and exact usages, so route
    // code search to the dedicated tool whenever it is available.
    const SEARCH_PREFERENCE_UNIX: &str = " Prefer `code_search` over `rg`/`grep` for code.";
    const SEARCH_PREFERENCE_POWERSHELL: &str = " Prefer `code_search` over `Select-String` for code.";
    // Sessions show shell reads degrading into overlapping narrow slices
    // (observed 45 re-reads of one file in a single run): steer the first
    // read wide up front instead of only coaching after the read cap trips.
    const WIDE_WINDOW_SUFFIX: &str = " Start reads with a wide range covering the whole region of interest; reuse visible evidence instead of re-slicing overlapping ranges.";
    match shell_profile {
        ResolvedShellPromptProfile::UnixLike => {
            let mut line = String::from("- Browse the repository with `exec_command.cmd`.");
            if has_search {
                line.push_str(SEARCH_PREFERENCE_UNIX);
            }
            line.push_str(WIDE_WINDOW_SUFFIX);
            line
        }
        ResolvedShellPromptProfile::PowerShell => {
            let mut line = "- Browse the repository with `exec_command.cmd`.".to_string();
            if has_search {
                line.push_str(SEARCH_PREFERENCE_POWERSHELL);
            }
            line.push_str(WIDE_WINDOW_SUFFIX);
            line
        }
    }
}

pub(super) fn shell_task_guidance(shell_profile: ResolvedShellPromptProfile) -> &'static str {
    match shell_profile {
        ResolvedShellPromptProfile::UnixLike => {
            "- In one-shot `exec_command` calls, do not use `!!`, `!$`, `!ssh`, or `fc`; write full command arguments explicitly from conversation or tool results. Interactive shells: review-safe history expansion (Bash `histverify`, zsh `HIST_VERIFY`)."
        }
        ResolvedShellPromptProfile::PowerShell => {
            "- Use native PowerShell syntax in `exec_command.cmd` for shell-only tasks."
        }
    }
}

pub(super) fn background_exec_guidance() -> &'static str {
    // `background`, the three-process cap, `session_id`, `monitor_filter`, and
    // `monitor_digest` are all documented by the `exec_command` schema, which
    // reaches the model with the tool definitions, and the runtime rejects an
    // over-limit background start with an actionable error. The only fact the
    // schema cannot state is *when* to reach for it.
    "- For long-lived commands, start them in the background rather than blocking a turn."
}

pub(super) fn read_only_batching_guidance(has_read_file: bool) -> &'static str {
    if has_read_file {
        "- Batch independent read-only calls; use bounded `read_file` ranges, order dependencies, serialize mutations; narrow the range on `line_truncated`; prefer wider windows and reuse evidence over overlapping slices."
    } else {
        "- Batch independent read-only calls; order dependent reads, and serialize mutations."
    }
}

pub(super) fn code_search_guidance(has_exec: bool) -> String {
    // The schema owns the query contract ("Literal code or path query",
    // smart-case) and the filter names. What it cannot state is that `|`
    // separates alternatives, that a truncated or unavailable result needs a
    // different query rather than a retry, and that the runtime coerces a
    // JSON-encoded array or integer. The runtime also emits per-call hints
    // when it truncates or drops a result category, so this line carries the
    // standing rule rather than repeating them.
    const BASE: &str = "- `code_search` queries are literal and smart-case; `|` separates alternatives. On a truncated or unavailable result, change the query instead of retrying it. Do not JSON-encode arrays or integers as strings.";
    if has_exec {
        format!("{BASE} Use `exec_command` or a skill for syntax patterns.")
    } else {
        BASE.to_string()
    }
}

pub(super) fn capability_mode_line(
    capability_level: Option<CapabilityLevel>,
    has_exec: bool,
    has_file: bool,
) -> Option<&'static str> {
    match capability_level {
        Some(CapabilityLevel::Basic) => {
            Some("- Capabilities: limited. Ask the user to enable more capabilities if file work is required.")
        }
        Some(CapabilityLevel::FileReading | CapabilityLevel::FileListing) => Some(CAPABILITY_READ_ONLY_LINE),
        _ if !has_exec && !has_file => Some(CAPABILITY_READ_ONLY_LINE),
        _ => None,
    }
}
