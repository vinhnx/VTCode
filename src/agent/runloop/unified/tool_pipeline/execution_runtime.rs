use anstyle::Color;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tracing::warn;
use vtcode_core::config::ToolDisplayMode;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::tools::registry::{ExecSettlementMode, ToolProgressCallback, ToolRegistry};
use vtcode_core::tools::result_cache::{ToolCacheKey, ToolResultCache};
use vtcode_core::tools::tool_intent;
use vtcode_core::utils::style_helpers::ColorPalette;

use crate::agent::runloop::tool_output::resolve_stdout_tail_limit;
use crate::agent::runloop::unified::inline_events::harness::{
    HarnessEventEmitter, tool_delta_event, tool_output_started_event,
};
use crate::agent::runloop::unified::progress::ProgressReporter;
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::tool_reads::spool_chunk_read_path;

use crate::agent::runloop::unified::ui_interaction::PlaceholderSpinner;

use super::{is_exec_session_call, streams_pty_output};

use super::cache::{cache_target_path, create_enhanced_cache_key, is_tool_cacheable, stream_command_parts};
use super::execution::execute_tool_with_timeout_ref_prevalidated;
use super::execution_helpers::{build_tool_status_message, is_loop_detection_status, parse_cached_output};
use super::file_conflict_runtime::{RuntimeToolExecution, into_runtime_tool_execution};
use super::pty_stream::PtyStreamRuntime;
use super::status::{TOOL_EXECUTION_METADATA_FIELD, ToolExecutionStatus, command_left_running};

struct ProgressCallbackGuard<'a> {
    registry: &'a ToolRegistry,
    previous: Option<Option<ToolProgressCallback>>,
}

impl<'a> ProgressCallbackGuard<'a> {
    fn replace(registry: &'a ToolRegistry, callback: ToolProgressCallback) -> Self {
        let previous = registry.replace_progress_callback(Some(callback));
        Self { registry, previous: Some(previous) }
    }
}

impl Drop for ProgressCallbackGuard<'_> {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            let _ = self.registry.replace_progress_callback(previous);
        }
    }
}

#[derive(Clone)]
struct StreamingOutputCoalescer {
    started_emitted: Arc<Mutex<bool>>,
    harness_emitter: HarnessEventEmitter,
    tool_item_id: String,
    tool_call_id: String,
}

impl StreamingOutputCoalescer {
    fn new(harness_emitter: HarnessEventEmitter, tool_item_id: String, tool_call_id: String) -> Self {
        Self {
            started_emitted: Arc::new(Mutex::new(false)),
            harness_emitter,
            tool_item_id,
            tool_call_id,
        }
    }

    fn on_chunk(&self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        let mut started = self.started_emitted.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !*started {
            let _ = self
                .harness_emitter
                .emit(tool_output_started_event(self.tool_item_id.clone(), Some(self.tool_call_id.as_str())));
            *started = true;
        }

        // Avoid cloning the full output on each chunk; completion carries the snapshot.
        let _ = self.harness_emitter.emit(tool_delta_event(
            self.tool_item_id.clone(),
            Some(self.tool_call_id.as_str()),
            chunk,
        ));
    }

    fn flush(&self) {}
}

fn build_streaming_progress_callback(
    base_callback: ToolProgressCallback,
    harness_emitter: Option<HarnessEventEmitter>,
    tool_item_id: &str,
    tool_call_id: &str,
) -> (ToolProgressCallback, Option<StreamingOutputCoalescer>) {
    let Some(harness_emitter) = harness_emitter else {
        return (base_callback, None);
    };

    let coalescer = StreamingOutputCoalescer::new(harness_emitter, tool_item_id.to_string(), tool_call_id.to_string());
    let callback_coalescer = coalescer.clone();

    let callback: ToolProgressCallback = Arc::new(move |progress_tool_name: &str, chunk: &str| {
        base_callback(progress_tool_name, chunk);
        callback_coalescer.on_chunk(chunk);
    });
    (callback, Some(coalescer))
}

fn should_show_loading_ui_for_tool_call(name: &str, args: &Value) -> bool {
    spool_chunk_read_path(name, args).is_none()
}

fn set_tool_execution_status(handle: &vtcode_ui::tui::app::InlineHandle, tool_name: &str, args: &Value) {
    let callout = vtcode_commons::tool_headlines::tool_activity(tool_name, args, None).callout();
    handle.set_input_status(Some(format!("{callout}...")), None);
}

#[derive(Clone, Copy)]
enum CacheLookupPhase {
    Initial,
    LoopDetection,
}

