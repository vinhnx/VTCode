//! Action-label selection for tool summaries (per-tool-verb mapping).

use super::*;

pub(crate) fn describe_tool_action(
    tool_name: &str,
    args: &Value,
    workspace_root: Option<&Path>,
) -> (String, HashSet<String>) {
    // MCP tools are named with an `mcp::`, `mcp__`, or `mcp_` prefix. A bare
    // `fetch` is the built-in web-fetch tool and must not be labeled as MCP.
    // One parser call decides both the label and the bare tool name, so the
    // two can never disagree.
    let actual_tool_name = mcp_tool_display_name(tool_name);
    let is_mcp_tool = actual_tool_name.is_some();
    let actual_tool_name = actual_tool_name.unwrap_or(tool_name);

    let with_mcp = |desc: String, used: HashSet<String>| -> (String, HashSet<String>) {
        (format!("{}{}", mcp_label(is_mcp_tool), desc), used)
    };
    let fallback =
        |label: &str| -> (String, HashSet<String>) { (format!("{}{}", mcp_label(is_mcp_tool), label), HashSet::new()) };
    // Shared describers report consumed keys as static slices; the TUI highlight set owns them.
    let with_keys = |desc: String, keys: &[&str]| -> (String, HashSet<String>) {
        with_mcp(desc, keys.iter().map(|key| (*key).to_string()).collect())
    };

    match actual_tool_name {
        _ if tool_intent::is_command_run_tool_call(tool_name, args) => describe_shell_command(args)
            .map(|(desc, used)| with_mcp(desc, used))
            .unwrap_or_else(|| fallback("command")),
        actual_name if actual_name == tool_names::UNIFIED_EXEC => {
            // Single source of truth lives in the shared session labels (DRY):
            // `run` shows the command text, every other action reuses the
            // canonical session label so TUI and approval surfaces agree.
            // Check the action, not the label text, so a label rename can
            // never silently reroute the run headline (KISS).
            let is_run =
                tool_intent::command_session_action(args).is_none_or(|action| action.eq_ignore_ascii_case("run"));
            if is_run {
                describe_shell_command(args)
                    .map(|(desc, used)| with_mcp(desc, used))
                    .unwrap_or_else(|| fallback("command"))
            } else {
                with_mcp(unified_exec_action_label(args).to_string(), HashSet::new())
            }
        }
        // Session follow-ups delegate to the shared session labels (DRY). A pure
        // wait/poll must not render as a send (screenshot 2026-10-02).
        actual_name if actual_name == tool_names::WRITE_STDIN => {
            with_mcp(write_stdin_action_label(args).to_string(), HashSet::new())
        }
        actual_name if actual_name == tool_names::SEND_PTY_INPUT => {
            with_mcp("Send command input".into(), HashSet::new())
        }
        actual_name if actual_name == tool_names::READ_PTY_SESSION => {
            with_mcp("Read command session".into(), HashSet::new())
        }
        actual_name if actual_name == tool_names::LIST_FILES => describe_list_files(args, workspace_root)
            .map(|(desc, keys)| with_keys(desc, keys))
            .unwrap_or_else(|| fallback("List files")),
        actual_name if actual_name == tool_names::GREP_FILE => describe_grep_file(args, workspace_root)
            .map(|(desc, keys)| with_keys(desc, keys))
            .unwrap_or_else(|| fallback("Search with grep")),
        actual_name if actual_name == tool_names::CODE_SEARCH => describe_code_search(args)
            .map(|(desc, keys)| with_keys(desc, keys))
            .unwrap_or_else(|| fallback("Search code")),
        actual_name if actual_name == tool_names::READ_FILE => {
            describe_path_action(args, "Read file", &["path"], workspace_root)
                .map(|(desc, used)| with_mcp(desc, used))
                .unwrap_or_else(|| fallback("Read file"))
        }
        actual_name if actual_name == tool_names::WRITE_FILE => {
            describe_path_action(args, "Write file", &["path"], workspace_root)
                .map(|(desc, used)| with_mcp(desc, used))
                .unwrap_or_else(|| fallback("Write file"))
        }
        actual_name if actual_name == tool_names::EDIT_FILE => {
            describe_path_action(args, "Edit file", &["path"], workspace_root)
                .map(|(desc, used)| with_mcp(desc, used))
                .unwrap_or_else(|| fallback("Edit file"))
        }
        actual_name if actual_name == tool_names::CREATE_FILE => {
            describe_path_action(args, "Create file", &["path"], workspace_root)
                .map(|(desc, used)| with_mcp(desc, used))
                .unwrap_or_else(|| fallback("Create file"))
        }
        actual_name if actual_name == tool_names::UNIFIED_FILE => {
            let action = file_operation_action(args);

            let (verb, keys): (&str, &[&str]) = match action {
                "read" => ("Read file", &["path", "file_path", "target_path"]),
                "write" => ("Write file", &["path", "file_path", "target_path"]),
                "edit" => ("Edit file", &["path", "file_path", "target_path"]),
                "patch" => ("Apply patch", &["path", "file_path", "target_path"]),
                "delete" => ("Delete file", &["path", "file_path", "target_path"]),
                "move" => ("Move file", &["path", "file_path", "target_path"]),
                "copy" => ("Copy file", &["path", "file_path", "target_path"]),
                _ => ("File operation", &["path", "file_path", "target_path"]),
            };

            describe_path_action(args, verb, keys, workspace_root)
                .map(|(desc, used)| with_mcp(desc, used))
                .unwrap_or_else(|| with_mcp(verb.into(), HashSet::new()))
        }
        actual_name if actual_name == tool_names::DELETE_FILE => {
            describe_path_action(args, "Delete file", &["path"], workspace_root)
                .map(|(desc, used)| with_mcp(desc, used))
                .unwrap_or_else(|| fallback("Delete file"))
        }
        actual_name if actual_name == tool_names::APPLY_PATCH => {
            let prefix = mcp_label(is_mcp_tool);
            match extract_first_patch_file_path(args) {
                Some(path) => (format!("{prefix}Apply patch to {path}"), HashSet::from(["path".to_string()])),
                None => with_mcp("Apply workspace patch".into(), HashSet::new()),
            }
        }
        actual_name
            if actual_name == tool_names::WEB_FETCH
                || actual_name == tool_names::FETCH_URL
                || actual_name == tool_names::FETCH =>
        {
            let (desc, keys) = describe_fetch_action(args);
            with_keys(desc, keys)
        }
        actual_name if actual_name == tool_names::COMPUTER_USE => {
            let (desc, keys) = describe_computer_use(args);
            with_keys(desc, keys)
        }
        actual_name if actual_name == tool_names::LOAD_SKILL => {
            const MAX_SKILL_NAME_CHARS: usize = 60;
            // The approval dialog reuses this headline, and "use Load Skill"
            // hides what content is being loaded. The model supplies `name`,
            // so keep it on one line and bounded before it reaches the modal.
            match args
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                Some(name) => {
                    let display_name = truncate_middle(&collapse_whitespace(name), MAX_SKILL_NAME_CHARS);
                    with_mcp(format!("Load skill '{display_name}'"), HashSet::from(["name".to_string()]))
                }
                None => fallback("Load skill"),
            }
        }
        _ => with_mcp(format!("Use {}", humanize_tool_name(actual_tool_name)), HashSet::new()),
    }
}
