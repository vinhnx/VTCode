pub(super) use super::*;
pub(super) use serde_json::json;
pub(super) use tempfile::tempdir;

fn loop_test_record(tool_name: &str, args: Value) -> ToolExecutionRecord {
    ToolExecutionRecord::new(tool_name.to_string(), args, Ok(json!({"success": true})))
}

mod code_search_replay;
mod exec_slice;
mod read_target;
mod read_tracking;
mod records_telemetry;
