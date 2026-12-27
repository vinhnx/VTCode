//! Execution stages of `execute_llm_request_with_options_impl`: request
//! assembly, retry-loop admission, provider dispatch, and finalization. The
//! orchestrator in `mod.rs` owns the retry loop skeleton and its break rules.

use super::metrics::emit_llm_retry_metrics;
use super::snapshot::TurnRequestSnapshot;
use super::*;
use vtcode_core::core::agent::runtime::RuntimeControl;
use vtcode_core::retry::{MAX_RETRY_AFTER_WAIT, provider_retry_after};

/// A fully assembled provider request plus its per-turn snapshot context.
pub(super) struct AssembledLlmRequest {
    pub(super) turn_snapshot: TurnRequestSnapshot,
    pub(super) active_model: String,
    pub(super) suppress_output: bool,
    pub(super) first_progress_timeout_secs: u64,
    pub(super) supports_non_streaming: bool,
    pub(super) use_streaming: bool,
    pub(super) request: uni::LLMRequest,
    pub(super) has_tools: bool,
    pub(super) runtime_tools: Option<Arc<Vec<uni::ToolDefinition>>>,
    pub(super) continuation_messages: Arc<Vec<uni::Message>>,
}

/// Mutable retry-loop state carried across attempts.
pub(super) struct LlmRetryState {
    pub(super) max_retries: usize,
    pub(super) action_suggestion: String,
    pub(super) use_streaming: bool,
    pub(super) llm_result: Result<(uni::LLMResponse, bool)>,
    pub(super) attempts_made: usize,
    pub(super) provider_dispatches: usize,
    pub(super) stream_fallback_used: bool,
    pub(super) compacted_tool_retry_used: bool,
    pub(super) dropped_previous_response_id_for_retry: bool,
    pub(super) tool_history_repair_attempted: bool,
    pub(super) last_error_retryable: Option<bool>,
    pub(super) last_error_preview: Option<String>,
    pub(super) last_error_category: Option<vtcode_commons::ErrorCategory>,
    /// Wait the provider asked for in the last error (`Retry-After`).
    pub(super) last_retry_after: Option<Duration>,
    pub(super) attempt: usize,
    pub(super) recovery_dispatches: usize,
    #[cfg(debug_assertions)]
    pub(super) request_timer: Instant,
}

impl LlmRetryState {
    pub(super) fn new(ctx: &TurnProcessingContext<'_>, use_streaming: bool) -> Self {
        let max_retries = llm_retry_attempts(ctx.vt_cfg.map(|cfg| cfg.agent.max_task_retries));
        let max_retries = if ctx.is_planning_active() && ctx.plan_session.recovery.research_closed {
            let available = vtcode_core::exec::events::planning::PlanningRecoverySnapshot::MAX_REQUESTS
                .saturating_sub(ctx.plan_session.recovery.requests_used)
                .saturating_add(1); // The outer admission already reserved this dispatch.
            max_retries.min(usize::from(available))
        } else {
            max_retries
        };
        Self {
            max_retries,
            action_suggestion: extract_action_from_messages(ctx.working_history),
            use_streaming,
            llm_result: Err(anyhow::anyhow!("LLM request failed to execute")),
            attempts_made: 0,
            provider_dispatches: 0,
            stream_fallback_used: false,
            compacted_tool_retry_used: false,
            dropped_previous_response_id_for_retry: false,
            tool_history_repair_attempted: false,
            last_error_retryable: None,
            last_error_preview: None,
            last_error_category: None,
            last_retry_after: None,
            attempt: 0,
            recovery_dispatches: 0,
            #[cfg(debug_assertions)]
            request_timer: Instant::now(),
        }
    }
}

/// Outcome of the retry-loop head (planning admission + backoff).
pub(super) enum LoopHeadFlow {
    Proceed,
    /// Terminal error already recorded in `state.llm_result`; break the loop.
    Break,
}

