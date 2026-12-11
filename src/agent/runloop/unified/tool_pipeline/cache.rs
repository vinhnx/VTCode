use std::borrow::Cow;

use serde_json::Value;
use vtcode_core::config::constants::tools;
use vtcode_core::tools::result_cache::{ToolCacheKey, is_directory_scoped_tool, is_stable_tool_catalog_lookup};
use vtcode_core::tools::tool_intent;

use crate::agent::runloop::unified::tool_reads::spool_chunk_read_path;

/// Determine if a tool is cacheable based on tool type and arguments.
pub(super) fn is_tool_cacheable(tool_name: &str, args: &Value) -> bool {
    if is_readonly_repo_browsing_tool(tool_name, args) {
        return true;
    }

    if is_stable_tool_catalog_lookup(tool_name) {
        return true;
    }

    // Cache path-scoped git diff command calls to avoid redundant reruns.
    if extract_git_diff_cache_target(tool_name, args).is_some() {
        return true;
    }

    false
}

fn is_readonly_repo_browsing_tool(tool_name: &str, args: &Value) -> bool {
    // PTY and command-session output spools are append-only while the command
    // is running. Reusing a successful result for the same path would hide
    // newly available output from the agent.
    if spool_chunk_read_path(tool_name, args).is_some() {
        return false;
    }

    matches!(tool_name, tools::READ_FILE | tools::LIST_FILES | "grep_search" | "find_files")
        || tool_name == tools::CODE_SEARCH
        || (tool_name == tools::UNIFIED_FILE && tool_intent::file_operation_action_is(args, "read"))
}

/// Enhanced cache key creation that includes workspace context in the target path
/// This prevents cache collisions between different workspaces
pub(super) fn create_enhanced_cache_key(
    tool_name: &str,
    args: &Value,
    cache_target: &str,
    workspace: &str,
) -> ToolCacheKey {
    // For file-based tools, include workspace in the target path to ensure uniqueness
    // For non-file tools, use a workspace-specific target path
    let enhanced_target = if cache_target == "." {
        workspace.to_string()
    } else if cache_target.starts_with('/') || cache_target.contains(':') {
        // Absolute path or special path - keep as is
        cache_target.to_string()
    } else {
        // Relative path - prefix with workspace to ensure uniqueness
        format!("{workspace}/{cache_target}")
    };

    if tool_name == tools::CODE_SEARCH
        && let Some(identity) = vtcode_core::tools::normalised_code_search_identity(args)
    {
        return ToolCacheKey::new(tool_name, &identity, &enhanced_target);
    }

    ToolCacheKey::from_json(tool_name, args, &enhanced_target)
}

pub(super) fn cache_target_path<'a>(tool_name: &str, args: &'a Value) -> Cow<'a, str> {
    if is_directory_scoped_tool(tool_name) {
        for key in ["path", "root", "target_path", "dir"] {
            if let Some(path) = args
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
            {
                return Cow::Borrowed(path);
            }
        }
        return Cow::Borrowed(".");
    }
    if let Some(path) = args.get("path").and_then(|v| v.as_str()) {
        return Cow::Borrowed(path);
    }
    if let Some(root) = args.get("root").and_then(|v| v.as_str()) {
        return Cow::Borrowed(root);
    }
    if let Some(target) = args.get("target_path").and_then(|v| v.as_str()) {
        return Cow::Borrowed(target);
    }
    if let Some(dir) = args.get("dir").and_then(|v| v.as_str()) {
        return Cow::Borrowed(dir);
    }
    if let Some(diff_target) = extract_git_diff_cache_target(tool_name, args) {
        return Cow::Owned(diff_target);
    }

    Cow::Owned(tool_name.to_string())
}

fn extract_git_diff_cache_target(tool_name: &str, args: &Value) -> Option<String> {
    let parts = command_parts_for_cache(tool_name, args)?;
    // A raw multi-line script loses its line-break separators when split
    // into parts, so reject it from the original command text as well.
    let script_has_line_break = ["command", "cmd", "raw_command"]
        .iter()
        .filter_map(|key| args.get(*key).and_then(Value::as_str))
        .any(|text| text.contains('\n'));
    if script_has_line_break || !tool_intent::is_pure_git_diff_command(&parts) {
        return None;
    }
    extract_git_diff_path_target(&parts)
}

pub(super) fn stream_command_parts(tool_name: &str, args: &Value) -> Option<Vec<String>> {
    if !tool_intent::is_command_run_tool_call(tool_name, args) {
        return None;
    }

    let command_value = args
        .get("command")
        .or_else(|| args.get("cmd"))
        .or_else(|| args.get("raw_command"))?;
    collect_command_parts(command_value, args)
}

