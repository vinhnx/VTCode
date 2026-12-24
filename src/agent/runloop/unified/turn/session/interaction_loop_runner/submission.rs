//! Submission phase of `run_interaction_loop_impl`: resolves the inline
//! action into a submitted input and prepares (or handles) it.

use super::*;

/// Outcome of processing one submitted input.
pub(super) enum SubmissionFlow {
    /// No turn started; loop again.
    ContinueLoop,
    Finished(InteractionOutcome),
}

pub(super) async fn process_submitted_input(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
    inline_action: InlineLoopAction,
) -> Result<SubmissionFlow> {
    let (mut submitted_input, process_slash_commands) =
        match resolve_inline_loop_action(ctx, state, inline_action).await? {
            InlineLoopActionResolution::ContinueLoop => return Ok(SubmissionFlow::ContinueLoop),
            InlineLoopActionResolution::Submit(input) => (input, true),
            InlineLoopActionResolution::SubmitPrompt(input) => (input, false),
            InlineLoopActionResolution::Outcome(outcome) => return Ok(SubmissionFlow::Finished(outcome)),
        };
    state.input_status_state.submission_open = true;
    ctx.handle.set_submission_phase(SubmissionPhase::Accepted);
    let mut input_owned = submitted_input.text.clone();

    if submitted_input.is_empty() {
        return Ok(SubmissionFlow::ContinueLoop);
    }

    let submission_progress = ctx
        .handle
        .begin_progress(vtcode_commons::ui_protocol::ProgressPhase::PreparingContext);
    tracing::debug!(target: "vtcode.response_latency", operation_id = submission_progress.operation().id(), "submission accepted");

    // Clear only an already-handled stop. An unhandled stop may have
    // arrived after this submission was accepted and belongs to this turn.
    ctx.ctrl_c_state.reset_handled_cancel();

    if let Err(err) = crate::agent::runloop::unified::turn::workspace::refresh_vt_config(
        &ctx.config.workspace,
        ctx.config,
        ctx.vt_cfg,
    )
    .await
    {
        tracing::warn!("Failed to refresh workspace configuration: {}", err);
        ctx.renderer
            .line(MessageStyle::Error, &format!("Failed to reload configuration: {err}"))?;
    }

    if let Some(cfg) = ctx.vt_cfg.as_ref()
        && let Err(err) =
            crate::agent::runloop::unified::turn::workspace::apply_workspace_config_to_registry(ctx.tool_registry, cfg)
    {
        tracing::warn!("Failed to apply workspace configuration to tools: {}", err);
    }
    sync_mcp_approval_policy_for_context(ctx);

    if let Some(mcp_manager) = ctx.async_mcp_manager {
        let mcp_status = mcp_manager.get_status().await;
        if mcp_status.is_error()
            && let Some(error_msg) = mcp_status.get_error_message()
        {
            ctx.renderer.line(MessageStyle::Error, &format!("MCP Error: {error_msg}"))?;
            ctx.renderer
                .line(MessageStyle::Info, "Use /mcp to check status or update your vtcode.toml configuration.")?;
        }
    }

    if let Some(next_placeholder) = ctx.follow_up_placeholder.take() {
        ctx.handle.set_placeholder(Some(next_placeholder.clone()));
        *ctx.default_placeholder = Some(next_placeholder);
    } else if state.input_status_state.is_blocked {
        state.input_status_state.is_blocked = false;
        ctx.handle.set_placeholder(ctx.default_placeholder.clone());
        ctx.handle.set_activity_state(vtcode_commons::ui_protocol::ActivityState::Idle);
    }

    if process_slash_commands {
        match slash_command_handler::handle_input_commands(input_owned.as_str(), ctx, state).await? {
            slash_command_handler::CommandProcessingResult::Outcome(outcome) => {
                return Ok(SubmissionFlow::Finished(outcome));
            }
            slash_command_handler::CommandProcessingResult::ContinueLoop => {
                // The command finished without starting a turn. A stop its
                // overlay or wait consumed has no owner; settle it so it
                // cannot cancel the next submission.
                ctx.ctrl_c_state.mark_cancel_handled();
                return Ok(SubmissionFlow::ContinueLoop);
            }
            slash_command_handler::CommandProcessingResult::UpdateInput(new_input) => {
                replace_submitted_input_text(&mut submitted_input, new_input);
                input_owned.clone_from(&submitted_input.text);
            }
            slash_command_handler::CommandProcessingResult::NotHandled => {}
        }
    }

    // Before the prompt hooks: a picker answer may be an API key, and hooks
    // hand the text to external commands.
    match handle_model_picker_input(ctx, state, &input_owned).await? {
        PickerFlow::ContinueLoop => return Ok(SubmissionFlow::ContinueLoop),
        PickerFlow::Finished(outcome) => return Ok(SubmissionFlow::Finished(outcome)),
        PickerFlow::Proceed => {}
    }

    if submitted_images_are_unsupported(
        &submitted_input,
        selected_model_supports_image_input(
            &ctx.config.provider,
            &ctx.config.model,
            ctx.provider_client.supports_vision(&ctx.config.model),
        ),
        &ctx.config.workspace,
    ) {
        ctx.renderer.line(
            MessageStyle::Warning,
            "The selected model does not support image input. Choose a vision-capable model or remove image attachments before submitting.",
        )?;
        ctx.handle.restore_input_draft(submitted_input);
        return Ok(SubmissionFlow::ContinueLoop);
    }

    let turn_id = SessionId::generate().into_inner();

    if let Some(hooks) = ctx.lifecycle_hooks.as_ref() {
        match hooks.run_user_prompt_submit(&turn_id, input_owned.as_str()).await {
            Ok(outcome) => {
                crate::agent::runloop::unified::turn::utils::render_hook_messages(ctx.renderer, &outcome.messages)?;
                crate::agent::runloop::unified::turn::utils::append_additional_context(
                    ctx.conversation_history,
                    outcome.additional_context,
                );
                if !outcome.allow_prompt {
                    ctx.handle.clear_input();
                    return Ok(SubmissionFlow::ContinueLoop);
                }
            }
            Err(err) => {
                ctx.renderer
                    .line(MessageStyle::Error, &format!("Failed to run prompt hooks: {err}"))?;
            }
        }
    }

    let recent_follow_up_hint = if is_follow_up_prompt_like(input_owned.as_str()) {
        extract_recent_follow_up_hint(ctx.conversation_history)
    } else {
        None
    };

    if let Some((tool_name, tool_args)) = recent_follow_up_hint {
        let mut direct_tool_ctx = tool_dispatch::DirectToolContext {
            interaction_ctx: ctx,
            input_status_state: state.input_status_state,
        };
        if let Some(outcome) = tool_dispatch::execute_direct_tool_call(
            input_owned.as_str(),
            &tool_name,
            tool_args,
            false,
            &mut direct_tool_ctx,
        )
        .await?
        {
            return Ok(SubmissionFlow::Finished(outcome));
        }
    }

    {
        let mut direct_tool_ctx = tool_dispatch::DirectToolContext {
            interaction_ctx: ctx,
            input_status_state: state.input_status_state,
        };

        if let Some(outcome) =
            tool_dispatch::handle_direct_tool_execution(input_owned.as_str(), &mut direct_tool_ctx).await?
        {
            return Ok(SubmissionFlow::Finished(outcome));
        }
    }

    if let Some(outcome) = memory_prompt::handle_memory_prompt(input_owned.as_str(), ctx, state).await? {
        return Ok(SubmissionFlow::Finished(outcome));
    }

    let follow_up_action = ctx.session_stats.register_follow_up_prompt(input_owned.as_str());
    if follow_up_action.should_force_autonomous_response() {
        if follow_up_action.is_stalled_recovery() {
            let stall_reason = follow_up_action
                .stall_reason()
                .unwrap_or("Previous turn stalled without a detailed reason.")
                .to_string();
            let fallback_hint = extract_recent_follow_up_hint(ctx.conversation_history);
            // A stall with the verification gate still pending is not a
            // generic stuck turn: concluding would abandon unverified work
            // the user asked to continue. Resume verifier-first with the
            // configured-or-detected project command instead of the
            // generic conclude-oriented directive. Check both the live
            // snapshot and the stall reason text: the snapshot can be
            // lost across compaction/model-switch while the blocked
            // reason still names the pending gate — fail closed toward
            // verifier-first recovery rather than conclusion. Match the
            // existing helper convention (lowercase `contains` in
            // `tracker_auto_continue_is_recoverable_block`): stall reasons
            // may be compound/enriched with varying case.
            let verification_stalled = ctx.session_stats.verification_snapshot().0
                || stall_reason.to_ascii_lowercase().contains("verification is still pending");
            if verification_stalled {
                let verifier =
                    crate::agent::runloop::unified::turn::tool_outcomes::helpers::resolve_harness_verifier_command(
                        ctx.vt_cfg.as_ref(),
                        ctx.config.workspace.as_path(),
                        ctx.conversation_history,
                    );
                ctx.conversation_history
                    .push(uni::Message::system(stalled_verification_resume_directive(verifier.as_deref())));
            } else {
                ctx.conversation_history
                    .push(uni::Message::system(repeated_follow_up_directive(true)));
            }
            if let Some((tool, args)) = fallback_hint.as_ref() {
                let args_preview = fallback_args_preview(args);
                ctx.conversation_history.push(uni::Message::system(format!(
                    "Recovered fallback hint from recent tool error: call tool '{tool}' with args {args_preview} as the first adjusted strategy."
                )));
            }
            ctx.session_stats.suppress_next_follow_up_prompt();
            ctx.conversation_history
                .push(uni::Message::system(stalled_follow_up_recovery_prompt(&stall_reason, fallback_hint.is_some())));
            ctx.renderer.line(
                MessageStyle::Info,
                if verification_stalled {
                    "Repeated follow-up after verification stall detected; resuming verifier-first recovery."
                } else {
                    "Repeated follow-up after stalled turn detected; enforcing autonomous recovery and conclusion."
                },
            )?;
        } else {
            ctx.conversation_history
                .push(uni::Message::system(repeated_follow_up_directive(false)));
            ctx.renderer
                .line(MessageStyle::Info, "Repeated follow-up detected; forcing a concrete status/conclusion.")?;
        }
    }
    submitted_input.text = input_owned;
    let input = submitted_input.text.as_str();

    let refined_content = build_user_message_content(ctx, &submitted_input).await;

    display_user_message(ctx.renderer, input)?;

    let user_message = match refined_content {
        uni::MessageContent::Text(text) => uni::Message::user(text),
        uni::MessageContent::Parts(parts) => uni::Message::user_with_parts(parts),
    };
    // Tag the submitted prompt so archives can distinguish it from
    // harness-injected `User`-role steering during reverse history.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let tokens = user_message.estimate_tokens();
    let user_message =
        user_message.with_metadata(vtcode_commons::message_metadata::MessageMetadata::user_input(now, tokens));

    let prompt_message_index = ctx.conversation_history.len();
    ctx.conversation_history.push(user_message);
    submission_progress.transfer();
    Ok(SubmissionFlow::Finished(InteractionOutcome::Continue {
        input: input.to_string(),
        prompt_message_index: Some(prompt_message_index),
        turn_id,
    }))
}