/// Per-attempt preparation handed to dispatch and outcome handling.
pub(super) struct AttemptPrep {
    pub(super) spinner: PlaceholderSpinner,
    pub(super) attempt_started_at: Instant,
    pub(super) has_post_tool_context: bool,
    pub(super) preserve_structured_post_tool_context: bool,
}

/// Outcome of applying one attempt's result.
pub(super) enum AttemptContinuation {
    /// Loop again (the stage already advanced `state.attempt` when the
    /// original branch did; same-attempt retries leave it unchanged).
    Retry,
    /// Terminal state recorded; break the loop.
    Break,
}

#[allow(
    clippy::too_many_arguments,
    reason = "assembly mirrors the request executor entry point"
)]
#[allow(unused_mut, reason = "request is repaired under cfg(test) only")]
pub(super) async fn assemble_llm_request(
    ctx: &mut TurnProcessingContext<'_>,
    step_count: usize,
    active_model: &str,
    max_tokens_opt: Option<u32>,
    tool_free_recovery: bool,
    parallel_cfg_opt: Option<Box<ParallelToolConfig>>,
    suppress_output: bool,
    #[cfg(test)] request_messages_override: Option<Arc<Vec<uni::Message>>>,
) -> Result<AssembledLlmRequest> {
    let suppress_output = suppress_output || ctx.tool_registry.completion_verification_pending();
    let turn_snapshot = capture_turn_request_snapshot(ctx, active_model, tool_free_recovery);
    let active_model = turn_snapshot.active_model.clone();
    let supports_non_streaming = ctx.provider_client.supports_non_streaming(&active_model);
    let first_progress_timeout_secs = llm_first_progress_timeout_secs(
        turn_snapshot.turn_timeout_secs,
        turn_snapshot.planning_active,
        supports_non_streaming,
        &turn_snapshot.provider_name,
    );

    ctx.renderer
        .set_reasoning_visible(resolve_reasoning_visibility(ctx.vt_cfg, turn_snapshot.capabilities.reasoning));
    let mut use_streaming = turn_snapshot.capabilities.streaming;
    ctx.handle
        .set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::PreparingContext);
    let assembly_started_at = Instant::now();
    let initial_request = build_turn_request(
        ctx,
        step_count,
        &active_model,
        &turn_snapshot,
        max_tokens_opt,
        parallel_cfg_opt,
        use_streaming,
    )
    .await?;
    tracing::debug!(target: "vtcode.response_latency", operation_id = ctx.handle.current_progress_operation().map(|op| op.id()),
        request_assembly_ms = assembly_started_at.elapsed().as_secs_f64() * 1000.0, step = step_count, "request assembled");
    let mut request = initial_request.request;
    // Exercise defensive repair of an already assembled request in tests.
    #[cfg(test)]
    if let Some(messages) = request_messages_override {
        request.messages = messages;
    }
    let has_tools = initial_request.has_tools;
    let runtime_tools = initial_request.runtime_tools;
    let continuation_messages = initial_request.continuation_messages;
    if let Err(err) = ctx.provider_client.as_ref().validate_request(&request) {
        return Err(anyhow::Error::new(err));
    }
    Ok(AssembledLlmRequest {
        turn_snapshot,
        active_model,
        suppress_output,
        first_progress_timeout_secs,
        supports_non_streaming,
        use_streaming,
        request,
        has_tools,
        runtime_tools,
        continuation_messages,
    })
}