fn command_parts_for_cache(tool_name: &str, args: &Value) -> Option<Vec<String>> {
    match tool_name {
        // Keep cache behavior strict for run_pty/shell: only "command" is accepted
        // (no raw_command fallback) to avoid broadening cacheability semantics.
        tools::RUN_PTY_CMD | tools::SHELL | "bash" => collect_command_parts(args.get("command")?, args),
        _ => stream_command_parts(tool_name, args),
    }
}

fn collect_command_parts(command_value: &Value, args: &Value) -> Option<Vec<String>> {
    let mut parts = command_value_to_parts(command_value)?;
    append_args(&mut parts, args.get("args"));
    if parts.is_empty() { None } else { Some(parts) }
}

fn command_value_to_parts(value: &Value) -> Option<Vec<String>> {
    if let Some(command) = value.as_str() {
        let parts = shell_words::split(command)
            .ok()?
            .into_iter()
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>();
        if parts.is_empty() { None } else { Some(parts) }
    } else if let Some(parts) = value.as_array() {
        let collected = parts
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if collected.is_empty() { None } else { Some(collected) }
    } else {
        None
    }
}

fn append_args(parts: &mut Vec<String>, args_value: Option<&Value>) {
    let Some(args_array) = args_value.and_then(Value::as_array) else {
        return;
    };

    for arg in args_array {
        if let Some(segment) = arg.as_str().map(str::trim).filter(|value| !value.is_empty()) {
            parts.push(segment.to_string());
        }
    }
}

fn extract_git_diff_path_target(parts: &[String]) -> Option<String> {
    let diff_index = parts.iter().position(|part| part == "diff")?;
    if diff_index + 1 >= parts.len() {
        return None;
    }

    let mut saw_separator = false;
    let mut targets = Vec::new();

    for part in parts.iter().skip(diff_index + 1) {
        if part == "--" {
            saw_separator = true;
            continue;
        }

        if !saw_separator {
            if part.starts_with('-') {
                continue;
            }
            if !is_path_like(part) {
                continue;
            }
        }

        targets.push(part.clone());
    }

    if targets.is_empty() {
        None
    } else {
        Some(targets.join(" "))
    }
}

