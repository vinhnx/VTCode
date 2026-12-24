//! Provider dispatch stages of `execute_llm_request_with_options_impl`:
//! streaming (standard and Copilot runtime) and non-streaming attempts.

use super::execution::{AttemptPrep, LlmRetryState};
use super::snapshot::TurnRequestSnapshot;
use super::*;

/// Outcome of one provider dispatch.
pub(super) enum AttemptDispatch {
    /// Attempt finished; the result goes through telemetry and retry handling.
    Finished(Box<Result<(uni::LLMResponse, bool)>>),
    /// Fatal in-place abort: return this error from the whole request now.
    Abort(anyhow::Error),
}

#[allow(
    clippy::too_many_arguments,
    reason = "streaming dispatch mirrors the copilot runtime host construction"
)]
async fn run_streaming_dispatch(
    ctx: &mut TurnProcessingContext<'_>,
    turn_snapshot: &TurnRequestSnapshot,
    state: &LlmRetryState,
    prep: &AttemptPrep,
    request: &uni::LLMRequest,
    step_count: usize,
    suppress_output: bool,
    has_tools: bool,
    runtime_tools: &Option<Arc<Vec<uni::ToolDefinition>>>,
    first_progress_timeout_secs: u64,
    loop_tracker: &mut Option<&mut LoopTracker>,
) -> AttemptDispatch {
    let mut stream_bridge =
        HarnessStreamingBridge::new(ctx.harness_emitter, &ctx.harness_state.turn_id.0, step_count, state.attempt + 1);
    let stream_options = StreamSpinnerOptions {
        defer_finish: has_tools,
        strip_proposed_plan_blocks: turn_snapshot.planning_active,
        suppress_output,
        suppress_output_signal: (turn_snapshot.provider_name == vtcode_core::copilot::COPILOT_PROVIDER_KEY)
            .then(|| Arc::new(AtomicBool::new(suppress_output))),
    };
    let progress_handle = ctx.handle.clone();
    let progress_operation = ctx.handle.current_progress_operation();
    let mut latency =
        streaming::ResponseLatency::new(progress_operation, prep.attempt_started_at, step_count, state.attempt + 1);
    let mut progress = |event: StreamProgressEvent| {
        let phase = latency.observe(&event);
        if let Some(operation) = progress_operation {
            progress_handle.update_progress(vtcode_commons::ui_protocol::ProgressUpdate::Phase { operation, phase });
        }
        stream_bridge.on_progress(event);
    };
    let stream_result = if turn_snapshot.provider_name == vtcode_core::copilot::COPILOT_PROVIDER_KEY {
        let mut runtime_host = CopilotRuntimeHost::new(
            ctx.tool_registry,
            ctx.tool_result_cache,
            ctx.session,
            ctx.session_stats,
            ctx.plan_session,
            ctx.mcp_panel_state,
            ctx.handle,
            ctx.ctrl_c_state,
            ctx.ctrl_c_notify,
            ctx.default_placeholder.clone(),
            ctx.approval_recorder,
            ctx.decision_ledger,
            ctx.tool_permission_cache,
            ctx.permissions_state,
            ctx.vt_cfg
                .and_then(|cfg| cfg.runtime_agent_permissions.as_ref())
                .or(Some(&turn_snapshot.active_primary_agent.permissions)),
            ctx.safety_validator,
            ctx.lifecycle_hooks,
            ctx.vt_cfg,
            ctx.traj,
            ctx.harness_state,
            loop_tracker.as_deref_mut(),
            stream_options.suppress_output_signal.clone(),
            runtime_tools.as_ref(),
            ctx.skip_confirmations,
            ctx.harness_emitter,
            format!("{}-step-{}", ctx.harness_state.turn_id.0, step_count),
        );
        let exposed_tools = runtime_host.exposed_tools().to_vec();

        if let Some(start_prompt_session) = ctx
            .provider_client
            .as_ref()
            .start_copilot_prompt_session(request.clone(), &exposed_tools)
        {
            let first_progress_timeout =
                FirstProgressTimeout::starting_now(Duration::from_secs(first_progress_timeout_secs));
            tokio::pin!(start_prompt_session);
            let prompt_session = loop {
                tokio::select! {
                    biased;
                    _ = wait_for_stop(ctx.ctrl_c_state, ctx.ctrl_c_notify) => {
                        return AttemptDispatch::Abort(interrupted_provider_error(&turn_snapshot.provider_name));
                    }
                    _ = tokio::time::sleep_until(first_progress_timeout.deadline) => {
                        return AttemptDispatch::Abort(anyhow::anyhow!(
                            "LLM first token timed out after {} seconds",
                            first_progress_timeout_secs
                        ));
                    }
                    result = &mut start_prompt_session => match result {
                        Ok(prompt_session) => break prompt_session,
                        Err(error) => return AttemptDispatch::Abort(anyhow::Error::from(error)),
                    },
                    () = ctx.runtime_steering.pump_steering_while_blocked() => continue,
                }
            };
            let (mut stream, mut runtime_requests) = prompt_session_to_stream(request.model.clone(), prompt_session);
            render_stream_with_options_and_copilot_runtime_impl_with_steering(
                &turn_snapshot.provider_name,
                &mut stream,
                None,
                Some(&mut runtime_requests),
                Some(&mut runtime_host),
                Some(first_progress_timeout),
                &prep.spinner,
                ctx.renderer,
                ctx.ctrl_c_state,
                ctx.ctrl_c_notify,
                stream_options,
                Some(&mut progress),
                Some(ctx.runtime_steering),
            )
            .await
            .map_err(anyhow::Error::new)
        } else {
            drop(runtime_host);
            run_standard_stream_attempt(
                ctx,
                request.clone(),
                first_progress_timeout_secs,
                &prep.spinner,
                stream_options,
                &mut progress,
            )
            .await
        }
    } else {
        run_standard_stream_attempt(
            ctx,
            request.clone(),
            first_progress_timeout_secs,
            &prep.spinner,
            stream_options,
            &mut progress,
        )
        .await
    };

    AttemptDispatch::Finished(Box::new(match stream_result {
        Ok((response, emitted_tokens)) => {
            finish_streaming_bridge_success(ctx, &mut stream_bridge);
            Ok((response, emitted_tokens))
        }
        Err(err) => {
            stream_bridge.abort();
            Err(err)
        }
    }))
}

