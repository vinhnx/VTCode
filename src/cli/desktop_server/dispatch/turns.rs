//! Desktop JSON-RPC dispatch: turn submission, cancellation, queue, and interaction methods.

use super::*;

/// Content for the attachments of one submission. The client reads text files;
/// it sends images by path, and they load as they do for the CLI.
async fn attachment_parts(workspace: &Path, attachments: &[protocol::TurnAttachment]) -> Result<Vec<ContentPart>> {
    let mut parts = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        parts.push(ContentPart::Text {
            text: format!("--- {} ---\n{}", attachment.path, attachment.text),
        });
        let path = workspace.join(&attachment.path);
        if attachment.text.is_empty() && vtcode_commons::image::has_supported_image_extension(&path) {
            let image = vtcode_commons::image::read_image_file_any_path(&path)
                .await
                .with_context(|| format!("could not attach {}", attachment.path))?;
            parts.push(ContentPart::image(image.base64_data, image.mime_type));
        }
    }
    Ok(parts)
}

pub(super) async fn handle_turns_method(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    use protocol::method;

    match request.method.as_str() {
        method::TURN_SUBMIT => {
            let params: protocol::TurnSubmitParams = parse_params(&request.params)?;
            // Client-read attachments become inline text parts, framed with
            // their paths so the model can cite them.
            let attachment_parts = attachment_parts(&context.workspace, &params.attachments).await?;
            let accepted = enqueue_turn(
                &context.state,
                &context.notifications,
                &params.session_id,
                params.prompt,
                attachment_parts,
                EnqueueMode::Queueable { batchable: params.batchable },
            )
            .await?;
            Ok((serde_json::to_value(accepted)?, false))
        }
        method::TURN_QUEUE_EDIT => {
            let params = parse_params(&request.params)?;
            Ok((turn_queue::edit_queued_turn(context, params).await?, false))
        }
        method::TURN_CANCEL => {
            let params: protocol::TurnCancelParams = parse_params(&request.params)?;
            let goal_handles;
            let queue_status = {
                let mut state = context.state.lock().await;
                if state.session_id.as_deref() != Some(params.session_id.as_str())
                    || state.active_turn_id.as_deref() != Some(params.turn_id.as_str())
                {
                    bail!("turn is no longer active");
                }
                let runtime = state
                    .runtime
                    .as_ref()
                    .ok_or_else(|| anyhow!("selected session is not running"))?;
                let input = runtime.input.clone();
                let stop = runtime.stop.clone();
                goal_handles = stop_requests::host_goal_handles(&stop);
                let should_send = state.cancel_requested_turn.as_deref() != Some(params.turn_id.as_str());
                if should_send {
                    state.cancel_requested_turn = Some(params.turn_id.clone());
                    // The out-of-band signal is what stops the running turn; the
                    // queued event only dismisses overlay waits. A closed channel
                    // proves the runtime is gone, so skip the signal and go
                    // straight to the send-failure bail below. A forced request
                    // marks the stop so the runloop widens its session teardown.
                    if !input.is_closed() {
                        let fired = if params.force {
                            stop_requests::fire_forced_stop_signal(&stop)
                        } else {
                            stop_requests::fire_stop_signal(&stop)
                        };
                        if fired {
                            // Reassert while the same turn is active as a
                            // backstop for older interruption paths.
                            spawn_cancel_refire(
                                context.state.clone(),
                                stop.clone(),
                                params.session_id.clone(),
                                params.turn_id.clone(),
                                CANCEL_REFIRE_DELAY,
                                params.force,
                            );
                        } else {
                            // Startup is not ready for turn cancellation yet.
                            spawn_late_stop_signal(
                                context.state.clone(),
                                stop.clone(),
                                input.clone(),
                                params.session_id.clone(),
                                params.turn_id.clone(),
                                params.force,
                            );
                        }
                    }
                    if input.send(InlineEvent::Cancel).is_err() {
                        state.cancel_requested_turn = None;
                        bail!("selected session runtime has stopped");
                    }
                    // Bounded escalation: if this exact turn is still active
                    // after the grace period, the watchdog force-stops it and
                    // rebuilds the session from durable history. A forced
                    // first press skips the grace period; plain repeats reuse
                    // the first press's watchdog.
                    spawn_cancel_watchdog(
                        context,
                        params.session_id.clone(),
                        params.turn_id.clone(),
                        escalation_waits_for_force(&state, params.force),
                    );
                } else if !input.is_closed() {
                    // A repeated press re-asserts the out-of-band signal without
                    // re-queueing: the first signal may have been consumed
                    // already, and the turn is still active. Non-blocking: the
                    // first press owned the publish wait, so repeats stay cheap.
                    if params.force {
                        stop_requests::fire_forced_stop_signal(&stop);
                    } else {
                        stop_requests::fire_stop_signal(&stop);
                    }
                    if params.force {
                        // A forced repeat escalates now instead of waiting out
                        // the first press's grace period. The escalation claim
                        // serializes with the sleeping watchdog: exactly one
                        // of them owns the teardown.
                        spawn_cancel_watchdog(
                            context,
                            params.session_id.clone(),
                            params.turn_id.clone(),
                            escalation_waits_for_force(&state, true),
                        );
                    }
                }
                if params.clear_queue && !state.queue.is_empty() {
                    let discarded_entry_ids = state.queue.drain(..).map(|entry| entry.entry_id()).collect();
                    let mut status = state.queue_status(&params.session_id);
                    status.discarded_entry_ids = discarded_entry_ids;
                    Some(status)
                } else if should_send && !state.queue.is_empty() {
                    // Keep the queue but hold it, like the TUI interrupt
                    // (`InlineQueueState::preserve_on_interrupt`): stopping
                    // must not start the next queued prompt by itself.
                    state.queue_paused = true;
                    Some(state.queue_status(&params.session_id))
                } else {
                    None
                }
            };
            // Freeze the goal before the watchdog grace period; the turn-tail
            // observation repeats the pause idempotently if this loses a race.
            if let Some(goal) = goal_handles {
                goal::pause_goal_at_stop(goal);
            }
            if let Some(status) = &queue_status {
                publish_queue_status_sync(&context.notifications, status);
            }
            Ok((json!({ "cancelRequested": true, "queueStatus": queue_status }), false))
        }
        method::SESSION_QUIT_ASSESSMENT => {
            let params: protocol::SessionIdParams = parse_params(&request.params)?;
            let result = quit_assessment(context, &params.session_id).await;
            Ok((serde_json::to_value(result)?, false))
        }
        method::EXEC_BACKGROUND => {
            let params: protocol::SessionIdParams = parse_params(&request.params)?;
            Ok((serde_json::to_value(tasks::background_foreground(context, params).await?)?, false))
        }
        method::EXEC_FORCE_CANCEL => {
            let params: protocol::SessionIdParams = parse_params(&request.params)?;
            let (input, stop, turn_active) = {
                let state = context.state.lock().await;
                if state.session_id.as_deref() != Some(params.session_id.as_str()) {
                    bail!("session is not selected");
                }
                let runtime = state
                    .runtime
                    .as_ref()
                    .ok_or_else(|| anyhow!("selected session is not running"))?;
                (runtime.input.clone(), runtime.stop.clone(), state.active_turn_id.is_some())
            };
            // No active-turn gate on the queued event: a stuck foreground
            // session can outlive its turn, and the escape hatch must work
            // whenever sessions exist. When idle the parked driver consumes
            // it immediately.
            //
            // The queued event is only consumed between turns, so a force
            // stop for a mid-turn long-running process also fires the
            // forced stop signal: the runloop's cancel paths observe it
            // immediately and widen the exec-session teardown to every
            // session, foreground and background. Gated on an active turn
            // because an unhandled stop signal belongs to the next
            // submitted turn and would cancel it on arrival.
            if turn_active {
                stop_requests::fire_forced_stop_signal(&stop);
            }
            if input.send(InlineEvent::ForceCancelPtySession).is_err() {
                bail!("selected session runtime has stopped");
            }
            cancel::spawn_direct_exec_kill(&stop, &params.session_id, turn_active);
            Ok((json!({ "accepted": true }), false))
        }
        method::TURN_QUEUE_TAKE_LATEST => {
            let params = parse_params(&request.params)?;
            Ok((turn_queue::take_latest_queued_turn(context, params).await?, false))
        }
        method::TURN_QUEUE_REMOVE => {
            let params = parse_params(&request.params)?;
            Ok((turn_queue::remove_queued_turn(context, params).await?, false))
        }
        method::TURN_QUEUE_CLEAR => {
            let params = parse_params(&request.params)?;
            Ok((turn_queue::clear_queue(context, params).await?, false))
        }
        method::TURN_QUEUE_RESUME => {
            let params = parse_params(&request.params)?;
            Ok((turn_queue::resume_queue(context, params).await?, false))
        }
        method::INTERACTION_RESPOND => {
            let response: protocol::InteractionResponse = parse_params(&request.params)?;
            respond_to_interaction(context, response).await?;
            Ok((json!({ "accepted": true }), false))
        }
        _ => bail!("unknown desktop method"),
    }
}

