//! Agent Legibility:
//! - Entrypoint: `execute_llm_request` builds a provider request, runs streaming or non-streaming execution, and applies retry policy.
//! - Common changes:
//!   - Request assembly lives in `request_builder.rs`.
//!   - Retry policy helpers live in `retry.rs`.
//!   - Streaming bridge helpers live in `streaming.rs`.
//!   - Copilot runtime integration lives in `copilot_runtime.rs`.
//! - Constraints: Preserve retry semantics, previous-response-chain recovery, and prompt-cache telemetry behavior.
//! - Verify: `cargo check -p vtcode && cargo test -p vtcode --bin vtcode llm_request`

mod context_management;
mod copilot_runtime;
mod dispatch;
mod execution;
mod metrics;
mod prompt_assembly;
mod prompt_runtime;
mod prompt_sections;
mod request_builder;
mod request_context;
mod response_chain;
mod retry;
mod snapshot;
mod streaming;
#[cfg(test)]
mod tests;
mod tool_shaping;

use crate::agent::runloop::unified::stop_requests::wait_for_stop;
use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use tokio::task;
#[cfg(debug_assertions)]
use tracing::debug;
use vtcode_core::config::types::ReasoningEffortLevel;
#[cfg(test)]
use vtcode_core::config::{OpenAIPromptCacheKeyMode, PromptCachingConfig};
use vtcode_core::llm::provider::{self as uni, ParallelToolConfig, supports_responses_chaining};

use crate::agent::runloop::unified::extract_action_from_messages;
#[cfg(test)]
use crate::agent::runloop::unified::incremental_system_prompt::PromptCacheShapingMode;
use crate::agent::runloop::unified::reasoning::resolve_reasoning_visibility;
use crate::agent::runloop::unified::run_loop_context::StreamedToolCallItem;
use crate::agent::runloop::unified::turn::context::TurnProcessingContext;
use crate::agent::runloop::unified::turn::tool_outcomes::helpers::LoopTracker;
use crate::agent::runloop::unified::ui_interaction::{PlaceholderSpinner, StreamProgressEvent, StreamSpinnerOptions};
use crate::agent::runloop::unified::ui_interaction_stream::{
    FirstProgressTimeout, render_stream_with_options_and_copilot_runtime_impl_with_steering,
    stream_and_render_response_with_options_impl_first_progress_timeout,
};
use crate::agent::runloop::unified::wait_feedback::{
    WAIT_KEEPALIVE_INITIAL, WAIT_KEEPALIVE_INTERVAL, wait_keepalive_message,
};
use copilot_runtime::{CopilotRuntimeHost, prompt_session_to_stream};
use request_builder::{build_turn_request, interrupted_provider_error};
use response_chain::update_previous_response_chain_after_success_shared;
#[cfg(test)]
use retry::is_retryable_llm_error;
pub(crate) use retry::is_unmatched_tool_result_error;
#[cfg(test)]
use retry::{DEFAULT_LLM_RETRY_ATTEMPTS, MAX_LLM_RETRY_ATTEMPTS};
use retry::{
    PostToolRetryAction, classify_llm_error, compact_error_message, compact_tool_messages_for_retry,
    has_recent_tool_responses, is_previous_response_chain_error, is_stream_timeout_error,
    llm_first_progress_timeout_secs, llm_retry_attempts, next_post_tool_retry_action,
    switch_to_non_streaming_retry_mode,
};
use snapshot::capture_turn_request_snapshot;
#[cfg(test)]
use snapshot::{is_openai_prompt_cache_enabled, is_session_affinity_key_enabled, resolve_prompt_cache_shaping_mode};
use streaming::HarnessStreamingBridge;
#[cfg(test)]
use vtcode_core::config::build_openai_prompt_cache_key;

async fn run_standard_stream_attempt(
    ctx: &mut TurnProcessingContext<'_>,
    request: uni::LLMRequest,
    first_progress_timeout_secs: u64,
    spinner: &PlaceholderSpinner,
    stream_options: StreamSpinnerOptions,
    progress: &mut (dyn FnMut(StreamProgressEvent) + Send),
) -> Result<(uni::LLMResponse, bool)> {
    stream_and_render_response_with_options_impl_first_progress_timeout(
        &**ctx.provider_client,
        request,
        Some(Duration::from_secs(first_progress_timeout_secs)),
        spinner,
        ctx.renderer,
        ctx.ctrl_c_state,
        ctx.ctrl_c_notify,
        stream_options,
        Some(progress),
        Some(ctx.runtime_steering),
    )
    .await
    .map_err(anyhow::Error::new)
}

