//! Output preparation and read-cache invalidation after completed execution.

use serde_json::{Value, json};

use crate::config::constants::tools;
use crate::tools::edited_file_monitor::CommandWriteBaseline;
use crate::tools::tool_intent;

use super::ToolRegistry;
use super::spool_processing::OutputBudget;

pub(super) struct ExecutionOutput {
    /// Model-facing value for this call (after `output_fields` projection).
    pub(super) normalized_value: Value,
    /// Canonical pre-projection normalized value stored in execution
    /// history. Replay serves re-project per caller from this value, so a
    /// trimmed result is never replayed as the full result.
    pub(super) record_value: Value,
    pub(super) structured_error: Option<String>,
}

impl ToolRegistry {
    /// Prepare handler output without changing breaker, history, or middleware state.
    #[cfg(test)]
    pub(super) async fn prepare_execution_output(
        &self,
        tool_name: &str,
        args: &Value,
        value: Value,
        is_mcp: bool,
        max_output_tokens: usize,
    ) -> ExecutionOutput {
        let budget = OutputBudget::mode_default(max_output_tokens);
        self.prepare_execution_output_with_baseline(tool_name, args, value, is_mcp, &budget, None)
            .await
    }

    /// As [`Self::prepare_execution_output`], with a pre-execution workspace
    /// fingerprint that turns command mutation accounting into evidence.
    pub(super) async fn prepare_execution_output_with_baseline(
        &self,
        tool_name: &str,
        args: &Value,
        value: Value,
        is_mcp: bool,
        output_budget: &OutputBudget,
        workspace_baseline: Option<super::workspace_fingerprint::WorkspaceFingerprint>,
    ) -> ExecutionOutput {
        if !is_mcp && crate::core::agent::completion::tracker_adoption_succeeded(tool_name, args, &value) {
            self.harness_context
                .tracker_adopted
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if !is_mcp && tool_name == tools::TASK_TRACKER && self.tracker_adopted_for_request() {
            self.observe_required_completion_verifiers(&value);
        }
        match workspace_baseline {
            Some(baseline) if value.get("exit_code").and_then(Value::as_i64).is_some() => {
                let after =
                    super::workspace_fingerprint::WorkspaceFingerprint::capture(self.workspace_root().clone()).await;
                let unchanged = after == Some(baseline);
                self.observe_completion_mutation_with_workspace_proof(tool_name, args, &value, unchanged);
            }
            _ => self.observe_completion_mutation(tool_name, args, &value),
        }
        // Dynamic context discovery: spool large outputs to files
        let mut value = value;
        if tool_intent::is_spool_file_read_command(tool_name, args) {
            if let Some(output) = value.as_object_mut() {
                output.insert("no_spool".to_string(), json!(true));
            } else {
                // `process_tool_output` can spool scalar/array values
                // based on their serialized size. Wrap an unusual
                // scalar result before that boundary so a safe spool
                // inspection can never create a nested spool reference.
                value = json!({"output": value, "no_spool": true});
            }
        }
        // Split processing returns both views already normalized (see
        // `process_tool_output_split`): projecting before normalization
        // would diverge for array/scalar roots between live and replay.
        let (processed_value, canonical_value) =
            self.process_tool_output_split(tool_name, value, is_mcp, output_budget).await;
        let mut normalized_value = processed_value;
        let mut record_value = canonical_value;
        if tool_name == tools::CODE_SEARCH {
            if let Some(output) = normalized_value.as_object_mut() {
                output.remove("success");
            }
            if let Some(output) = record_value.as_object_mut() {
                output.remove("success");
            }
        }
        let structured_error = structured_tool_output_error(&normalized_value);
        if structured_error.is_none() && !is_mcp {
            self.observe_source_output(tool_name, args, &record_value).await;
        }

        ExecutionOutput { normalized_value, record_value, structured_error }
    }

    /// Invalidate read records for a completed call already classified as mutating.
    pub(super) fn invalidate_mutated_reads(&self, tool_name: &str, args: &Value) {
        // Invalidate only the cache records whose read target could
        // overlap the mutated file(s).  Wiping the entire history
        // (previous behavior) defeated cross-turn dedup: any write
        // tool call would discard unrelated read-only cache hits,
        // forcing the model to re-read files whose contents hadn't
        // changed at all.
        let targets = mutated_target_paths(tool_name, args);
        if targets.is_empty() && is_pathless_mutating_command(tool_name) {
            // A mutating shell command with no identifiable target
            // (e.g. `sed -i`, `cargo build`) could have touched any
            // file. Conservatively drop every cached read so no
            // record serves stale content.
            self.execution_history.invalidate_all_reads();
        } else {
            for target in targets {
                self.execution_history.invalidate_for_path(&target);
            }
        }
    }

    /// Adopt disk changes produced by a completed agent command as agent
    /// writes, so a formatter or codegen step does not resurface as an
    /// external file conflict on the next edit.
    pub(super) async fn reconcile_command_writes(&self, baseline: Option<CommandWriteBaseline>) {
        let Some(baseline) = baseline else {
            return;
        };
        if let Err(err) = self.edited_file_monitor_ref().adopt_command_caused_writes(baseline).await {
            tracing::debug!(error = %err, "Command-write reconciliation failed");
        }
    }

    /// Whether a read-only command-session continuation call observes a
    /// process that can still write tracked files.
    ///
    /// `poll`, `wait`, and `inspect` send no input, so they classify as
    /// read-only, but the session they watch may still be running a mutating
    /// command that yielded earlier (for example a formatter started with a
    /// short yield window). Only sessions created or driven by a mutating
    /// command call qualify, so a long read-only session (`cargo check`,
    /// `rg`) never adopts an unrelated external edit.
    pub(super) async fn command_session_may_write(&self, args: &Value) -> bool {
        let Some(session_id) = crate::tools::command_args::session_id_text(args) else {
            return false;
        };
        self.exec_sessions.session_may_write(session_id).await
    }

    /// Record that the session a mutating command call created or drove may
    /// rewrite workspace files, so its later read-only polls, waits, and
    /// inspections capture a conflict baseline.
    ///
    /// A call that already observed the process exit writes nothing more, so
    /// it does not mark the retained session for later observation.
    pub(super) async fn mark_command_session_writable(&self, args: &Value, result: &Value) {
        if result.get("is_exited").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let arg_session = crate::tools::command_args::session_id_text(args);
        let result_session = result.get("session_id").and_then(Value::as_str);
        for session_id in [arg_session, result_session].into_iter().flatten() {
            self.exec_sessions.mark_session_may_write(session_id).await;
        }
    }
}

/// Extract the file paths a non-readonly tool call is about to mutate.
///
/// Returns an empty Vec for tool calls that aren't path-mutating (in which
/// case no cache invalidation is needed). Delegates to the canonical
/// `apply_patch::mutation_target_paths`, which covers singular `path`
/// fields, `destination`/`destination_path` (move/copy targets), and
/// `items`/`paths`/`files` arrays.
fn mutated_target_paths(tool_name: &str, args: &Value) -> Vec<String> {
    crate::tools::apply_patch::mutation_target_paths(tool_name, args)
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// Returns `true` for shell/command tools that can mutate files without
/// exposing a target path in their arguments (e.g. `sed -i`, `cargo build`,
/// `make`). When such a command is classified as mutating we cannot know which
/// files changed, so cached reads must be invalidated conservatively.
fn is_pathless_mutating_command(tool_name: &str) -> bool {
    matches!(tool_name, tools::UNIFIED_EXEC | tools::EXEC_COMMAND | tools::EXEC_PTY_CMD | tools::WRITE_STDIN)
}

fn structured_tool_output_error(value: &Value) -> Option<String> {
    let obj = value.as_object()?;
    if obj.get("success").and_then(Value::as_bool) == Some(false) {
        return obj
            .get("error")
            .map(tool_error_value_to_string)
            .or_else(|| Some("tool reported success=false".to_string()));
    }

    obj.get("error").map(tool_error_value_to_string)
}

fn tool_error_value_to_string(value: &Value) -> String {
    if let Some(message) = value.as_str() {
        return message.to_string();
    }
    if let Some(message) = value.get("message").and_then(Value::as_str) {
        return message.to_string();
    }
    value.to_string()
}

#[cfg(test)]
mod tests;