impl CacheLookupPhase {
    fn malformed_entry_log(self) -> &'static str {
        match self {
            Self::Initial => "Discarding malformed cached output",
            Self::LoopDetection => "Discarding malformed cached output after loop detection",
        }
    }

    fn should_log_miss(self) -> bool {
        matches!(self, Self::Initial)
    }
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)] // pipeline function, all params needed
pub(super) async fn execute_with_cache_and_streaming(
    registry: &mut ToolRegistry,
    tool_result_cache: &Arc<tokio::sync::RwLock<ToolResultCache>>,
    name: &str,
    tool_item_id: &str,
    tool_call_id: &str,
    args_val: &Value,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    handle: &vtcode_ui::tui::app::InlineHandle,
    harness_emitter: Option<HarnessEventEmitter>,
    vt_cfg: Option<&VTCodeConfig>,
    max_tool_retries: usize,
    exec_settlement_mode: ExecSettlementMode,
    safety_prevalidated: bool,
) -> RuntimeToolExecution {
    let is_cacheable_tool = is_tool_cacheable(name, args_val)
        && !registry.is_completion_verifier_call(name, args_val)
        && !registry.has_patch_recovery_read(name, args_val);
    let cache_target = cache_target_path(name, args_val);

    if is_cacheable_tool
        && let Some(cached_status) =
            lookup_cached_status(registry, tool_result_cache, name, args_val, &cache_target, CacheLookupPhase::Initial)
                .await
    {
        return into_runtime_tool_execution(name, args_val, cached_status);
    }

    // Command and PTY calls can mutate arbitrary files without returning a
    // structured modified_files list. Invalidate filesystem-derived results
    // before executing a cache miss, while preserving cache hits for genuinely
    // read-only command results such as path-scoped `git diff`.
    if tool_intent::is_command_session_tool(name) {
        let mut cache = tool_result_cache.write().await;
        cache.invalidate_after_external_command();
    }

    handle.force_redraw();

    let show_loading_ui = should_show_loading_ui_for_tool_call(name, args_val);
    if !show_loading_ui {
        set_tool_execution_status(handle, name, args_val);
    }

    let verb_callouts = vt_cfg.is_none_or(|config| config.ui.verb_callouts);
    let progress_reporter = if show_loading_ui {
        let progress_reporter = ProgressReporter::new();
        progress_reporter.set_total(100).await;
        progress_reporter.set_progress(0).await;
        let progress_headline = if verb_callouts {
            vtcode_commons::tool_headlines::tool_activity(name, args_val, None)
                .object()
                .to_string()
        } else {
            name.to_string()
        };
        progress_reporter.set_message(format!("Starting {progress_headline}...")).await;
        Some(progress_reporter)
    } else {
        None
    };

    let tool_spinner = if show_loading_ui {
        let status_message = build_tool_status_message(name, args_val, verb_callouts);
        let spinner = PlaceholderSpinner::with_progress(handle, None, None, status_message, progress_reporter.as_ref());
        spinner.set_defer_restore(true);
        Some(spinner)
    } else {
        None
    };

    let should_stream_pty = streams_pty_output(name, args_val);
    debug_assert!(
        show_loading_ui || !should_stream_pty,
        "loading-ui suppression should only apply to non-PTY tool calls"
    );
    let mut pty_stream_runtime: Option<PtyStreamRuntime> = None;
    let mut output_coalescer: Option<StreamingOutputCoalescer> = None;
    let _progress_callback_guard = if should_stream_pty {
        let progress_reporter = progress_reporter.clone().unwrap_or_default();
        let stream_command = extract_pty_stream_command(name, args_val);
        let tail_limit = resolve_stdout_tail_limit(vt_cfg);
        let (runtime, callback) = PtyStreamRuntime::start(
            handle.clone(),
            progress_reporter,
            tail_limit,
            stream_command,
            compact_command_header(vt_cfg),
            registry.pty_config().clone(),
            Some(registry.workspace_root()),
            pty_stream_owner(name, args_val),
        );
        let (callback, coalescer) =
            build_streaming_progress_callback(callback, harness_emitter, tool_item_id, tool_call_id);
        pty_stream_runtime = Some(runtime);
        output_coalescer = coalescer;
        Some(ProgressCallbackGuard::replace(registry, callback))
    } else {
        None
    };

    let outcome = execute_tool_with_timeout_ref_prevalidated(
        registry,
        name,
        args_val,
        ctrl_c_state,
        ctrl_c_notify,
        progress_reporter.as_ref(),
        max_tool_retries,
        exec_settlement_mode,
        safety_prevalidated,
        Some(tool_item_id),
    )
    .await;

    if let Some(runtime) = pty_stream_runtime {
        let color = pty_header_color(&outcome);
        if outcome.left_running() {
            runtime.detach(color).await;
        } else {
            runtime.shutdown(color).await;
        }
    }
    if let Some(coalescer) = output_coalescer.as_ref() {
        coalescer.flush();
    }

    let outcome = if is_cacheable_tool && is_loop_detection_status(&outcome) {
        match lookup_cached_status(
            registry,
            tool_result_cache,
            name,
            args_val,
            &cache_target,
            CacheLookupPhase::LoopDetection,
        )
        .await
        {
            Some(status) => {
                if let Some(tool_spinner) = tool_spinner.as_ref() {
                    tool_spinner.finish();
                }
                return into_runtime_tool_execution(name, args_val, status);
            }
            None => outcome,
        }
    } else {
        outcome
    };

    if let ToolExecutionStatus::Success { .. } = &outcome
        && let Some(tool_spinner) = tool_spinner.as_ref()
    {
        tool_spinner.finish();
    }

    let runtime_execution = into_runtime_tool_execution(name, args_val, outcome);

    if let RuntimeToolExecution::Completed(status) = &runtime_execution {
        cache_successful_output(registry, tool_result_cache, name, args_val, &cache_target, status).await;
    }

    runtime_execution
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)] // parallel execution path, all params needed
pub(crate) async fn execute_prevalidated_read_only_with_cache(
    registry: &ToolRegistry,
    tool_result_cache: &Arc<tokio::sync::RwLock<ToolResultCache>>,
    name: &str,
    args_val: &Value,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    progress_reporter: Option<&ProgressReporter>,
    max_tool_retries: usize,
    exec_settlement_mode: ExecSettlementMode,
    safety_prevalidated: bool,
    invocation_id: Option<&str>,
) -> ToolExecutionStatus {
    let is_cacheable_tool = is_tool_cacheable(name, args_val)
        && !registry.is_completion_verifier_call(name, args_val)
        && !registry.has_patch_recovery_read(name, args_val);
    let cache_target = cache_target_path(name, args_val);
    if is_cacheable_tool
        && let Some(cached_status) =
            lookup_cached_status(registry, tool_result_cache, name, args_val, &cache_target, CacheLookupPhase::Initial)
                .await
    {
        return cached_status;
    }

    let status = execute_tool_with_timeout_ref_prevalidated(
        registry,
        name,
        args_val,
        ctrl_c_state,
        ctrl_c_notify,
        progress_reporter,
        max_tool_retries,
        exec_settlement_mode,
        safety_prevalidated,
        invocation_id,
    )
    .await;

    cache_successful_output(registry, tool_result_cache, name, args_val, &cache_target, &status).await;

    status
}

