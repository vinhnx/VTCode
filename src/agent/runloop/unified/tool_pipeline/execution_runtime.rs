use anstyle::Color;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tracing::warn;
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
use super::status::{TOOL_EXECUTION_METADATA_FIELD, ToolExecutionStatus};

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

fn set_tool_execution_status(handle: &vtcode_ui::tui::app::InlineHandle, tool_name: &str) {
    let left = format!("Running {tool_name}...");
    handle.set_input_status(Some(left), None);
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
        set_tool_execution_status(handle, name);
    }

    let verb_callouts = vt_cfg.is_none_or(|config| config.ui.verb_callouts);
    let progress_reporter = if show_loading_ui {
        let progress_reporter = ProgressReporter::new();
        progress_reporter.set_total(100).await;
        progress_reporter.set_progress(0).await;
        let progress_headline = if verb_callouts {
            vtcode_commons::tool_headlines::verb_callout_headline(name, args_val, None)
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
    )
    .await;

    if let Some(runtime) = pty_stream_runtime {
        runtime.shutdown(pty_header_color(&outcome)).await;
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

    if !tool_intent::is_command_session_tool(name) {
        return true;
    }

    if output.get("has_more").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if output.get("process_id").is_some() {
        return false;
    }
    if output.get("is_exited").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    if output.get("is_exited").is_some() && output.get("exit_code").is_none() {
        return false;
    }

    true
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
mod tests {
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::mpsc;
    use vtcode_core::config::constants::tools;
    use vtcode_core::tools::registry::{ExecSettlementMode, ToolRegistry};
    use vtcode_core::tools::result_cache::ToolResultCache;
    use vtcode_ui::tui::app::{InlineCommand, InlineHandle};

    use super::{
        ProgressCallbackGuard, StreamingOutputCoalescer, TOOL_EXECUTION_METADATA_FIELD,
        execute_prevalidated_read_only_with_cache, extract_pty_stream_command, pty_stream_owner,
        set_tool_execution_status, should_cache_success_output, should_show_loading_ui_for_tool_call,
    };
    use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
    use crate::agent::runloop::unified::state::CtrlCState;
    use tempfile::TempDir;

    #[test]
    fn extracts_command_for_run_pty_cmd() {
        let args = json!({ "command": "cargo check -p vtcode-core" });
        assert_eq!(
            extract_pty_stream_command(tools::RUN_PTY_CMD, &args),
            Some("cargo check -p vtcode-core".to_string())
        );
    }

    #[test]
    fn pty_stream_owner_accepts_compact_session_id() {
        assert_eq!(
            pty_stream_owner(tools::WRITE_STDIN, &json!({"action": "wait", "s": "run-1"})),
            Some("run-1".to_string())
        );
        assert_eq!(
            pty_stream_owner(tools::UNIFIED_EXEC, &json!({"action": "poll", "session_id": " run-2 "})),
            Some("run-2".to_string())
        );
        assert_eq!(pty_stream_owner(tools::RUN_PTY_CMD, &json!({"command": "cargo check"})), None);
    }

    #[test]
    fn extracts_command_for_command_session_run_action() {
        let args = json!({
            "action": "run",
            "command": ["cargo", "check", "-p", "vtcode-core"]
        });
        assert_eq!(
            extract_pty_stream_command(tools::UNIFIED_EXEC, &args),
            Some("cargo check -p vtcode-core".to_string())
        );
    }

    #[test]
    fn falls_back_to_raw_on_unbalanced_quotes() {
        // `shell_words::split` fails on `python3 -c "`; display still shows
        // the raw string instead of dropping the header entirely.
        let args = json!({ "command": "python3 -c \"" });
        assert_eq!(extract_pty_stream_command(tools::RUN_PTY_CMD, &args), Some("python3 -c \"".to_string()));
    }

    #[test]
    fn ignores_non_run_command_session_actions() {
        let args = json!({
            "action": "poll",
            "session_id": "run-123"
        });
        assert_eq!(extract_pty_stream_command(tools::UNIFIED_EXEC, &args), None);
    }

    #[test]
    fn appends_args_suffix_for_run_pty_cmd() {
        let args = json!({
            "command": "cargo",
            "args": ["check", "-p", "vtcode-core"]
        });
        assert_eq!(
            extract_pty_stream_command(tools::RUN_PTY_CMD, &args),
            Some("cargo check -p vtcode-core".to_string())
        );
    }

    #[tokio::test]
    async fn progress_callback_guard_restores_previous_on_drop() {
        let temp_dir = TempDir::new().expect("create temp dir");
        let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;

        let first_hits = Arc::new(AtomicUsize::new(0));
        let first_hits_clone = Arc::clone(&first_hits);
        registry.set_progress_callback(Arc::new(move |_, _| {
            let _ = first_hits_clone.fetch_add(1, Ordering::SeqCst);
        }));

        let second_hits = Arc::new(AtomicUsize::new(0));
        let second_hits_clone = Arc::clone(&second_hits);

        {
            let _guard = ProgressCallbackGuard::replace(
                &registry,
                Arc::new(move |_, _| {
                    let _ = second_hits_clone.fetch_add(1, Ordering::SeqCst);
                }),
            );

            if let Some(current) = registry.progress_callback() {
                current("run_pty_cmd", "chunk");
            }
            assert_eq!(second_hits.load(Ordering::SeqCst), 1);
        }

        if let Some(current) = registry.progress_callback() {
            current("run_pty_cmd", "chunk");
        }
        assert_eq!(first_hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn caches_completed_command_outputs_only() {
        let completed = json!({
            "output": "diff --git a b",
            "exit_code": 0,
            "is_exited": true
        });
        let partial = json!({
            "output": "partial",
            "is_exited": false,
            "process_id": "run-123",
            "next_continue_args": {
                "session_id": "run-123"
            }
        });
        let chunked = json!({
            "content": "partial",
            "next_read_args": {
                "path": ".vtcode/context/tool_outputs/out.txt",
                "offset": 41,
                "limit": 40
            }
        });

        assert!(should_cache_success_output(tools::RUN_PTY_CMD, &completed, true));
        assert!(!should_cache_success_output(tools::RUN_PTY_CMD, &partial, true));
        assert!(!should_cache_success_output(tools::READ_FILE, &chunked, true));
    }

    #[test]
    fn caches_non_command_success_outputs() {
        let output = json!({"results": []});

        assert!(should_cache_success_output("read_file", &output, true));
    }

    #[tokio::test]
    async fn prevalidated_read_only_execution_populates_shared_cache() {
        let temp_dir = TempDir::new().expect("create temp dir");
        let file_path = temp_dir.path().join("fixture.txt");
        std::fs::write(&file_path, "before\n").expect("write initial fixture");
        let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
        let cache = Arc::new(tokio::sync::RwLock::new(ToolResultCache::new(8)));
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(tokio::sync::Notify::new());
        let args = json!({"path": "fixture.txt", "line_start": 1, "line_end": 1});

        let first = execute_prevalidated_read_only_with_cache(
            &registry,
            &cache,
            tools::READ_FILE,
            &args,
            &ctrl_c_state,
            &ctrl_c_notify,
            None,
            0,
            ExecSettlementMode::Manual,
            false,
        )
        .await;
        let first_output = match first {
            super::ToolExecutionStatus::Success { output, .. } => output,
            other => panic!("expected first read to succeed, got {other:?}"),
        };
        assert_eq!(cache.read().await.stats().current_size, 1);

        std::fs::write(&file_path, "after\n").expect("write updated fixture");
        let second = execute_prevalidated_read_only_with_cache(
            &registry,
            &cache,
            tools::READ_FILE,
            &args,
            &ctrl_c_state,
            &ctrl_c_notify,
            None,
            0,
            ExecSettlementMode::Manual,
            false,
        )
        .await;
        let second_output = match second {
            super::ToolExecutionStatus::Success { output, .. } => output,
            other => panic!("expected cached read to succeed, got {other:?}"),
        };

        let mut first_cached_shape = first_output;
        first_cached_shape
            .as_object_mut()
            .expect("read output object")
            .remove(TOOL_EXECUTION_METADATA_FIELD);
        assert_eq!(second_output, first_cached_shape);
        assert_eq!(cache.read().await.stats().hits, 1);
    }

    #[tokio::test]
    async fn required_git_inspection_bypasses_the_shared_pipeline_cache() {
        let dir = TempDir::new().unwrap();
        for argv in [vec!["init", "--quiet"], vec!["add", "fixture.txt"]] {
            std::fs::write(dir.path().join("fixture.txt"), "before\n").unwrap();
            assert!(
                std::process::Command::new("git")
                    .args(argv)
                    .current_dir(dir.path())
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let registry = ToolRegistry::new(dir.path().to_path_buf()).await;
        registry.allow_all_tools().await.unwrap();
        let cache = Arc::new(tokio::sync::RwLock::new(ToolResultCache::new(8)));
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let notify = Arc::new(tokio::sync::Notify::new());
        let command = "git diff -- fixture.txt";
        let args = json!({"cmd":command});
        let first = execute_prevalidated_read_only_with_cache(
            &registry,
            &cache,
            tools::EXEC_COMMAND,
            &args,
            &ctrl_c_state,
            &notify,
            None,
            0,
            ExecSettlementMode::Manual,
            false,
        )
        .await;
        assert!(matches!(first, super::ToolExecutionStatus::Success { command_success: true, .. }));
        assert_eq!(cache.read().await.stats().current_size, 1);
        std::fs::write(dir.path().join("fixture.txt"), "after\n").unwrap();
        registry
            .execute_tool(
                tools::TASK_TRACKER,
                json!({"action":"create", "items":[{
                    "description":"Review fixture", "verify":[command]
                }]}),
            )
            .await
            .unwrap();
        registry.restore_completion_verification_debt();
        let second = execute_prevalidated_read_only_with_cache(
            &registry,
            &cache,
            tools::EXEC_COMMAND,
            &args,
            &ctrl_c_state,
            &notify,
            None,
            0,
            ExecSettlementMode::Manual,
            false,
        )
        .await;
        let super::ToolExecutionStatus::Success { output, .. } = second else {
            panic!("{second:?}")
        };
        assert!(output.to_string().contains("+after"), "{output}");
        assert_eq!(cache.read().await.stats().hits, 0);
        assert!(registry.completion_verifier_passed(command));
    }

    #[test]
    fn suppresses_loading_ui_for_spool_file_reads() {
        let read_args = json!({
            "path": ".vtcode/context/tool_outputs/command_session_123.txt",
            "offset": 41,
            "limit": 40
        });
        let unified_args = json!({
            "action": "read",
            "path": ".vtcode/context/tool_outputs/command_session_123.txt",
            "offset": 41,
            "limit": 40
        });

        assert!(!should_show_loading_ui_for_tool_call(tools::READ_FILE, &read_args));
        assert!(!should_show_loading_ui_for_tool_call(tools::UNIFIED_FILE, &unified_args));
    }

    #[test]
    fn keeps_loading_ui_for_regular_file_reads() {
        let read_args = json!({
            "path": "src/main.rs",
            "offset": 1,
            "limit": 100
        });
        let unified_read_args = json!({
            "action": "read",
            "path": "src/main.rs",
            "offset": 1,
            "limit": 100
        });
        let unified_write_args = json!({
            "action": "write",
            "path": ".vtcode/context/tool_outputs/command_session_123.txt",
            "content": "replacement"
        });

        assert!(should_show_loading_ui_for_tool_call(tools::READ_FILE, &read_args));
        assert!(should_show_loading_ui_for_tool_call(tools::UNIFIED_FILE, &unified_read_args));
        assert!(should_show_loading_ui_for_tool_call(tools::UNIFIED_FILE, &unified_write_args));
    }

    #[test]
    fn setting_tool_execution_status_shows_tool_name() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(tx);

        set_tool_execution_status(&handle, "test-tool");

        match rx.try_recv().expect("status command expected") {
            InlineCommand::SetInputStatus { left, right } => {
                assert_eq!(left.as_deref(), Some("Running test-tool..."));
                assert_eq!(right, None);
            }
            _ => panic!("expected input status command"),
        }
    }

    #[test]
    fn coalescer_emits_started_and_updated_events() {
        let temp_dir = TempDir::new().expect("create temp dir");
        let harness_path = temp_dir.path().join("events.jsonl");
        let emitter = HarnessEventEmitter::new(harness_path.clone()).expect("emitter");
        let coalescer = StreamingOutputCoalescer::new(emitter, "tool-1".to_string(), "tool_call_0".to_string());

        coalescer.on_chunk("abc");
        coalescer.on_chunk("def");
        coalescer.flush();

        let content = std::fs::read_to_string(harness_path).expect("read harness events");
        let lines = content.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 3);

        let started: serde_json::Value = serde_json::from_str(lines[0]).expect("parse event");
        assert_eq!(started["event"]["type"].as_str(), Some("item.started"));
        assert_eq!(started["event"]["item"]["output"].as_str(), Some(""));

        let first_update: serde_json::Value = serde_json::from_str(lines[1]).expect("parse event");
        assert_eq!(first_update["event"]["type"].as_str(), Some("item.updated"));
        assert_eq!(first_update["event"]["item"]["output"].as_str(), Some("abc"));

        // Each update emits only the new chunk, not the full accumulated output.
        // This avoids O(n^2) memory from cloning the full output on every chunk.
        // The final tool_output_completed_event carries the full output.
        let second_update: serde_json::Value = serde_json::from_str(lines[2]).expect("parse event");
        assert_eq!(second_update["event"]["type"].as_str(), Some("item.updated"));
        assert_eq!(second_update["event"]["item"]["output"].as_str(), Some("def"));
    }
}
