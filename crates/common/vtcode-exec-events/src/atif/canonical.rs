//! ATIF v2.0 canonical action overlay for VT Code native tool names.
//!
//! Raw `Action.name`/`arguments`/`output` always stay untouched; this module
//! only adds the normalized semantic variant (cross-harness analysis) plus
//! orthogonal MCP provenance. Required variant fields are never fabricated:
//! when an argument is absent the call falls back to the namespaced
//! `extension` variant (namespace `io.vtcode`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Orthogonal MCP provenance (`CanonicalAction.mcp`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpProvenance {
    server_name: String,
    tool_name: String,
}

/// VT Code namespaced fallback for tools without a core-catalog variant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalExtension {
    namespace: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalSubagent {
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalElicitation {
    question: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalTimer {
    #[serde(skip_serializing_if = "Option::is_none")]
    cron_expression: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalTaskRef {
    task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalShellCommand {
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalShellSendInput {
    task_id: String,
    input: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalScriptExec {
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalFileRead {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line_start: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line_end: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalFileWrite {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalFileSearch {
    query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    directory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalFileList {
    directory: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalFileMove {
    source: String,
    destination: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalFileDelete {
    path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalSearch {
    query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalWebFetch {
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalSkillActivate {
    skill_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalSkillReference {
    skill_name: String,
    path: String,
}

/// `Action.canonical`: at most one semantic variant plus orthogonal `mcp`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalAction {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    action_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp: Option<McpProvenance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subagent: Option<CanonicalSubagent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    elicitation: Option<CanonicalElicitation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timer: Option<CanonicalTimer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_status: Option<CanonicalTaskRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_stop: Option<CanonicalTaskRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shell_command: Option<CanonicalShellCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shell_send_input: Option<CanonicalShellSendInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    script_exec: Option<CanonicalScriptExec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_read: Option<CanonicalFileRead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_write: Option<CanonicalFileWrite>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_search: Option<CanonicalFileSearch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_list: Option<CanonicalFileList>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_move: Option<CanonicalFileMove>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_delete: Option<CanonicalFileDelete>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search: Option<CanonicalSearch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    web_fetch: Option<CanonicalWebFetch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skill_activate: Option<CanonicalSkillActivate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skill_reference: Option<CanonicalSkillReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extension: Option<CanonicalExtension>,
}

impl CanonicalAction {
    fn blank() -> Self {
        Self {
            action_type: None,
            mcp: None,
            subagent: None,
            elicitation: None,
            timer: None,
            task_status: None,
            task_stop: None,
            shell_command: None,
            shell_send_input: None,
            script_exec: None,
            file_read: None,
            file_write: None,
            file_search: None,
            file_list: None,
            file_move: None,
            file_delete: None,
            search: None,
            web_fetch: None,
            skill_activate: None,
            skill_reference: None,
            extension: None,
        }
    }

    fn typed(mut self, kind: &str) -> Self {
        self.action_type = Some(kind.to_string());
        self
    }
}

fn arg_str<'a>(args: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    let object = args?.as_object()?;
    keys.iter().find_map(|key| object.get(*key).and_then(Value::as_str))
}

fn arg_u64(args: Option<&Value>, keys: &[&str]) -> Option<u64> {
    let object = args?.as_object()?;
    keys.iter().find_map(|key| {
        object
            .get(*key)
            .and_then(|value| value.as_u64().or_else(|| value.as_i64().map(|n| n.max(0).cast_unsigned())))
    })
}

/// Split VT Code / MCP spellings into `(mcp provenance, bare tool name)`:
/// `mcp::server::tool`, `mcp__server__tool`, or a bare/native name.
fn split_mcp_name(name: &str) -> (Option<McpProvenance>, &str) {
    if let Some(rest) = name.strip_prefix("mcp::") {
        if let Some((server, tool)) = rest.split_once("::") {
            if !server.is_empty() && !tool.is_empty() {
                let mcp = McpProvenance {
                    server_name: server.to_string(),
                    tool_name: tool.to_string(),
                };
                return (Some(mcp), tool);
            }
        }
        return (None, name);
    }
    if let Some(rest) = name.strip_prefix("mcp__") {
        if let Some((server, tool)) = rest.split_once("__") {
            if !server.is_empty() && !tool.is_empty() {
                let mcp = McpProvenance {
                    server_name: server.to_string(),
                    tool_name: tool.to_string(),
                };
                return (Some(mcp), tool);
            }
        }
    }
    (None, name)
}

fn extension_action(raw_name: &str, args: Option<&Value>) -> CanonicalAction {
    let mut data = serde_json::Map::new();
    let _ = data.insert("tool".to_string(), Value::String(raw_name.to_string()));
    if let Some(args) = args {
        if let Some(object) = args.as_object() {
            for (key, value) in object {
                let _ = data.insert(key.clone(), value.clone());
            }
        }
    }
    CanonicalAction::blank().typed("extension").with_extension(CanonicalExtension {
        namespace: "io.vtcode".to_string(),
        data: Some(Value::Object(data)),
    })
}

impl CanonicalAction {
    fn with_extension(mut self, extension: CanonicalExtension) -> Self {
        self.extension = Some(extension);
        self
    }
}

/// Effective `agent` action mirroring the registry executor inference:
/// explicit `action` wins; addressed children never fall through to spawn.
fn agent_effective_action(args: Option<&Value>) -> &'static str {
    if let Some(explicit) = arg_str(args, &["action"]) {
        return match explicit {
            "spawn" => "spawn",
            "spawn_subprocess" => "spawn_subprocess",
            "wait" => "wait",
            "close" => "close",
            "send_input" => "send_input",
            "resume" => "resume",
            _ => "unknown",
        };
    }
    let Some(object) = args.and_then(Value::as_object) else {
        return "spawn";
    };
    let has_id = object.contains_key("id");
    let has_ids = object.contains_key("ids");
    let has_input = object.contains_key("message") || object.contains_key("items");
    match (has_id || has_ids, has_input) {
        (true, true) => "send_input",
        (true, false) if has_ids && !has_id => "wait",
        (true, false) => "resume",
        (false, _) => "spawn",
    }
}

fn agent_task_id(args: Option<&Value>) -> Option<String> {
    if let Some(id) = arg_str(args, &["id", "task_id", "agent_id"]) {
        return Some(id.to_string());
    }
    args?.get("ids")?.as_array()?.first()?.as_str().map(str::to_string)
}

/// Normalize one VT Code tool call into its ATIF v2.0 canonical overlay.
///
/// `exit_code` is the structured process exit status when the harness
/// recorded one; it is never derived from output text.
pub(crate) fn canonicalize(name: &str, arguments: Option<&Value>, exit_code: Option<i32>) -> CanonicalAction {
    let (mcp, bare) = split_mcp_name(name);
    let mut action = match classify(bare, arguments, exit_code) {
        Some(action) => action,
        // MCP-only: `mcp` is orthogonal provenance, not a semantic member,
        // so no `extension` payload is emitted alongside it.
        None if mcp.is_some() => CanonicalAction::blank().typed("mcp_tool"),
        None => extension_action(name, arguments),
    };
    action.mcp = mcp;
    action
}

fn classify(bare: &str, args: Option<&Value>, exit_code: Option<i32>) -> Option<CanonicalAction> {
    let mut action = CanonicalAction::blank();
    match bare {
        "exec_command" | "bash" | "exec" | "shell" | "container.exec" | "command_execution" | "run_pty_cmd"
        | "exec_pty_cmd" => {
            let command = arg_str(args, &["command", "cmd", "input"])?;
            action.shell_command = Some(CanonicalShellCommand {
                cwd: arg_str(args, &["cwd", "workdir", "working_directory"]).map(str::to_string),
                command: command.to_string(),
                exit_code,
            });
            Some(action.typed("shell_command"))
        }
        "write_stdin" | "send_input" | "send_pty_input" => {
            let task_id = arg_str(args, &["session_id", "task_id", "exec_session_id", "id"])?;
            let input = arg_str(args, &["input", "text", "chars", "data"])?;
            action.shell_send_input = Some(CanonicalShellSendInput {
                task_id: task_id.to_string(),
                input: input.to_string(),
            });
            Some(action.typed("shell_send_input"))
        }
        "execute_code" => {
            action.script_exec = Some(CanonicalScriptExec {
                language: arg_str(args, &["language", "lang"]).map(str::to_string),
                source: arg_str(args, &["code", "source"]).map(str::to_string),
                exit_code,
            });
            Some(action.typed("script_exec"))
        }
        "read_file" | "repo_browser.read_file" => {
            let path = arg_str(args, &["path", "file_path", "file"])?;
            action.file_read = Some(CanonicalFileRead {
                path: path.to_string(),
                line_start: arg_u64(args, &["line_start", "start_line", "offset_line"]),
                line_end: arg_u64(args, &["line_end", "end_line"]),
            });
            Some(action.typed("file_read"))
        }
        "write_file" | "create_file" | "edit_file" | "apply_patch" | "search_replace" => {
            let path = arg_str(args, &["path", "file_path", "file"])?;
            let operation = match bare {
                "create_file" => Some("create"),
                "edit_file" | "apply_patch" | "search_replace" => Some("edit"),
                _ => None,
            };
            action.file_write = Some(CanonicalFileWrite {
                path: path.to_string(),
                operation: operation.map(str::to_string),
            });
            Some(action.typed("file_write"))
        }
        "move_file" => {
            let source = arg_str(args, &["source", "from", "path", "file_path"])?;
            let destination = arg_str(args, &["destination", "to", "dest", "new_path"])?;
            action.file_move = Some(CanonicalFileMove {
                source: source.to_string(),
                destination: destination.to_string(),
            });
            Some(action.typed("file_move"))
        }
        "delete_file" => {
            let path = arg_str(args, &["path", "file_path", "file"])?;
            action.file_delete = Some(CanonicalFileDelete { path: path.to_string() });
            Some(action.typed("file_delete"))
        }
        "grep" | "grep_file" => {
            let query = arg_str(args, &["pattern", "query", "regex"])?;
            action.file_search = Some(CanonicalFileSearch {
                query: query.to_string(),
                directory: arg_str(args, &["path", "directory", "dir"]).map(str::to_string),
            });
            Some(action.typed("file_search"))
        }
        "code_search" => {
            let query = arg_str(args, &["pattern", "query"])?;
            if arg_str(args, &["pattern"]).is_some() {
                action.file_search = Some(CanonicalFileSearch {
                    query: query.to_string(),
                    directory: arg_str(args, &["path", "directory", "dir"]).map(str::to_string),
                });
                Some(action.typed("file_search"))
            } else {
                action.search = Some(CanonicalSearch {
                    query: query.to_string(),
                    source: Some("codebase".to_string()),
                });
                Some(action.typed("search"))
            }
        }
        "list" | "list_files" | "repo_browser.list_files" | "glob" => {
            let directory = arg_str(args, &["path", "directory", "dir"])?;
            action.file_list = Some(CanonicalFileList { directory: directory.to_string() });
            Some(action.typed("file_list"))
        }
        "web_search" => {
            let query = arg_str(args, &["query", "q", "pattern"])?;
            action.search = Some(CanonicalSearch {
                query: query.to_string(),
                source: Some("web".to_string()),
            });
            Some(action.typed("search"))
        }
        "search" => {
            let query = arg_str(args, &["query", "q", "pattern"])?;
            action.search = Some(CanonicalSearch { query: query.to_string(), source: None });
            Some(action.typed("search"))
        }
        "web_fetch" | "fetch" | "fetch_url" => {
            let url = arg_str(args, &["url", "uri"])?;
            action.web_fetch = Some(CanonicalWebFetch {
                url: url.to_string(),
                method: arg_str(args, &["method"]).map(str::to_string),
            });
            Some(action.typed("web_fetch"))
        }
        "spawn_agent" | "spawn_background_subprocess" => {
            action.subagent = Some(CanonicalSubagent {
                agent_name: arg_str(args, &["agent", "agent_type", "subagent_type", "name", "agent_name"])
                    .map(str::to_string),
                prompt: arg_str(args, &["prompt", "task", "message"]).map(str::to_string),
            });
            Some(action.typed("subagent"))
        }
        // Unified `agent` tool: dispatch mirrors the registry executor —
        // explicit `action`, else inferred from addressed children.
        "agent" => match agent_effective_action(args) {
            "wait" => {
                let task_id = agent_task_id(args)?;
                action.task_status = Some(CanonicalTaskRef { task_id });
                Some(action.typed("task_status"))
            }
            "close" => {
                let task_id = agent_task_id(args)?;
                action.task_stop = Some(CanonicalTaskRef { task_id });
                Some(action.typed("task_stop"))
            }
            "spawn" | "spawn_subprocess" => {
                action.subagent = Some(CanonicalSubagent {
                    agent_name: arg_str(args, &["agent", "agent_type", "subagent_type", "name", "agent_name"])
                        .map(str::to_string),
                    prompt: arg_str(args, &["prompt", "task", "message"]).map(str::to_string),
                });
                Some(action.typed("subagent"))
            }
            // send_input / resume: no honest core variant here; raw call
            // survives via the extension fallback.
            _ => None,
        },
        "wait_agent" => {
            let task_id = arg_str(args, &["task_id", "agent_id", "id", "session_id"])?;
            action.task_status = Some(CanonicalTaskRef { task_id: task_id.to_string() });
            Some(action.typed("task_status"))
        }
        "close_agent" => {
            let task_id = arg_str(args, &["task_id", "agent_id", "id", "session_id"])?;
            action.task_stop = Some(CanonicalTaskRef { task_id: task_id.to_string() });
            Some(action.typed("task_stop"))
        }
        "request_user_input" | "ask_user_question" | "ask_user_questions" => {
            let question = arg_str(args, &["question", "prompt"])
                .or_else(|| args?.get("questions")?.as_array()?.first()?.get("question")?.as_str())?;
            action.elicitation = Some(CanonicalElicitation { question: question.to_string() });
            Some(action.typed("elicitation"))
        }
        "cron_create" => {
            let timer = CanonicalTimer {
                cron_expression: arg_str(args, &["schedule", "cron", "cron_expression", "expression"])
                    .map(str::to_string),
                prompt: arg_str(args, &["prompt", "message"]).map(str::to_string),
            };
            if timer.cron_expression.is_none() && timer.prompt.is_none() {
                return None;
            }
            action.timer = Some(timer);
            Some(action.typed("timer"))
        }
        // Unified `cron`: create | list | delete (inferred from shape when
        // `action` is omitted: prompt→create, id→delete, else list).
        "cron" => {
            let effective = arg_str(args, &["action"]).map_or_else(
                || {
                    if arg_str(args, &["prompt"]).is_some() {
                        "create".to_string()
                    } else if args.is_some_and(|value| value.get("id").is_some()) {
                        "delete".to_string()
                    } else {
                        "list".to_string()
                    }
                },
                str::to_ascii_lowercase,
            );
            if effective != "create" {
                return None;
            }
            let timer = CanonicalTimer {
                cron_expression: arg_str(args, &["schedule", "cron", "cron_expression", "expression"])
                    .map(str::to_string),
                prompt: arg_str(args, &["prompt", "message"]).map(str::to_string),
            };
            if timer.cron_expression.is_none() && timer.prompt.is_none() {
                return None;
            }
            action.timer = Some(timer);
            Some(action.typed("timer"))
        }
        "load_skill" => {
            let skill_name = arg_str(args, &["name", "skill", "skill_name"])?;
            action.skill_activate = Some(CanonicalSkillActivate {
                skill_name: skill_name.to_string(),
                prompt: arg_str(args, &["prompt", "task"]).map(str::to_string),
            });
            Some(action.typed("skill_activate"))
        }
        "load_skill_resource" => {
            let skill_name = arg_str(args, &["name", "skill", "skill_name"])?;
            let path = arg_str(args, &["resource", "path", "file"])?;
            action.skill_reference = Some(CanonicalSkillReference {
                skill_name: skill_name.to_string(),
                path: path.to_string(),
            });
            Some(action.typed("skill_reference"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_and_file_variants_carry_structured_fields() {
        let shell =
            canonicalize("exec_command", Some(&serde_json::json!({"command": "cargo test", "cwd": "/repo"})), Some(3));
        assert_eq!(shell.action_type.as_deref(), Some("shell_command"));
        assert_eq!(shell.shell_command.expect("shell").exit_code, Some(3));

        let read = canonicalize(
            "read_file",
            Some(&serde_json::json!({"path": "src/main.rs", "line_start": 10, "line_end": 20})),
            None,
        );
        let read = read.file_read.expect("read");
        assert_eq!(read.path, "src/main.rs");
        assert_eq!((read.line_start, read.line_end), (Some(10), Some(20)));

        let edit = canonicalize("edit_file", Some(&serde_json::json!({"file_path": "a.rs"})), None);
        assert_eq!(edit.file_write.expect("write").operation.as_deref(), Some("edit"));
    }

    #[test]
    fn missing_required_fields_fall_back_without_fabricating() {
        // `shell_command.command` is required; absent input must not invent one.
        let shell = canonicalize("exec_command", Some(&serde_json::json!({"cwd": "/x"})), None);
        assert_eq!(shell.action_type.as_deref(), Some("extension"));
        assert!(shell.shell_command.is_none());

        let no_args = canonicalize("read_file", None, None);
        assert_eq!(no_args.action_type.as_deref(), Some("extension"));

        let unknown = canonicalize("totally_new_tool", Some(&serde_json::json!({"x": 1})), None);
        assert_eq!(unknown.extension.expect("ext").namespace, "io.vtcode");
    }

    #[test]
    fn mcp_spellings_split_server_and_tool() {
        let (mcp, bare) = split_mcp_name("mcp::github::list_issues");
        assert_eq!(bare, "list_issues");
        assert_eq!(mcp.expect("mcp").server_name, "github");

        let (mcp, bare) = split_mcp_name("mcp__filesystem__read_file");
        assert_eq!(bare, "read_file");
        assert_eq!(mcp.expect("mcp").tool_name, "read_file");

        let (mcp, bare) = split_mcp_name("read_file");
        assert!(mcp.is_none());
        assert_eq!(bare, "read_file");

        let (mcp, _) = split_mcp_name("mcp::broken");
        assert!(mcp.is_none(), "unparseable MCP spelling stays a native name");
    }

    #[test]
    fn mcp_semantic_and_mcp_only_shapes() {
        let semantic = canonicalize("mcp__filesystem__read_file", Some(&serde_json::json!({"path": "notes.md"})), None);
        assert_eq!(semantic.action_type.as_deref(), Some("file_read"));
        assert!(semantic.file_read.is_some());
        assert_eq!(semantic.mcp.expect("mcp").server_name, "filesystem");

        let only = canonicalize("mcp::github::get_issue", Some(&serde_json::json!({"n": 1})), None);
        assert_eq!(only.action_type.as_deref(), Some("mcp_tool"));
        assert!(only.extension.is_none(), "MCP-only carries no semantic member");
        assert_eq!(only.mcp.expect("mcp").tool_name, "get_issue");
    }

    #[test]
    fn web_search_and_skill_shapes() {
        let web = canonicalize("web_search", Some(&serde_json::json!({"query": "rust traits"})), None);
        assert_eq!(web.search.expect("search").source.as_deref(), Some("web"));

        let skill = canonicalize("load_skill", Some(&serde_json::json!({"name": "rust-skills"})), None);
        assert_eq!(skill.skill_activate.expect("skill").skill_name, "rust-skills");

        let elicitation = canonicalize(
            "ask_user_question",
            Some(&serde_json::json!({"questions": [{"question": "Pick one"}]})),
            None,
        );
        assert_eq!(elicitation.elicitation.expect("elicitation").question, "Pick one");
    }

    #[test]
    fn unified_agent_tool_dispatches_by_action() {
        let spawn = canonicalize(
            "agent",
            Some(&serde_json::json!({"action": "spawn", "agent_type": "explore", "message": "look"})),
            None,
        );
        assert_eq!(spawn.action_type.as_deref(), Some("subagent"));
        assert_eq!(spawn.subagent.expect("subagent").agent_name.as_deref(), Some("explore"));

        let wait = canonicalize("agent", Some(&serde_json::json!({"action": "wait", "ids": ["a1", "a2"]})), None);
        assert_eq!(wait.action_type.as_deref(), Some("task_status"));
        assert_eq!(wait.task_status.expect("task_status").task_id, "a1");

        let close = canonicalize("agent", Some(&serde_json::json!({"action": "close", "id": "a9"})), None);
        assert_eq!(close.task_stop.expect("task_stop").task_id, "a9");

        // Inferred (no explicit action): ids-only waits, addressed+message
        // is send_input (extension fallback), bare message spawns.
        let inferred_wait = canonicalize("agent", Some(&serde_json::json!({"ids": ["a1"]})), None);
        assert_eq!(inferred_wait.action_type.as_deref(), Some("task_status"));
        let inferred_send = canonicalize("agent", Some(&serde_json::json!({"id": "a1", "message": "hold"})), None);
        assert_eq!(inferred_send.action_type.as_deref(), Some("extension"));
        let inferred_spawn = canonicalize("agent", Some(&serde_json::json!({"message": "review"})), None);
        assert_eq!(inferred_spawn.action_type.as_deref(), Some("subagent"));
    }

    #[test]
    fn unified_cron_dispatches_by_action() {
        let create = canonicalize(
            "cron",
            Some(&serde_json::json!({"action": "create", "cron": "0 9 * * *", "prompt": "standup"})),
            None,
        );
        assert_eq!(create.action_type.as_deref(), Some("timer"));
        assert_eq!(create.timer.expect("timer").cron_expression.as_deref(), Some("0 9 * * *"));

        let inferred_create = canonicalize("cron", Some(&serde_json::json!({"prompt": "standup"})), None);
        assert_eq!(inferred_create.action_type.as_deref(), Some("timer"));

        let list = canonicalize("cron", Some(&serde_json::json!({"action": "list"})), None);
        assert_eq!(list.action_type.as_deref(), Some("extension"), "list is not a scheduling action");
        let delete = canonicalize("cron", Some(&serde_json::json!({"id": "job-1"})), None);
        assert_eq!(delete.action_type.as_deref(), Some("extension"), "inferred delete is not a timer");
    }
}