pub(super) async fn admit_attempt(
    ctx: &mut TurnProcessingContext<'_>,
    turn_snapshot: &TurnRequestSnapshot,
    active_model: &str,
    state: &mut LlmRetryState,
    step_count: usize,
) -> Result<LoopHeadFlow> {
    if matches!(ctx.runtime_steering.poll_retry_control().await, RuntimeControl::StopRequested) {
        state.llm_result = Err(interrupted_provider_error(&turn_snapshot.provider_name));
        return Ok(LoopHeadFlow::Break);
    }
    if ctx.is_planning_active() && ctx.plan_session.recovery.research_closed {
        if state.recovery_dispatches > 0 {
            if ctx.plan_session.recovery.outcome == vtcode_core::exec::events::planning::PlanningOutcome::Researching
                || !crate::agent::runloop::unified::planning_workflow::recovery_state::admit_request(
                    &mut ctx.plan_session.recovery,
                )
            {
                state.llm_result = Err(anyhow::anyhow!("planning recovery allowance exhausted; awaiting input"));
                return Ok(LoopHeadFlow::Break);
            }
            ctx.persist_planning_recovery().await?;
        }
        state.recovery_dispatches += 1;
    }
    state.attempts_made = state.attempt + 1;
    if state.attempt > 0 {
        ctx.renderer
            .diagnostic(&retry::provider_retry_diagnostic(retry::ProviderRetryReport {
                turn_id: &ctx.harness_state.turn_id.0,
                step_count,
                provider: &turn_snapshot.provider_name,
                model: active_model,
                attempt: state.attempt + 1,
                provider_dispatches: state.provider_dispatches,
                max_attempts: state.max_retries,
                category: state.last_error_category.as_ref().map(|category| category.user_label()),
                reason: state.last_error_preview.as_deref(),
                outcome: retry::ProviderRetryOutcome::Retrying,
            }))?;
        ctx.handle
            .set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::Retrying);
        use crate::agent::runloop::unified::turn::turn_helpers::calculate_backoff;
        // Use category-aware backoff: rate limits get longer base delays,
        // timeouts get moderate delays, network errors use standard exponential.
        let (base_ms, max_ms) = match state.last_error_category {
            Some(vtcode_commons::ErrorCategory::RateLimit) => (1000, 30_000),
            Some(vtcode_commons::ErrorCategory::Timeout) => (1000, 15_000),
            _ => (500, 10_000),
        };
        // A provider hint is a floor: retrying sooner is certain to fail.
        let delay =
            calculate_backoff(state.attempt - 1, base_ms, max_ms).max(state.last_retry_after.unwrap_or_default());
        let delay_secs = delay.as_secs_f64();
        let reason_hint = state
            .last_error_category
            .as_ref()
            .map(|cat| cat.user_label())
            .unwrap_or("unknown error");
        tracing::debug!(
            category = reason_hint,
            delay_secs,
            attempt = state.attempt + 1,
            state.max_retries,
            "LLM request failed; retrying after backoff"
        );
        let cancel_notifier = wait_for_stop(ctx.ctrl_c_state, ctx.ctrl_c_notify);
        tokio::pin!(cancel_notifier);
        let backoff_sleep = tokio::time::sleep(delay);
        tokio::pin!(backoff_sleep);
        loop {
            tokio::select! {
                biased;
                _ = &mut backoff_sleep => break,
                _ = &mut cancel_notifier => {
                    state.llm_result = Err(interrupted_provider_error(&turn_snapshot.provider_name));
                    return Ok(LoopHeadFlow::Break);
                }
                control = ctx.runtime_steering.wait_for_retry_control() => {
                    if matches!(control, RuntimeControl::StopRequested) {
                        state.llm_result = Err(interrupted_provider_error(&turn_snapshot.provider_name));
                        return Ok(LoopHeadFlow::Break);
                    }
                }
            }
        }
    }
    Ok(LoopHeadFlow::Proceed)
}

