//! Pure tool-intent probes shared with surfaces that cannot use the full classifier.
//!
//! `vtcode-core::tools::tool_intent` owns intent classification for dispatch,
//! security, and execution. The probes here are the pure JSON subset a
//! transcript needs to route display — session-action routing for the
//! exec-session labels ([`crate::tool_headlines`]) — so the desktop app,
//! which must not depend on `vtcode-core`, shares them instead of mirroring
//! them. Core re-exports the probes, so every existing import path keeps
//! working and dispatch call sites are untouched.

use std::path::Path;

use serde_json::Value;

/// Whether the payload carries indexed command parts (`command.0`/`command.1`).
///
/// Only the `0`/`1` seeds are probed: their presence proves the indexed form,
/// and deeper indices never appear without them.
#[must_use]
pub fn has_indexed_command_parts(args: &Value) -> bool {
    let Some(payload) = args.as_object() else {
        return false;
    };

    payload.contains_key("command.0") || payload.contains_key("command.1")
}

/// Determine the action for command-session calls based on args.
///
/// Returns the action string or `None` when no inference is possible. An
/// explicit `action` wins; otherwise standard command, code, input, inspect,
/// and session-id fields route in that order.
#[must_use]
pub fn command_session_action(args: &Value) -> Option<&str> {
    args.get("action").and_then(|v| v.as_str()).or_else(|| {
        // Check for standard command fields
        if args.get("command").is_some()
            || args.get("cmd").is_some()
            || args.get("raw_command").is_some()
            || has_indexed_command_parts(args)
        {
            Some("run")
        } else if args.get("code").is_some() {
            Some("code")
        } else if args.get("input").is_some() || args.get("chars").is_some() || args.get("text").is_some() {
            Some("write")
        } else if args.get("spool_path").is_some()
            || args.get("query").is_some()
            || args.get("head_lines").is_some()
            || args.get("tail_lines").is_some()
            || args.get("max_matches").is_some()
            || args.get("literal").is_some()
        {
            Some("inspect")
        } else if args.get("session_id").is_some() || args.get("s").is_some() {
            Some("poll")
        } else {
            None
        }
    })
}

/// Global `git` options that consume the following token as their value when
/// scanning for the subcommand.
const GIT_GLOBAL_OPTS_WITH_VALUE: &[&str] = &[
    "-c",
    "-C",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
    "--config-env",
    "--exec-path",
    "--attr-source",
];

/// Whether command parts are a single pure `git diff` invocation.
///
/// Compound shell commands are not pure diffs even when one fragment runs
/// `git diff` (for example `git diff --stat; echo ---; git diff … | head`):
/// the parts retain shell operators — standalone or glued to a neighbouring
/// token after `shell_words` splitting — and those make the whole command an
/// ordinary command for display and caching purposes. `diff` must also be
/// the subcommand (after any global options), not a later argument such as
/// a branch or path named `diff` under `git log`. A line break inside an
/// array-form token is likewise compound; line breaks in a raw command
/// string are lost by splitting, so callers that still hold the script text
/// must reject those separately.
#[must_use]
pub fn is_pure_git_diff_command(parts: &[String]) -> bool {
    let Some(first) = parts.first() else {
        return false;
    };
    let basename = Path::new(first)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(first.as_str())
        .to_ascii_lowercase();
    if basename != "git" && basename != "git.exe" {
        return false;
    }
    if parts.iter().any(|part| part_is_shell_operator(part)) {
        return false;
    }

    let mut iter = parts.iter().skip(1);
    while let Some(part) = iter.next() {
        if GIT_GLOBAL_OPTS_WITH_VALUE.contains(&part.as_str()) {
            // Consume the option value; a missing value ends the scan.
            let _ = iter.next();
            continue;
        }
        if part.starts_with('-') {
            continue;
        }
        return part == "diff";
    }
    false
}

fn part_is_shell_operator(part: &str) -> bool {
    // Substring checks cover operators glued to a neighbouring token after
    // `shell_words` splitting (`--stat;`, `>out.txt`, `2>&1`); a quoted path
    // containing one is conservatively treated as compound.
    matches!(part, "|" | "||" | "&" | "&&" | ";" | ">" | ">>" | "<")
        || part.contains('|')
        || part.contains(';')
        || part.contains('>')
        || part.contains('<')
        || part.contains('&')
        || part.contains('\n')
}

#[cfg(test)]
mod tests;
