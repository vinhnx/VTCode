//! Tool execution history accessors for ToolRegistry.

use serde_json::Value;
use std::time::Duration;

use super::ToolRegistry;

impl ToolRegistry {
    /// Whether the tool's own registered schema declares `output_fields`
    /// (host projection must stay off; the handler owns the semantics).
    /// Serve paths outside staging consult this so replay projection
    /// matches fresh-execution behavior exactly.
    pub fn handler_owns_output_fields(&self, tool_name: &str) -> bool {
        let registration = self.inventory.registration_for(tool_name);
        registration
            .as_ref()
            .and_then(|registration| registration.parameter_schema())
            .is_some_and(|schema| {
                crate::tools::output_limits::handler_accepts_field(
                    Some(schema),
                    vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD,
                )
            })
    }

    /// Args form records were stored under: handler args with host
    /// metadata stripped — except handler-owned `output_fields`, which
    /// records retain. Exact-match finders must query in this form or
    /// fields-carrying calls can never hit (safe miss, but wasteful).
    fn record_query_args(&self, tool_name: &str, args: &Value) -> Value {
        if self.handler_owns_output_fields(tool_name) {
            crate::tools::output_limits::args_without_named_output_metadata(args, true, false)
        } else {
            crate::tools::output_limits::args_without_output_metadata(args)
        }
    }

    /// Project a canonical stored value for one call, honoring
    /// handler-owned `output_fields` and rejecting invalid field shapes
    /// (`None` falls through to execution for a corrective preflight error).
    fn project_for_call(&self, tool_name: &str, args: &Value, stored: Value) -> Option<Value> {
        if self.handler_owns_output_fields(tool_name) {
            return Some(stored);
        }
        let fields = crate::tools::output_limits::output_fields(args).ok()?;
        Some(crate::tools::output_limits::project_output_fields(stored, &fields))
    }

    /// Find a recent successful output for a tool call with identical args.
    pub fn find_recent_successful_output(&self, tool_name: &str, args: &Value, max_age: Duration) -> Option<Value> {
        let query_args = self.record_query_args(tool_name, args);
        let stored = self
            .execution_history
            .find_recent_successful_result(tool_name, &query_args, max_age)?;
        self.project_for_call(tool_name, args, stored)
    }

    /// Find the most recent successful output for a read-only tool call that
    /// targets the same file path with a compatible read shape.  Returns
    /// `None` for non-read-only tools or when no path can be extracted.
    pub fn find_recent_successful_by_read_target(
        &self,
        tool_name: &str,
        args: &Value,
        max_age: Duration,
    ) -> Option<Value> {
        let stored = self
            .execution_history
            .find_recent_successful_by_read_target(tool_name, args, max_age)?;
        self.project_for_call(tool_name, args, stored)
    }

    /// Find continuation metadata from a recent chunked file-read result for the same path.
    ///
    /// Supports both `read_file` and `file_operation` (read action) history records.
    pub fn find_recent_read_file_spool_progress(&self, path: &str, max_age: Duration) -> Option<(usize, usize)> {
        self.execution_history.find_recent_read_file_spool_progress(path, max_age)
    }

    /// Get the current number of stored execution records.
    pub fn execution_history_len(&self) -> usize {
        self.execution_history.len()
    }

    #[cfg(test)]
    /// Get recent tool executions (successes and failures).
    pub(crate) fn get_recent_tool_records(&self, count: usize) -> Vec<super::execution_history::ToolExecutionRecord> {
        self.execution_history.get_recent_records(count)
    }
}