#[allow(
    clippy::too_many_arguments,
    reason = "attempt preparation joins context, snapshot, request, and retry state"
)]
pub(super) async fn prepare_attempt(
    ctx: &mut TurnProcessingContext<'_>,
    turn_snapshot: &TurnRequestSnapshot,
    state: &mut LlmRetryState,
    request: &mut uni::LLMRequest,
    has_tools: bool,
    step_count: usize,
) -> AttemptPrep {
    let spinner_msg = if state.attempt > 0 {
        let action = state.action_suggestion.clone();
        if action.is_empty() {
            format!("Retrying request (attempt {}/{})", state.attempt + 1, state.max_retries)
        } else {
            format!("{} (Retry {}/{})", action, state.attempt + 1, state.max_retries)
        }
    } else {
        state.action_suggestion.clone()
    };

    let _spinner = PlaceholderSpinner::new(
        ctx.handle,
        ctx.input_status_state.left.clone(),
        ctx.input_status_state.right.clone(),
        spinner_msg,
    );
    if has_tools {
        _spinner.set_defer_restore(true);
    }
    task::yield_now().await;
    let attempt_started_at = Instant::now();
    ctx.handle
        .set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::WaitingForModel);
    tracing::debug!(target: "vtcode.response_latency", operation_id = ctx.handle.current_progress_operation().map(|op| op.id()),
        step = step_count, attempt = state.attempt + 1, "provider dispatched");

    #[cfg(debug_assertions)]
    {
        state.request_timer = Instant::now();
        let tool_count = request.tools.as_ref().map_or(0, |tools| tools.len());
        debug!(
            target = "vtcode::agent::llm",
            model = %request.model,
            streaming = state.use_streaming,
            step = step_count,
            messages = request.messages.len(),
            tools = tool_count,
            attempt = state.attempt + 1,
            "Dispatching provider request"
        );
    }

    request.stream = state.use_streaming;
    let has_post_tool_context = has_recent_tool_responses(&request.messages);
    let preserve_structured_post_tool_context =
        supports_responses_chaining(&turn_snapshot.provider_name, turn_snapshot.capabilities.responses_compaction);

    // DeepSeek: preemptively disable thinking for post-tool follow-ups.
    // Thinking mode + tool messages causes API errors because DeepSeek
    // expects `reasoning_content` in all assistant messages when thinking
    // is enabled, but serialized tool results don't include it.
    if has_post_tool_context
        && turn_snapshot.provider_name == "DeepSeek"
        && request.reasoning_effort.is_some_and(|e| e != ReasoningEffortLevel::None)
    {
        request.reasoning_effort = Some(ReasoningEffortLevel::None);
    }

    ctx.harness_state.reset_streamed_response_event_emitted();
    state.provider_dispatches = state.provider_dispatches.saturating_add(1);
    AttemptPrep {
        spinner: _spinner,
        attempt_started_at,
        has_post_tool_context,
        preserve_structured_post_tool_context,
    }
}

