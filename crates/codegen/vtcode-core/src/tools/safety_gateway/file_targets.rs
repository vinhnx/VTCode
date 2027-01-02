use std::path::PathBuf;

use serde_json::Value;

use crate::config::constants::tools;
use crate::dotfile_protection::AccessType;
use crate::tools::apply_patch::{Patch, PatchOperation, decode_apply_patch_input};
use crate::tools::command_args;
use crate::tools::tool_intent::{command_session_action_in, command_session_action_is, file_operation_action_is};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FileAccessTarget {
    pub(super) path: PathBuf,
    pub(super) access_type: AccessType,
}

fn primary_path_arg(args: &Value) -> Option<&str> {
    ["path", "file_path", "filepath", "target_path"]
        .into_iter()
        .find_map(|key| args.get(key).and_then(Value::as_str))
}

fn push_file_access_target(targets: &mut Vec<FileAccessTarget>, path: &str, access_type: AccessType) {
    let path_str = path.trim();
    if path_str.is_empty() {
        return;
    }

    let path = PathBuf::from(path_str);
    let target = FileAccessTarget { path, access_type };
    if !targets.contains(&target) {
        targets.push(target);
    }
}

pub(super) fn command_text_for_tool(tool_name: &str, args: &Value) -> Option<String> {
    let runs_command = match tool_name {
        tools::EXEC_COMMAND | tools::SHELL | tools::RUN_PTY_CMD => true,
        tools::WRITE_STDIN | tools::SEND_PTY_INPUT => false,
        tools::UNIFIED_EXEC if command_session_action_is(args, "run") => true,
        tools::UNIFIED_EXEC if command_session_action_in(args, &["write", "continue"]) => false,
        _ => return None,
    };
    if runs_command {
        command_args::command_text(args).ok().flatten()
    } else {
        command_args::interactive_input_text(args).map(str::to_owned)
    }
}

pub(super) fn patch_file_access_targets(args: &Value) -> Vec<FileAccessTarget> {
    let Ok(Some(patch_input)) = decode_apply_patch_input(args) else {
        return Vec::new();
    };
    let Ok(patch) = Patch::parse(&patch_input.text) else {
        return Vec::new();
    };

    let mut targets = Vec::new();
    for operation in patch.operations() {
        match operation {
            PatchOperation::AddFile { path, .. } => {
                push_file_access_target(&mut targets, path, AccessType::Write);
            }
            PatchOperation::DeleteFile { path } => {
                push_file_access_target(&mut targets, path, AccessType::Delete);
            }
            PatchOperation::UpdateFile { path, new_path, .. } => {
                push_file_access_target(&mut targets, path, AccessType::Modify);
                if let Some(destination) = new_path.as_deref().filter(|candidate| *candidate != path) {
                    push_file_access_target(&mut targets, destination, AccessType::Write);
                }
            }
        }
    }

    targets
}

/// Files a call would change. Reads have no targets.
pub(super) fn file_access_targets(tool_name: &str, args: &Value) -> Vec<FileAccessTarget> {
    let acts = |action| tool_name == tools::UNIFIED_FILE && file_operation_action_is(args, action);
    let (source, destination) = match tool_name {
        tools::APPLY_PATCH => return patch_file_access_targets(args),
        tools::WRITE_FILE | tools::CREATE_FILE => (Some(AccessType::Write), false),
        tools::EDIT_FILE | "search_replace" => (Some(AccessType::Modify), false),
        tools::DELETE_FILE => (Some(AccessType::Delete), false),
        tools::MOVE_FILE => (Some(AccessType::Modify), true),
        tools::COPY_FILE => (None, true),
        _ if acts("write") => (Some(AccessType::Write), false),
        _ if acts("edit") => (Some(AccessType::Modify), false),
        _ if acts("delete") => (Some(AccessType::Delete), false),
        _ if acts("move") => (Some(AccessType::Modify), true),
        _ if acts("copy") => (None, true),
        _ => return Vec::new(),
    };

    let mut targets = Vec::new();
    if let (Some(access_type), Some(path)) = (source, primary_path_arg(args)) {
        push_file_access_target(&mut targets, path, access_type);
    }
    if destination && let Some(path) = args.get("destination").and_then(Value::as_str) {
        push_file_access_target(&mut targets, path, AccessType::Write);
    }
    targets
}

pub(super) fn proposed_changes_preview(args: &Value) -> String {
    const PREVIEW_LIMIT: usize = 500;

    let preview_text = |label: &str, text: &str| {
        let prefix = vtcode_commons::formatting::truncate_utf8_prefix(text, PREVIEW_LIMIT);
        format!("{label} ({} bytes):\n{}{}", text.len(), prefix, if prefix.len() < text.len() { "..." } else { "" })
    };

    if let Some(content) = args.get("content").and_then(|value| value.as_str()) {
        return preview_text("Content", content);
    }

    if let Some(old_str) = args.get("old_str").and_then(|value| value.as_str()) {
        let new_str = args.get("new_str").and_then(|value| value.as_str()).unwrap_or("");
        // Bound like the content/patch branches: an unbounded replacement
        // would bloat the approval prompt and audit log.
        return format!(
            "Replace:\n  '{}'\nWith:\n  '{}'",
            vtcode_commons::formatting::truncate_byte_budget(old_str, PREVIEW_LIMIT, "..."),
            vtcode_commons::formatting::truncate_byte_budget(new_str, PREVIEW_LIMIT, "...")
        );
    }

    if let Ok(Some(patch_input)) = decode_apply_patch_input(args) {
        return preview_text("Patch", &patch_input.text);
    }

    "No details provided".to_string()
}
