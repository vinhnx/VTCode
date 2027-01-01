//! Submission phase of `run_interaction_loop_impl`: resolves the inline
//! action into a submitted input and prepares (or handles) it.

use super::*;
use crate::agent::runloop::unified::turn::utils::{append_additional_context, render_hook_messages};

/// Run one submission. `None` means that it started no turn.
pub(super) async fn process_submitted_input(
    s: &mut Session<'_>,
    mut submitted_input: SubmittedInput,
    process_slash_commands: bool,
) -> Result<Option<InteractionOutcome>> {
    s.input_status_state.submission_open = true;
    s.handle.set_submission_phase(SubmissionPhase::Accepted);
    let mut input_owned = submitted_input.text.clone();

    if submitted_input.is_empty() {
        return Ok(None);
    }

    let submission_progress = s
        .handle
        .begin_progress(vtcode_commons::ui_protocol::ProgressPhase::PreparingContext);
    tracing::debug!(target: "vtcode.response_latency", operation_id = submission_progress.operation().id(), "submission accepted");

    // Clear only an already-handled stop. An unhandled stop may have
    // arrived after this submission was accepted and belongs to this turn.
    s.ctrl_c_state.reset_handled_cancel();

    if let Err(err) =
        crate::agent::runloop::unified::turn::workspace::refresh_vt_config(&s.config.workspace, s.config, s.vt_cfg)
            .await
    {
        tracing::warn!("Failed to refresh workspace configuration: {}", err);
        s.renderer
            .line(MessageStyle::Error, &format!("Failed to reload configuration: {err}"))?;
    }

    if let Some(cfg) = s.vt_cfg.as_ref()
        && let Err(err) =
            crate::agent::runloop::unified::turn::workspace::apply_workspace_config_to_registry(&s.tool_registry, cfg)
    {
        tracing::warn!("Failed to apply workspace configuration to tools: {}", err);
    }
    sync_mcp_approval_prompts(s);

    if let Some(mcp_manager) = &s.async_mcp_manager {
        let mcp_status = mcp_manager.get_status().await;
        if mcp_status.is_error()
            && let Some(error_msg) = mcp_status.get_error_message()
        {
            s.renderer.line(MessageStyle::Error, &format!("MCP Error: {error_msg}"))?;
            s.renderer
                .line(MessageStyle::Info, "Use /mcp to check status or update your vtcode.toml configuration.")?;
        }
    }

    if let Some(next_placeholder) = s.follow_up_placeholder.take() {
        s.handle.set_placeholder(Some(next_placeholder.clone()));
        s.default_placeholder = Some(next_placeholder);
    } else if s.input_status_state.is_blocked {
        s.input_status_state.is_blocked = false;
        s.handle.set_placeholder(s.default_placeholder.clone());
        s.handle.set_activity_state(vtcode_commons::ui_protocol::ActivityState::Idle);
    }

    if process_slash_commands {
        match slash_command_handler::handle_input_commands(input_owned.as_str(), s).await? {
            slash_command_handler::CommandProcessingResult::Outcome(outcome) => {
                return Ok(Some(outcome));
            }
            slash_command_handler::CommandProcessingResult::ContinueLoop => {
                // The command finished without starting a turn. A stop its
                // overlay or wait consumed has no owner; settle it so it
                // cannot cancel the next submission.
                s.ctrl_c_state.mark_cancel_handled();
                return Ok(None);
            }
            slash_command_handler::CommandProcessingResult::UpdateInput(new_input) => {
                submitted_input.text = new_input;
                input_owned.clone_from(&submitted_input.text);
            }
            slash_command_handler::CommandProcessingResult::NotHandled => {}
        }
    }

    // Before the prompt hooks: a picker answer may be an API key, and hooks
    // hand the text to external commands.
    if let Some(picker) = s.model_picker_state.as_mut() {
        let progress = picker.handle_input(&mut s.renderer, &input_owned).await?;
        advance_model_picker(s, progress).await?;
        return finish_planning_model_selection(s).await;
    }

    if submitted_images_are_unsupported(
        &submitted_input,
        selected_model_supports_image_input(
            &s.config.provider,
            &s.config.model,
            s.provider_client.supports_vision(&s.config.model),
        ),
        &s.config.workspace,
    ) {
        s.renderer.line(
            MessageStyle::Warning,
            "The selected model does not support image input. Choose a vision-capable model or remove image attachments before submitting.",
        )?;
        s.handle.restore_input_draft(submitted_input);
        return Ok(None);
    }

    let turn_id = SessionId::generate().into_inner();

    if let Some(hooks) = s.lifecycle_hooks.as_ref() {
        let outcome = hooks.run_user_prompt_submit(&turn_id, input_owned.as_str()).await;
        render_hook_messages(&mut s.renderer, &outcome.messages);
        append_additional_context(s.runtime.state.messages_mut(), outcome.additional_context);
        if outcome.block_reason.is_some() {
            s.handle.clear_input();
            return Ok(None);
        }
    }

    let recent_follow_up_hint = if is_follow_up_prompt_like(input_owned.as_str()) {
        extract_recent_follow_up_hint(&s.runtime.state.messages)
    } else {
        None
    };

    if let Some((tool_name, tool_args)) = recent_follow_up_hint {
        if let Some(outcome) =
            tool_dispatch::execute_direct_tool_call(input_owned.as_str(), &tool_name, tool_args, false, s).await?
        {
            return Ok(Some(outcome));
        }
    }

    {
        if let Some(outcome) = tool_dispatch::handle_direct_tool_execution(input_owned.as_str(), s).await? {
            return Ok(Some(outcome));
        }
    }

    if let Some(outcome) = memory_prompt::handle_memory_prompt(input_owned.as_str(), s).await? {
        return Ok(Some(outcome));
    }

    let follow_up_action = s.session_stats.register_follow_up_prompt(input_owned.as_str());
    if follow_up_action.should_force_autonomous_response() {
        if follow_up_action.is_stalled_recovery() {
            let stall_reason = follow_up_action
                .stall_reason()
                .unwrap_or("Previous turn stalled without a detailed reason.")
                .to_string();
            let fallback_hint = extract_recent_follow_up_hint(&s.runtime.state.messages);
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
            let verification_stalled = s.session_stats.verification_snapshot().0
                || stall_reason.to_ascii_lowercase().contains("verification is still pending");
            if verification_stalled {
                let verifier =
                    crate::agent::runloop::unified::turn::tool_outcomes::helpers::resolve_harness_verifier_command(
                        s.vt_cfg.as_ref(),
                        s.config.workspace.as_path(),
                        &s.runtime.state.messages,
                    );
                s.runtime
                    .state
                    .messages_mut()
                    .push(uni::Message::system(stalled_verification_resume_directive(verifier.as_deref())));
            } else {
                s.runtime
                    .state
                    .messages_mut()
                    .push(uni::Message::system(repeated_follow_up_directive(true)));
            }
            if let Some((tool, args)) = fallback_hint.as_ref() {
                let args_preview = fallback_args_preview(args);
                s.runtime.state.messages_mut().push(uni::Message::system(format!(
                    "Recovered fallback hint from recent tool error: call tool '{tool}' with args {args_preview} as the first adjusted strategy."
                )));
            }
            s.session_stats.suppress_next_follow_up_prompt();
            s.runtime
                .state
                .messages_mut()
                .push(uni::Message::system(stalled_follow_up_recovery_prompt(&stall_reason, fallback_hint.is_some())));
            s.renderer.line(
                MessageStyle::Info,
                if verification_stalled {
                    "Repeated follow-up after verification stall detected; resuming verifier-first recovery."
                } else {
                    "Repeated follow-up after stalled turn detected; enforcing autonomous recovery and conclusion."
                },
            )?;
        } else {
            s.runtime
                .state
                .messages_mut()
                .push(uni::Message::system(repeated_follow_up_directive(false)));
            s.renderer
                .line(MessageStyle::Info, "Repeated follow-up detected; forcing a concrete status/conclusion.")?;
        }
    }
    submitted_input.text = input_owned;
    let input = submitted_input.text.as_str();

    let refined_content = build_user_message_content(s, &submitted_input).await;

    display_user_message(&mut s.renderer, input)?;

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

    let prompt_message_index = s.runtime.state.messages.len();
    s.runtime.state.messages_mut().push(user_message);
    submission_progress.transfer();
    Ok(Some(InteractionOutcome::Continue {
        input: input.to_string(),
        prompt_message_index: Some(prompt_message_index),
        turn_id,
    }))
}