pub(super) fn record_attempt_outcome(
    ctx: &mut TurnProcessingContext<'_>,
    active_model: &str,
    state: &LlmRetryState,
    step_result: &Result<(uni::LLMResponse, bool)>,
    attempt_started_at: Instant,
    step_count: usize,
) {
    let attempt_elapsed = attempt_started_at.elapsed();
    if !state.use_streaming
        && let Ok((response, _)) = &step_result
    {
        let operation = ctx.handle.current_progress_operation();
        let mut latency = streaming::ResponseLatency::new(operation, attempt_started_at, step_count, state.attempt + 1);
        latency.observe(&StreamProgressEvent::ProviderActivity);
        // Non-streaming text is rendered later by response handling.
        if response.content.as_deref().is_some_and(|content| !content.trim().is_empty()) {
            ctx.handle
                .set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::ReceivingResponse);
        }
    }
    match &step_result {
        Ok((response, _)) => {
            ctx.telemetry
                .record_llm_request(active_model, attempt_elapsed, response.usage.as_ref());
        }
        Err(_) => {
            ctx.telemetry.record_llm_request(active_model, attempt_elapsed, None);
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "outcome application joins context, snapshot, request, state, and preparation"
)]
pub(super) async fn apply_attempt_outcome(
    ctx: &mut TurnProcessingContext<'_>,
    turn_snapshot: &TurnRequestSnapshot,
    active_model: &str,
    state: &mut LlmRetryState,
    prep: &AttemptPrep,
    request: &mut uni::LLMRequest,
    continuation_messages: &Arc<Vec<uni::Message>>,
    supports_non_streaming: bool,
    step_result: Result<(uni::LLMResponse, bool)>,
) -> Result<AttemptContinuation> {
    match step_result {
        Ok((response, response_streamed)) => {
            update_previous_response_chain_after_success_shared(
                ctx.session_stats,
                &turn_snapshot.provider_name,
                turn_snapshot.capabilities.responses_compaction,
                active_model,
                response.request_id.as_deref(),
                Arc::clone(continuation_messages),
            );
            state.llm_result = Ok((response, response_streamed));
            prep.spinner.finish();
            Ok(AttemptContinuation::Break)
        }
        Err(err) => {
            let msg = err.to_string();
            let category = classify_llm_error(&err);
            let is_misconfiguration = vtcode_commons::detect_misconfiguration_in_anyhow(&err).is_some();
            let is_retryable = category.is_retryable() && !is_misconfiguration;
            state.last_error_retryable = Some(is_retryable);
            state.last_error_preview = Some(compact_error_message(&msg, 180));
            state.last_error_category = Some(category);
            state.last_retry_after = provider_retry_after(&err);

            tracing::warn!(
                target: "vtcode.llm.retry",
                error = %msg,
                category = %category.user_label(),
                retryable = is_retryable,
                attempt = state.attempt + 1,
                state.max_retries,
                "LLM request attempt failed"
            );

            if request.previous_response_id.is_some()
                && !state.dropped_previous_response_id_for_retry
                && is_previous_response_chain_error(&msg)
            {
                request.previous_response_id = None;
                state.dropped_previous_response_id_for_retry = true;
                state.last_error_retryable = Some(true);
                state.last_error_category = None;
                state.last_retry_after = None;
                ctx.session_stats
                    .clear_previous_response_chain_for(&turn_snapshot.provider_name, &request.model);
                // Retry immediately on the same logical state.attempt. A stale
                // continuation chain is bookkeeping drift, not a provider
                // availability failure that should consume retry budget.
                crate::agent::runloop::unified::turn::turn_helpers::display_status(
                    ctx.renderer,
                    "Previous response chain expired; retrying with a fresh provider chain.",
                )?;
                prep.spinner.finish();
                return Ok(AttemptContinuation::Retry);
            }

            if !crate::agent::runloop::unified::turn::turn_helpers::should_continue_operation(ctx.ctrl_c_state) {
                state.llm_result = Err(err);
                prep.spinner.finish();
                return Ok(AttemptContinuation::Break);
            }

            if is_unmatched_tool_result_error(&msg) {
                if state.tool_history_repair_attempted {
                    tracing::warn!(
                        target: "vtcode.llm.retry",
                        "tool-history repair retry failed; refusing repeated unmatched-tool-result requests"
                    );
                    state.llm_result = Err(err);
                    prep.spinner.finish();
                    return Ok(AttemptContinuation::Break);
                }

                state.tool_history_repair_attempted = true;
                let normalized = ctx.context_manager.normalize_history_for_request(request.messages.as_slice());
                if normalized.as_ref() == request.messages.as_slice() {
                    tracing::warn!(
                        target: "vtcode.llm.retry",
                        "unmatched-tool-result request was already normalized; failing closed"
                    );
                    state.llm_result = Err(err);
                    prep.spinner.finish();
                    return Ok(AttemptContinuation::Break);
                }

                ctx.tool_registry
                    .reconcile_source_projection_change(&request.messages, normalized.as_ref());
                request.messages = Arc::new(normalized.into_owned());
                tracing::warn!(
                    target: "vtcode.llm.retry",
                    "repaired provider-facing tool history; retrying unmatched-tool-result request once"
                );
                prep.spinner.finish();
                return Ok(AttemptContinuation::Retry);
            }

            // Fail-fast for permanent errors: don't waste retry budget
            // on authentication failures, resource exhaustion, or policy violations.
            if category.is_permanent() {
                tracing::info!(
                    target: "vtcode.llm.retry",
                    category = %category.user_label(),
                    "Permanent error detected; skipping remaining retries"
                );
                state.llm_result = Err(err);
                prep.spinner.finish();
                return Ok(AttemptContinuation::Break);
            }

            if let Some(wait) = state.last_retry_after.filter(|wait| *wait > MAX_RETRY_AFTER_WAIT) {
                state.last_error_retryable = Some(false);
                crate::agent::runloop::unified::turn::turn_helpers::display_status(
                    ctx.renderer,
                    &format!(
                        "{} asked for a {}s wait before the next request, so VT Code did not retry.",
                        turn_snapshot.provider_name,
                        wait.as_secs()
                    ),
                )?;
                state.llm_result = Err(err);
                prep.spinner.finish();
                return Ok(AttemptContinuation::Break);
            }

            if is_retryable && state.attempt < state.max_retries - 1 {
                if state.use_streaming && supports_non_streaming && is_stream_timeout_error(&msg) {
                    switch_to_non_streaming_retry_mode(&mut state.use_streaming, &mut state.stream_fallback_used);
                    // One user-visible notice per timeout: the billing
                    // diagnostic for remote providers (it carries the
                    // cost warning), a plain status line for local ones
                    // where no advisory exists.
                    if let Some(advisory) =
                        ctx.session_stats.stream_timeout_billing_advisory(&turn_snapshot.provider_name)
                    {
                        tracing::warn!("{advisory}");
                        ctx.renderer.diagnostic(&vtcode_commons::diagnostics::Diagnostic {
                            severity: vtcode_commons::diagnostics::DiagnosticSeverity::Warning,
                            code: "provider.stream_billing_advisory".into(),
                            summary: "The provider may bill the timed-out stream. Retrying may add cost.".into(),
                            agent_details: advisory,
                            correlation_id: format!(
                                "provider-billing:{}:{}",
                                ctx.harness_state.turn_id.0, turn_snapshot.provider_name
                            ),
                            actions: Vec::new(),
                        })?;
                    } else {
                        crate::agent::runloop::unified::turn::turn_helpers::display_status(
                            ctx.renderer,
                            "Streaming timed out; retrying with non-streaming for this provider.",
                        )?;
                    }
                }
                prep.spinner.finish();
                state.attempt += 1;
                return Ok(AttemptContinuation::Retry);
            }

            // Universal post-tool recovery: when a provider fails after
            // receiving tool results, prefer non-streaming when supported,
            // otherwise keep streaming and compact the tool messages.
            if !is_misconfiguration && prep.has_post_tool_context && state.attempt < state.max_retries - 1 {
                match next_post_tool_retry_action(
                    state.use_streaming,
                    supports_non_streaming,
                    state.compacted_tool_retry_used,
                    prep.preserve_structured_post_tool_context,
                ) {
                    Some(PostToolRetryAction::SwitchToNonStreaming) => {
                        switch_to_non_streaming_retry_mode(&mut state.use_streaming, &mut state.stream_fallback_used);
                        tracing::debug!(
                            provider = %turn_snapshot.provider_name,
                            "post-tool follow-up failed; retrying with non-streaming.",
                        );
                        prep.spinner.finish();
                        state.attempt += 1;
                        return Ok(AttemptContinuation::Retry);
                    }
                    Some(PostToolRetryAction::CompactToolContext) => {
                        let status_msg = if state.use_streaming {
                            format!(
                                "{} post-tool follow-up failed; retrying with compacted tool context.",
                                turn_snapshot.provider_name
                            )
                        } else {
                            format!(
                                "{} follow-up still failed; retrying with compacted tool context.",
                                turn_snapshot.provider_name
                            )
                        };
                        let compacted = compact_tool_messages_for_retry(&request.messages);
                        ctx.tool_registry
                            .reconcile_source_projection_change(&request.messages, &compacted);
                        request.messages = Arc::new(compacted);
                        // Strip reasoning_effort on retry — DeepSeek's
                        // `thinking` parameter causes ExecutionError on
                        // post-tool follow-ups where tool messages are
                        // already in context. Reasoning isn't needed for
                        // a synthesis retry. Use Some(None) instead of None
                        // to explicitly disable thinking mode via the
                        // `thinking: {"type": "disabled"}` payload field.
                        request.reasoning_effort = Some(ReasoningEffortLevel::None);
                        state.compacted_tool_retry_used = true;
                        tracing::debug!(provider = %turn_snapshot.provider_name, "{status_msg}",);
                        prep.spinner.finish();
                        state.attempt += 1;
                        return Ok(AttemptContinuation::Retry);
                    }
                    None => {}
                }
            }

            state.llm_result = Err(err);
            prep.spinner.finish();
            Ok(AttemptContinuation::Break)
        }
    }
}