/// Outcome of handling one input through the model picker, if open.
pub(super) enum PickerFlow {
    ContinueLoop,
    Finished(InteractionOutcome),
    Proceed,
}

pub(super) async fn handle_model_picker_input(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
    input_owned: &str,
) -> Result<PickerFlow> {
    if let Some(picker) = state.model_picker_state.as_mut() {
        let progress = picker.handle_input(ctx.renderer, input_owned).await?;
        match progress {
            ModelPickerProgress::InProgress => return Ok(PickerFlow::ContinueLoop),
            ModelPickerProgress::NeedsRefresh => {
                picker.refresh_dynamic_models(ctx.renderer).await?;
                return Ok(PickerFlow::ContinueLoop);
            }
            ModelPickerProgress::Cancelled => {
                *state.model_picker_state = None;
                finish_planning_model_selection(ctx, false).await?;
                return Ok(PickerFlow::ContinueLoop);
            }
            ModelPickerProgress::ExternalPreset(preset) => {
                let Some(picker_state) = state.model_picker_state.take() else {
                    tracing::warn!("Model picker selected an external agent but state was missing");
                    return Ok(PickerFlow::ContinueLoop);
                };
                if let Err(err) = picker_state.persist_external_preset(preset).await {
                    ctx.renderer
                        .line(MessageStyle::Error, &format!("Could not save the external agent selection: {err}"))?;
                }
                finish_planning_model_selection(ctx, false).await?;
                return Ok(PickerFlow::ContinueLoop);
            }
            ModelPickerProgress::Completed(selection) => {
                let Some(picker_state) = state.model_picker_state.take() else {
                    tracing::warn!("Model picker completed but state was missing; skipping completion flow");
                    return Ok(PickerFlow::ContinueLoop);
                };
                let env_key_for_recovery = Some(selection.env_key.clone());
                let harness_snapshot = ctx.tool_registry.harness_context_snapshot();
                if let Err(err) = finalize_model_selection(
                    ctx.renderer,
                    &picker_state,
                    selection,
                    ctx.config,
                    ctx.vt_cfg,
                    ctx.provider_client,
                    ctx.session_bootstrap,
                    ctx.handle,
                    ctx.header_context,
                    ctx.full_auto,
                    ModelSwitchCompactionTargets {
                        history: ctx.conversation_history,
                        session_stats: ctx.session_stats,
                        context_manager: ctx.context_manager,
                        session_id: &harness_snapshot.session_id,
                        thread_id: ctx.thread_id,
                        lifecycle_hooks: ctx.lifecycle_hooks.as_ref(),
                        harness_emitter: ctx.harness_emitter,
                    },
                )
                .await
                {
                    ctx.renderer
                        .line(MessageStyle::Error, &format!("Failed to apply model selection: {err}"))?;
                    if let Some(env_key) = &env_key_for_recovery
                        && !env_key.is_empty()
                    {
                        ctx.renderer.line(
                            MessageStyle::Info,
                                    &format!(
                                        "Recovery: set {} in your shell environment, or run `/secret add {}` in a session to store it securely.",
                                        env_key,
                                        ctx.config.provider,
                                    ),
                        )?;
                    }
                }
                if let Some(outcome) = finish_planning_model_selection(ctx, false).await? {
                    return Ok(PickerFlow::Finished(outcome));
                }
                return Ok(PickerFlow::ContinueLoop);
            }
        }
    }
    Ok(PickerFlow::Proceed)
}
