//! Child agent ids named by an `agent`-family tool result.
//!
//! The ids travel on `ToolOutputItem::subagent_ids` so surfaces can link a
//! tool row to its child without parsing the rendered output, which drops
//! `id` fields (see `STREAM_OUTPUT_METADATA_FIELDS`).

use serde_json::Value;

/// Most child ids one result reports (the `send_input` target cap).
const MAX_OUTPUT_SUBAGENT_IDS: usize = 16;

/// Child agent ids an `agent`-family result names: the status entry a spawn,
/// resume, or close returns (`id`) and the entry a wait settled
/// (`entry.id`). Empty for every other tool, whose `id` fields name other
/// things (exec sessions, tasks).
#[must_use]
pub fn subagent_ids_in_tool_output(tool_name: &str, output: &Value) -> Vec<String> {
    if !super::is_subagent_tool(tool_name) {
        return Vec::new();
    }
    let top = output.get("id");
    let settled = output.get("entry").and_then(|entry| entry.get("id"));
    let mut ids = Vec::<String>::new();
    for id in [top, settled].into_iter().flatten().filter_map(Value::as_str).map(str::trim) {
        if ids.len() == MAX_OUTPUT_SUBAGENT_IDS {
            break;
        }
        if !id.is_empty() && !ids.iter().any(|known| known == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spawn_and_wait_results_name_their_child() {
        let spawn = json!({"id": "agent-explorer-1", "session_id": "s-agent-explorer-1", "agent_name": "explorer"});
        assert_eq!(subagent_ids_in_tool_output("agent", &spawn), ["agent-explorer-1"]);
        let wait = json!({"completed": true, "entry": {"id": "agent-explorer-2", "session_id": "s"}});
        assert_eq!(subagent_ids_in_tool_output("agent", &wait), ["agent-explorer-2"]);
        let timed_out = json!({"completed": false});
        assert!(subagent_ids_in_tool_output("agent", &timed_out).is_empty());
        assert!(subagent_ids_in_tool_output("agent", &json!({"id": "  "})).is_empty());
    }

    #[test]
    fn other_tools_never_report_child_ids() {
        let exec = json!({"id": "run-7", "session_id": "run-7", "output": "ok"});
        assert!(subagent_ids_in_tool_output("exec_command", &exec).is_empty());
        assert!(subagent_ids_in_tool_output("task_tracker", &json!({"id": "t1"})).is_empty());
    }
}