pub(super) fn finalize_llm_request(
    ctx: &mut TurnProcessingContext<'_>,
    turn_snapshot: &TurnRequestSnapshot,
    active_model: &str,
    state: &mut LlmRetryState,
    step_count: usize,
) -> Result<(uni::LLMResponse, bool)> {
    #[cfg(debug_assertions)]
    {
        debug!(
            target = "vtcode::agent::llm",
            model = %active_model,
            streaming = state.use_streaming,
            step = step_count,
            elapsed_ms = state.request_timer.elapsed().as_millis(),
            succeeded = state.llm_result.is_ok(),
            "Provider request finished"
        );
    }

    if state.attempts_made == 0 {
        state.attempts_made = 1;
    }
    if state.last_error_preview.is_none()
        && let Err(err) = &state.llm_result
    {
        state.last_error_preview = Some(compact_error_message(&err.to_string(), 180));
    }
    if state.attempts_made > 1 || state.provider_dispatches > 1 {
        ctx.renderer
            .diagnostic(&retry::provider_retry_diagnostic(retry::ProviderRetryReport {
                turn_id: &ctx.harness_state.turn_id.0,
                step_count,
                provider: &turn_snapshot.provider_name,
                model: active_model,
                attempt: state.attempts_made,
                provider_dispatches: state.provider_dispatches,
                max_attempts: state.max_retries,
                category: state.last_error_category.as_ref().map(|category| category.user_label()),
                reason: state.last_error_preview.as_deref(),
                outcome: if state.llm_result.is_ok() {
                    retry::ProviderRetryOutcome::Succeeded
                } else {
                    retry::ProviderRetryOutcome::Stopped
                },
            }))?;
    }
    emit_llm_retry_metrics(
        ctx,
        step_count,
        active_model,
        turn_snapshot.planning_active,
        state.attempts_made,
        state.provider_dispatches,
        state.max_retries,
        state.llm_result.is_ok(),
        state.stream_fallback_used,
        state.last_error_retryable,
        state.last_error_preview.as_deref(),
    );

    let llm_result = std::mem::replace(&mut state.llm_result, Err(anyhow::anyhow!("LLM request failed to execute")));
    let (response, response_streamed) = match llm_result {
        Ok(result) => result,
        Err(error) => {
            return Err(error);
        }
    };
    if let Some(usage) = response.usage.as_ref() {
        metrics::emit_prompt_cache_metrics(
            ctx,
            step_count,
            ctx.provider_client.name(),
            &response.model,
            active_model,
            usage,
            state.request_timer.elapsed().as_millis(),
        );
    }
    Ok((response, response_streamed))
}