/// Authoritative quit assessment from lifecycle ownership (never the
/// cached `session/subagents` UI notification). A missing runtime or
/// unpublished registry is `Unknown`, not idle; a session mismatch is
/// also `Unknown` echoing the requested id so the client can reject it
/// as stale instead of mistaking it for the selected session's state.
async fn quit_assessment(context: &ServiceContext, session_id: &str) -> protocol::QuitAssessmentResult {
    use protocol::QuitWorkState;

    let (stop, active_turn, queued_inputs) = {
        let state = context.state.lock().await;
        if state.session_id.as_deref() != Some(session_id) {
            return protocol::QuitAssessmentResult::unknown(session_id, "session is not selected");
        }
        let Some(runtime) = state.runtime.as_ref() else {
            return protocol::QuitAssessmentResult::unknown(session_id, "selected session is not running");
        };
        (runtime.stop.clone(), state.active_turn_id.is_some(), state.queue.len())
    };
    // No published registry means startup has not created the tool
    // surface yet, so exec/agent work cannot exist; the assessment
    // still counts the active turn and queue authoritatively.
    let registry = stop_requests::host_exec_registry(&stop);
    let assessment =
        crate::agent::runloop::unified::quit_guard::assess_quit_work(registry.as_ref(), active_turn, queued_inputs)
            .await;
    match assessment {
        crate::agent::runloop::unified::quit_guard::QuitAssessment::Known(summary) => protocol::QuitAssessmentResult {
            session_id: session_id.to_string(),
            state: if summary.has_work() {
                QuitWorkState::Work
            } else {
                QuitWorkState::Idle
            },
            reason: None,
            active_turn: summary.active_turn,
            delegated_agents: summary.delegated_agents.min(u32::MAX as usize) as u32,
            background_agents: summary.background_agents.min(u32::MAX as usize) as u32,
            exec_sessions: summary.exec_sessions.min(u32::MAX as usize) as u32,
            exec_truncated: summary.exec_truncated,
            queued_inputs: summary.queued_inputs.min(u32::MAX as usize) as u32,
        },
        crate::agent::runloop::unified::quit_guard::QuitAssessment::Unknown { reason } => {
            protocol::QuitAssessmentResult::unknown(session_id, reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attachment(path: &str, text: &str) -> protocol::TurnAttachment {
        serde_json::from_value(json!({ "path": path, "text": text })).expect("attachment")
    }

    #[tokio::test]
    async fn images_travel_as_image_content_and_text_stays_text() {
        let workspace = tempfile::tempdir().expect("workspace");
        std::fs::write(workspace.path().join("shot.png"), [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
            .expect("image");
        let parts = attachment_parts(workspace.path(), &[attachment("shot.png", ""), attachment("notes.md", "hi")])
            .await
            .expect("parts");
        assert_eq!(
            parts,
            [
                ContentPart::Text { text: "--- shot.png ---\n".into() },
                ContentPart::image("iVBORw0KGgo=", "image/png"),
                ContentPart::Text { text: "--- notes.md ---\nhi".into() },
            ]
        );
    }

    #[tokio::test]
    async fn an_unreadable_image_fails_the_submission() {
        let workspace = tempfile::tempdir().expect("workspace");
        let error = attachment_parts(workspace.path(), &[attachment("missing.png", "")])
            .await
            .expect_err("the user must learn that the image is missing");
        assert!(format!("{error:#}").contains("could not attach missing.png"), "{error:#}");
    }
}