async fn cache_successful_output(
    registry: &ToolRegistry,
    tool_result_cache: &Arc<tokio::sync::RwLock<ToolResultCache>>,
    name: &str,
    args_val: &Value,
    cache_target: &str,
    status: &ToolExecutionStatus,
) {
    if !is_tool_cacheable(name, args_val) || registry.is_completion_verifier_call(name, args_val) {
        return;
    }

    if let ToolExecutionStatus::Success { output, command_success, .. } = status
        && should_cache_success_output(name, output, *command_success)
    {
        let (_, cache_key) = workspace_scoped_cache_key(registry, name, args_val, cache_target);
        let mut cache_output = output.clone();
        if let Some(object) = cache_output.as_object_mut() {
            object.remove(TOOL_EXECUTION_METADATA_FIELD);
        }
        let output_json = serde_json::to_string(&cache_output).unwrap_or_else(|_| "{}".to_string());
        let mut cache = tool_result_cache.write().await;
        cache.insert_arc(cache_key, Arc::new(output_json));
    }
}

fn pty_header_color(status: &ToolExecutionStatus) -> Color {
    status.display_status().color(ColorPalette::default())
}

fn should_cache_success_output(name: &str, output: &Value, command_success: bool) -> bool {
    if !command_success {
        return false;
    }

    if output.get("next_continue_args").is_some() || output.get("next_read_args").is_some() {
        return false;
    }

    // Projected results (output_fields) must not enter the runloop cache:
    // the cache key cannot distinguish every projected variant (code_search
    // identity normalization), so a trimmed payload could be replayed as
    // the full result. History replay still serves these calls from the
    // canonical pre-projection record with per-caller projection.
    if output.get(vtcode_core::tools::OUTPUT_FIELDS_APPLIED_KEY).is_some() {
        return false;
    }

    if !tool_intent::is_command_session_tool(name) {
        return true;
    }

    if output.get("has_more").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if output.get("process_id").is_some() {
        return false;
    }
    if command_left_running(output) {
        return false;
    }
    if output.get("is_exited").is_some() && output.get("exit_code").is_none() {
        return false;
    }

    true
}