fn finish_streaming_bridge_success(ctx: &mut TurnProcessingContext<'_>, stream_bridge: &mut HarnessStreamingBridge) {
    let streamed_items = stream_bridge
        .take_streamed_tool_call_items()
        .into_iter()
        .map(|(call_id, (item_id, tool_name))| (call_id, StreamedToolCallItem { item_id, tool_name }));
    ctx.harness_state.remember_streamed_tool_call_items(streamed_items);
    stream_bridge.complete_open_items();
    if let Some(item_id) = stream_bridge.assistant_item_id() {
        ctx.harness_state.mark_streamed_response_event_emitted(item_id.to_string());
    }
}

/// Execute an LLM request and return the response.
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(crate) async fn execute_llm_request(
    ctx: &mut TurnProcessingContext<'_>,
    step_count: usize,
    active_model: &str,
    max_tokens_opt: Option<u32>,
    tool_free_recovery: bool,
    parallel_cfg_opt: Option<Box<ParallelToolConfig>>,
) -> Result<(uni::LLMResponse, bool)> {
    execute_llm_request_with_options_impl(
        ctx,
        step_count,
        active_model,
        max_tokens_opt,
        tool_free_recovery,
        parallel_cfg_opt,
        false,
        None,
        #[cfg(test)]
        None,
    )
    .await
}

impl TurnProcessingContext<'_> {
    /// Execute an LLM request with per-request output handling options.
    pub(crate) async fn execute_llm_request_with_options(
        &mut self,
        step_count: usize,
        active_model: &str,
        max_tokens_opt: Option<u32>,
        tool_free_recovery: bool,
        parallel_cfg_opt: Option<Box<ParallelToolConfig>>,
        suppress_output: bool,
        loop_tracker: Option<&mut LoopTracker>,
    ) -> Result<(uni::LLMResponse, bool)> {
        execute_llm_request_with_options_impl(
            self,
            step_count,
            active_model,
            max_tokens_opt,
            tool_free_recovery,
            parallel_cfg_opt,
            suppress_output,
            loop_tracker,
            #[cfg(test)]
            None,
        )
        .await
    }
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
async fn execute_llm_request_with_options_impl(
    ctx: &mut TurnProcessingContext<'_>,
    step_count: usize,
    active_model: &str,
    max_tokens_opt: Option<u32>,
    tool_free_recovery: bool,
    parallel_cfg_opt: Option<Box<ParallelToolConfig>>,
    suppress_output: bool,
    mut loop_tracker: Option<&mut LoopTracker>,
    #[cfg(test)] request_messages_override: Option<Arc<Vec<uni::Message>>>,
) -> Result<(uni::LLMResponse, bool)> {
    let assembled = execution::assemble_llm_request(
        ctx,
        step_count,
        active_model,
        max_tokens_opt,
        tool_free_recovery,
        parallel_cfg_opt,
        suppress_output,
        #[cfg(test)]
        request_messages_override,
    )
    .await?;
    let execution::AssembledLlmRequest {
        turn_snapshot,
        active_model,
        suppress_output,
        first_progress_timeout_secs,
        supports_non_streaming,
        use_streaming: initial_use_streaming,
        mut request,
        has_tools,
        runtime_tools,
        continuation_messages,
    } = assembled;
    let mut state = execution::LlmRetryState::new(ctx, initial_use_streaming);

    while state.attempt < state.max_retries {
        if matches!(
            execution::admit_attempt(ctx, &turn_snapshot, &active_model, &mut state, step_count).await?,
            execution::LoopHeadFlow::Break
        ) {
            break;
        }
        let prep =
            execution::prepare_attempt(ctx, &turn_snapshot, &mut state, &mut request, has_tools, step_count).await;
        let dispatch = dispatch::dispatch_llm_attempt(
            ctx,
            &turn_snapshot,
            &active_model,
            &state,
            &prep,
            &request,
            step_count,
            suppress_output,
            has_tools,
            &runtime_tools,
            first_progress_timeout_secs,
            &mut loop_tracker,
        )
        .await;
        let step_result = match dispatch {
            dispatch::AttemptDispatch::Finished(result) => *result,
            dispatch::AttemptDispatch::Abort(error) => return Err(error),
        };
        execution::record_attempt_outcome(
            ctx,
            &active_model,
            &state,
            &step_result,
            prep.attempt_started_at,
            step_count,
        );
        #[cfg(debug_assertions)]
        {
            debug!(
                target = "vtcode::agent::llm",
                model = %active_model,
                streaming = state.use_streaming,
                step = step_count,
                elapsed_ms = state.request_timer.elapsed().as_millis(),
                succeeded = step_result.is_ok(),
                attempt = state.attempt + 1,
                "Provider request finished"
            );
        }
        match execution::apply_attempt_outcome(
            ctx,
            &turn_snapshot,
            &active_model,
            &mut state,
            &prep,
            &mut request,
            &continuation_messages,
            supports_non_streaming,
            step_result,
        )
        .await?
        {
            execution::AttemptContinuation::Retry => continue,
            execution::AttemptContinuation::Break => break,
        }
    }

    execution::finalize_llm_request(ctx, &turn_snapshot, &active_model, &mut state, step_count)
}