fn is_path_like(candidate: &str) -> bool {
    candidate.contains('/') || candidate.contains('\\') || candidate.starts_with("./")
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vtcode_core::config::constants::tools;

    use super::{cache_target_path, create_enhanced_cache_key, is_tool_cacheable, stream_command_parts};

    #[test]
    fn caches_path_scoped_git_diff_run_pty() {
        let args = json!({
            "command": "git diff vtcode-tui/src/core_tui/session/diff_preview.rs"
        });

        assert!(is_tool_cacheable(tools::RUN_PTY_CMD, &args));
        assert_eq!(cache_target_path(tools::RUN_PTY_CMD, &args), "vtcode-tui/src/core_tui/session/diff_preview.rs");
    }

    #[test]
    fn does_not_cache_git_diff_without_path() {
        let args = json!({ "command": "git diff" });

        assert!(!is_tool_cacheable(tools::RUN_PTY_CMD, &args));
        assert_eq!(cache_target_path(tools::RUN_PTY_CMD, &args), tools::RUN_PTY_CMD);
    }

    #[test]
    fn caches_command_session_run_with_git_diff_path() {
        let args = json!({
            "action": "run",
            "command": ["git", "diff", "src/main.rs"]
        });

        assert!(is_tool_cacheable(tools::UNIFIED_EXEC, &args));
        assert_eq!(cache_target_path(tools::UNIFIED_EXEC, &args), "src/main.rs");
    }

    #[test]
    fn does_not_cache_non_run_command_session_action() {
        let args = json!({
            "action": "poll",
            "session_id": "run-123"
        });

        assert!(!is_tool_cacheable(tools::UNIFIED_EXEC, &args));
    }

    #[test]
    fn does_not_cache_compound_shell_command_with_diff() {
        let args = json!({
            "command": "git diff src/main.rs && echo done"
        });

        assert!(!is_tool_cacheable(tools::RUN_PTY_CMD, &args));
    }

    #[test]
    fn does_not_cache_compound_git_diff_stat_and_pipe() {
        let args = json!({
            "command": "git diff --stat; echo ---; git diff src/main.rs | head -c 8000"
        });

        assert!(!is_tool_cacheable(tools::RUN_PTY_CMD, &args));
    }

    #[test]
    fn does_not_cache_multiline_git_diff_compound() {
        let args = json!({
            "command": "git diff src/main.rs\ngit status --short"
        });

        assert!(!is_tool_cacheable(tools::RUN_PTY_CMD, &args));
    }

    #[test]
    fn caches_quoted_path_with_spaces() {
        let args = json!({
            "command": "git diff \"dir with space/file.rs\""
        });

        assert!(is_tool_cacheable(tools::RUN_PTY_CMD, &args));
        assert_eq!(cache_target_path(tools::RUN_PTY_CMD, &args), "dir with space/file.rs");
    }

    #[test]
    fn stream_command_parts_supports_raw_command_for_run_pty() {
        let args = json!({
            "raw_command": "cargo check -p vtcode-core"
        });

        assert_eq!(
            stream_command_parts(tools::RUN_PTY_CMD, &args),
            Some(vec![
                "cargo".to_string(),
                "check".to_string(),
                "-p".to_string(),
                "vtcode-core".to_string()
            ])
        );
    }

    #[test]
    fn stream_command_parts_skips_non_run_command_session() {
        let args = json!({
            "action": "poll",
            "session_id": "run-123"
        });

        assert_eq!(stream_command_parts(tools::UNIFIED_EXEC, &args), None);
    }

    #[test]
    fn caches_file_operation_read_calls() {
        let args = json!({
            "action": "read",
            "path": "src/main.rs"
        });

        assert!(is_tool_cacheable(tools::UNIFIED_FILE, &args));
        assert_eq!(cache_target_path(tools::UNIFIED_FILE, &args), "src/main.rs");
    }

    #[test]
    fn does_not_cache_live_tool_output_spool_reads() {
        let read_file_args = json!({
            "path": ".vtcode\\context\\tool_outputs\\command_session_123.txt"
        });
        let unified_file_args = json!({
            "action": "read",
            "path": ".vtcode/context/tool_outputs/command_session_123.txt"
        });

        assert!(!is_tool_cacheable(tools::READ_FILE, &read_file_args));
        assert!(!is_tool_cacheable(tools::UNIFIED_FILE, &unified_file_args));
    }

    #[test]
    fn pathless_directory_scoped_reads_use_workspace_target() {
        let args = json!({ "query": "Widget" });

        assert_eq!(cache_target_path(tools::CODE_SEARCH, &args), ".");
        assert_eq!(cache_target_path(tools::LIST_FILES, &args), ".");
        assert_eq!(create_enhanced_cache_key(tools::LIST_FILES, &args, ".", "/workspace").target_path, "/workspace");
    }

    #[test]
    fn caches_code_search_with_normalised_target() {
        let args = json!({
            "query": "Widget",
            "path": " src ",
            "file_types": [".rs"],
            "result_types": ["path", "definition"],
            "max_results": 5
        });

        assert!(is_tool_cacheable(tools::CODE_SEARCH, &args));
        assert_eq!(cache_target_path(tools::CODE_SEARCH, &args), "src");
    }

    #[test]
    fn code_search_cache_identity_includes_effective_limit_and_canonicalises_filters() {
        let first = json!({
            "query": " Widget ",
            "path": "src",
            "file_types": [".rs", "python", "rust"],
            "result_types": ["path", "definition", "path"],
            "max_results": 5
        });
        let second = json!({
            "query": "Widget",
            "path": "src",
            "file_types": ["rust", ".py"],
            "result_types": ["definition", "path"],
            "max_results": 100
        });

        assert_ne!(
            create_enhanced_cache_key(tools::CODE_SEARCH, &first, "src", "/workspace"),
            create_enhanced_cache_key(tools::CODE_SEARCH, &second, "src", "/workspace"),
            "different effective limits must not share cached results"
        );

        let explicit_default = json!({
            "query": "Widget",
            "path": "src",
            "file_types": ["rust", ".py"],
            "result_types": ["definition", "path"],
            "max_results": 20
        });
        let omitted_default = json!({
            "query": " Widget ",
            "path": "src",
            "file_types": [".rs", "python"],
            "result_types": ["path", "definition"]
        });
        assert_eq!(
            create_enhanced_cache_key(tools::CODE_SEARCH, &explicit_default, "src", "/workspace"),
            create_enhanced_cache_key(tools::CODE_SEARCH, &omitted_default, "src", "/workspace"),
            "omitted and explicit default limits must share cached results"
        );
    }
}