/// Whether the live PTY header renders in compact one-line form. Compact
/// completion collapses the block to a count row, so the running header
/// must not flash the full wrapped command first. No config matches the
/// renderer default (compact); unknown modes normalize to expanded there.
/// Alt+T syncs the live config slot: at once between turns, and from the next
/// model request during one.
fn compact_command_header(vt_cfg: Option<&VTCodeConfig>) -> bool {
    vt_cfg.is_none_or(|config| matches!(config.ui.tool_display_mode, ToolDisplayMode::Compact))
}

/// Session id owning the live block. Only same-session polls may replace it;
/// a new command launch gets `None` and starts its own block.
fn pty_stream_owner(tool_name: &str, args: &Value) -> Option<String> {
    if !is_exec_session_call(tool_name, args) {
        return None;
    }
    // `next_continue_args` uses the compact `s` spelling; reading only
    // `session_id` would leave the owner unset and make each poll append a
    // fresh block instead of replacing the shared one.
    vtcode_core::tools::command_args::session_id_text(args).map(str::to_string)
}

fn extract_pty_stream_command(tool_name: &str, args: &Value) -> Option<String> {
    if let Some(parts) = stream_command_parts(tool_name, args) {
        return Some(parts.join(" "));
    }
    // Display-only fallback: `stream_command_parts` needs `shell_words::split`,
    // which fails on unbalanced quotes. Show the raw string (folded and capped
    // downstream) instead of no header. Cache paths stay strict via
    // `command_parts_for_cache` and are untouched.
    if !tool_intent::is_command_run_tool_call(tool_name, args) {
        return None;
    }
    let raw = args
        .get("command")
        .or_else(|| args.get("cmd"))
        .or_else(|| args.get("raw_command"))
        .and_then(Value::as_str)?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn workspace_scoped_cache_key(
    registry: &ToolRegistry,
    name: &str,
    args_val: &Value,
    cache_target: &str,
) -> (String, ToolCacheKey) {
    let workspace_path = registry.workspace_root().to_string_lossy().into_owned();
    let cache_key = create_enhanced_cache_key(name, args_val, cache_target, &workspace_path);
    (workspace_path, cache_key)
}

async fn lookup_cached_status(
    registry: &ToolRegistry,
    tool_result_cache: &Arc<tokio::sync::RwLock<ToolResultCache>>,
    name: &str,
    args_val: &Value,
    cache_target: &str,
    phase: CacheLookupPhase,
) -> Option<ToolExecutionStatus> {
    let (workspace_path, cache_key) = workspace_scoped_cache_key(registry, name, args_val, cache_target);
    let cached_output = {
        let cache = tool_result_cache.read().await;
        cache.get(&cache_key)
    };
    if let Some(cached_output) = cached_output {
        match parse_cached_output(&cached_output) {
            Ok(cached_json) => {
                // Cached payloads are canonical (projected results never
                // enter the cache); serve this call's `output_fields`
                // projection, and fall through to execution on invalid
                // field shapes so preflight produces the corrective error.
                // Handler-owned `output_fields` tools skip host projection,
                // exactly as fresh execution does.
                let cached_json = if registry.handler_owns_output_fields(name) {
                    cached_json
                } else {
                    vtcode_core::tools::projected_tool_result_for_args(cached_json, args_val)?
                };
                tracing::debug!(
                    target: "vtcode.performance.cache",
                    "Cache hit for tool: {} (workspace: {})",
                    name,
                    workspace_path
                );
                return Some(ToolExecutionStatus::Success {
                    output: cached_json,
                    stdout: None,
                    modified_files: vec![],
                    command_success: true,
                });
            }
            Err(error) => {
                warn!(
                    target: "vtcode.performance.cache",
                    tool = name,
                    error = %error,
                    "{}",
                    phase.malformed_entry_log()
                );
                let mut cache = tool_result_cache.write().await;
                cache.invalidate_key(&cache_key);
            }
        }
    } else if phase.should_log_miss() {
        tracing::debug!(
            target: "vtcode.performance.cache",
            "Cache miss for tool: {} (workspace: {})",
            name,
            workspace_path
        );
    }
    None
}

#[cfg(test)]
mod tests;