async fn run_non_streaming_dispatch(
    ctx: &mut TurnProcessingContext<'_>,
    turn_snapshot: &TurnRequestSnapshot,
    active_model: &str,
    prep: &AttemptPrep,
    request: &uni::LLMRequest,
) -> AttemptDispatch {
    let generate_future = ctx.provider_client.generate(request.clone());
    tokio::pin!(generate_future);
    let keepalive_started_at = tokio::time::Instant::now();
    let mut next_keepalive_at = keepalive_started_at + WAIT_KEEPALIVE_INITIAL;
    let wait_subject = format!("LLM request for model '{active_model}'");

    let result = loop {
        let cancel_notifier = wait_for_stop(ctx.ctrl_c_state, ctx.ctrl_c_notify);
        tokio::pin!(cancel_notifier);
        let keepalive_sleep = tokio::time::sleep_until(next_keepalive_at);
        tokio::pin!(keepalive_sleep);

        let (outcome, steering_woke) = tokio::select! {
            biased;
            _ = &mut cancel_notifier => (
                Some(Err(interrupted_provider_error(&turn_snapshot.provider_name))),
                false,
            ),
            res = &mut generate_future => (Some(res.map_err(anyhow::Error::from)), false),
            _ = &mut keepalive_sleep => (None, false),
            () = ctx.runtime_steering.pump_steering_while_blocked() => (None, true),
        };

        if let Some(outcome) = outcome {
            match outcome {
                Ok(response) => break Ok((response, false)),
                Err(err) => break Err(err),
            }
        }
        if steering_woke {
            continue;
        }

        let elapsed = keepalive_started_at.elapsed();
        let keepalive_message = wait_keepalive_message(&wait_subject, elapsed);
        prep.spinner.update_message(keepalive_message.clone());
        if let Err(error) =
            crate::agent::runloop::unified::turn::turn_helpers::display_status(ctx.renderer, &keepalive_message)
        {
            return AttemptDispatch::Abort(error);
        }

        next_keepalive_at += WAIT_KEEPALIVE_INTERVAL;
    };
    AttemptDispatch::Finished(Box::new(result))
}

#[allow(
    clippy::too_many_arguments,
    reason = "dispatch joins context, snapshot, retry state, and attempt preparation"
)]
pub(super) async fn dispatch_llm_attempt(
    ctx: &mut TurnProcessingContext<'_>,
    turn_snapshot: &TurnRequestSnapshot,
    active_model: &str,
    state: &LlmRetryState,
    prep: &AttemptPrep,
    request: &uni::LLMRequest,
    step_count: usize,
    suppress_output: bool,
    has_tools: bool,
    runtime_tools: &Option<Arc<Vec<uni::ToolDefinition>>>,
    first_progress_timeout_secs: u64,
    loop_tracker: &mut Option<&mut LoopTracker>,
) -> AttemptDispatch {
    if state.use_streaming {
        run_streaming_dispatch(
            ctx,
            turn_snapshot,
            state,
            prep,
            request,
            step_count,
            suppress_output,
            has_tools,
            runtime_tools,
            first_progress_timeout_secs,
            loop_tracker,
        )
        .await
    } else if ctx.ctrl_c_state.is_cancel_requested() || ctx.ctrl_c_state.is_exit_requested() {
        AttemptDispatch::Finished(Box::new(Err(interrupted_provider_error(&turn_snapshot.provider_name))))
    } else {
        run_non_streaming_dispatch(ctx, turn_snapshot, active_model, prep, request).await
    }
}
