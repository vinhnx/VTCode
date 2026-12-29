//! Waiting on a running exec session: the yield loop, bounded output capture,
//! and the run-response finalization built on it.

use super::*;

const USER_STOP_NOTE: &str =
    "[vtcode] The user stopped this command. Any output above is partial. Do not run it again unless the user asks.";

impl ToolRegistry {
    pub(super) async fn wait_for_exec_yield(
        &self,
        session_id: &str,
        yield_duration: Duration,
        tool_name: Option<&str>,
        drain_output: bool,
    ) -> Result<PtyEphemeralCapture> {
        let mut output = String::new();
        let mut last_peeked_output = None;
        let start = Instant::now();
        let poll_interval = Duration::from_millis(50);
        let mut activity_rx = self.exec_session_activity_receiver(session_id).await?;
        let progress_callback = self.progress_callback();
        let mut last_ui_update = Instant::now();
        let ui_update_interval = Duration::from_millis(100);
        let mut pending_lines = String::new();
        // Every chunk reaches the callback exactly once: live line counts add
        // up what it receives.
        let report = |pending: &mut String| {
            if let Some(tool_name) = tool_name
                && let Some(callback) = progress_callback.as_ref()
                && !pending.is_empty()
            {
                callback(tool_name, pending);
                pending.clear();
            }
        };

        loop {
            let observed_activity = activity_rx.as_mut().map(|receiver| *receiver.borrow_and_update());

            let promoted = match self.exec_sessions.promote_requested_session(session_id).await {
                Ok(value) => value,
                Err(err) => return partial_capture_on_missing_session(err, session_id, output, None, start.elapsed()),
            };
            let promoted_by_foreground_watcher = match self.exec_sessions.take_foreground_promotion(session_id).await {
                Ok(value) => value,
                Err(err) => return partial_capture_on_missing_session(err, session_id, output, None, start.elapsed()),
            };
            if promoted || promoted_by_foreground_watcher {
                let final_output = match self
                    .next_exec_session_output(session_id, drain_output, &mut last_peeked_output)
                    .await
                {
                    Ok(value) => value,
                    Err(err) => {
                        return partial_capture_on_missing_session(err, session_id, output, None, start.elapsed());
                    }
                };
                if let Some(final_output) = final_output {
                    update_exec_capture_output(&mut output, &final_output, drain_output);
                    pending_lines.push_str(&final_output);
                }
                report(&mut pending_lines);
                return Ok(PtyEphemeralCapture { output, exit_code: None, duration: start.elapsed() });
            }

            let completed = match self.exec_session_completed(session_id).await {
                Ok(value) => value,
                Err(err) => return partial_capture_on_missing_session(err, session_id, output, None, start.elapsed()),
            };
            if let Some(code) = completed {
                let final_output = match self
                    .next_exec_session_output(session_id, drain_output, &mut last_peeked_output)
                    .await
                {
                    Ok(value) => value,
                    // Completion was already observed; keep the exit code and
                    // buffered output instead of failing the call.
                    Err(err) => {
                        return partial_capture_on_missing_session(
                            err,
                            session_id,
                            output,
                            Some(code),
                            start.elapsed(),
                        );
                    }
                };
                if let Some(final_output) = final_output {
                    update_exec_capture_output(&mut output, &final_output, drain_output);
                    pending_lines.push_str(&final_output);
                }
                report(&mut pending_lines);
                let quiet_window = Duration::from_millis(200);
                let drain_deadline = Instant::now() + Duration::from_millis(1000);
                let mut last_output_at = Instant::now();
                while Instant::now() < drain_deadline {
                    let drained_output = match self
                        .next_exec_session_output(session_id, drain_output, &mut last_peeked_output)
                        .await
                    {
                        Ok(value) => value,
                        // Completion was already observed; keep the exit code
                        // and buffered output instead of failing the call.
                        Err(err) => {
                            return partial_capture_on_missing_session(
                                err,
                                session_id,
                                output,
                                Some(code),
                                start.elapsed(),
                            );
                        }
                    };
                    match drained_output {
                        Some(extra_output) => {
                            update_exec_capture_output(&mut output, &extra_output, drain_output);
                            pending_lines.push_str(&extra_output);
                            report(&mut pending_lines);
                            last_output_at = Instant::now();
                        }
                        None => {
                            let output_drained = match self.exec_session_output_drained(session_id).await {
                                Ok(value) => value,
                                Err(err) => {
                                    return partial_capture_on_missing_session(
                                        err,
                                        session_id,
                                        output,
                                        Some(code),
                                        start.elapsed(),
                                    );
                                }
                            };
                            if output_drained && Instant::now().duration_since(last_output_at) >= quiet_window {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(15)).await;
                        }
                    }
                }
                return Ok(PtyEphemeralCapture {
                    output,
                    exit_code: Some(code),
                    duration: start.elapsed(),
                });
            }

            let new_output = match self
                .next_exec_session_output(session_id, drain_output, &mut last_peeked_output)
                .await
            {
                Ok(value) => value,
                Err(err) => return partial_capture_on_missing_session(err, session_id, output, None, start.elapsed()),
            };
            if let Some(new_output) = new_output {
                update_exec_capture_output(&mut output, &new_output, drain_output);
                if tool_name.is_some() {
                    pending_lines.push_str(&new_output);
                }

                let now = Instant::now();
                if now.duration_since(last_ui_update) >= ui_update_interval || pending_lines.contains('\n') {
                    report(&mut pending_lines);
                    last_ui_update = now;
                }
            }

            if start.elapsed() >= yield_duration {
                let output_drained = match self.exec_session_output_drained(session_id).await {
                    Ok(value) => value,
                    Err(err) => {
                        return partial_capture_on_missing_session(err, session_id, output, None, start.elapsed());
                    }
                };
                if output_drained {
                    let exit_grace_deadline = Instant::now() + Duration::from_millis(250);
                    while Instant::now() < exit_grace_deadline {
                        let completed = match self.exec_session_completed(session_id).await {
                            Ok(value) => value,
                            Err(err) => {
                                return partial_capture_on_missing_session(
                                    err,
                                    session_id,
                                    output,
                                    None,
                                    start.elapsed(),
                                );
                            }
                        };
                        if let Some(code) = completed {
                            report(&mut pending_lines);
                            return Ok(PtyEphemeralCapture {
                                output,
                                exit_code: Some(code),
                                duration: start.elapsed(),
                            });
                        }
                        tokio::time::sleep(Duration::from_millis(15)).await;
                    }
                }
                report(&mut pending_lines);
                return Ok(PtyEphemeralCapture { output, exit_code: None, duration: start.elapsed() });
            }

            if let Some(observed_version) = observed_activity
                && let Some(activity_rx) = activity_rx.as_mut()
            {
                if *activity_rx.borrow() != observed_version {
                    continue;
                }

                tokio::select! {
                    _ = activity_rx.changed() => {}
                    _ = tokio::time::sleep(poll_interval) => {}
                }
            } else {
                tokio::time::sleep(poll_interval).await;
            }
        }
    }

    pub(super) async fn capture_exec_session_output(
        &self,
        session_id: &str,
        yield_duration: Duration,
        tool_name: Option<&str>,
        settle_until_terminal: bool,
    ) -> Result<PtyEphemeralCapture> {
        if !settle_until_terminal {
            return self.wait_for_exec_yield(session_id, yield_duration, tool_name, true).await;
        }

        let start = Instant::now();
        let mut output = String::new();

        loop {
            let capture = self.wait_for_exec_yield(session_id, yield_duration, tool_name, true).await?;
            append_bounded_capture(&mut output, &capture.output);

            if let Some(exit_code) = capture.exit_code {
                return Ok(PtyEphemeralCapture {
                    output,
                    exit_code: Some(exit_code),
                    duration: start.elapsed(),
                });
            }

            let session_metadata = match self.exec_session_metadata(session_id).await {
                Ok(metadata) => metadata,
                // The record was removed mid-settlement; return what was
                // captured instead of dropping it one frame above the wait.
                Err(err) => {
                    return partial_capture_on_missing_session(err, session_id, output, None, start.elapsed());
                }
            };
            if session_metadata.background {
                return Ok(PtyEphemeralCapture { output, exit_code: None, duration: start.elapsed() });
            }
        }
    }

    pub(super) async fn next_exec_session_output(
        &self,
        session_id: &str,
        drain_output: bool,
        last_peeked_output: &mut Option<String>,
    ) -> Result<Option<String>> {
        let output = self.read_exec_session_output(session_id, drain_output).await?;
        if drain_output {
            return Ok(output);
        }
        let output = output.unwrap_or_default();
        // A bounded peek can slide or shrink; byte offsets are not stable.
        if last_peeked_output.as_ref() == Some(&output) {
            return Ok(None);
        }
        *last_peeked_output = Some(output.clone());
        Ok(Some(output))
    }

    pub(super) async fn finalize_exec_run_response(
        &self,
        session_metadata: &VTCodeExecSession,
        command_display: &str,
        output_config: &ExecRunOutputConfig,
        is_git_diff: bool,
        retain_completed_session: bool,
        mut capture: PtyEphemeralCapture,
    ) -> Result<Value> {
        let stopped = self.note_requested_stop(session_metadata.id.as_str(), &mut capture).await;
        let mut response = build_exec_filtered_response(
            session_metadata,
            command_display,
            &capture,
            output_config,
            Some(session_metadata.id.as_str()),
        )?;
        if stopped {
            response["termination_requested"] = json!(true);
        }

        let spool_safe_to_prune = self
            .attach_pipe_output_metadata(&mut response, session_metadata.id.as_str(), capture.exit_code.is_some())
            .await?;
        self.prune_session_if_exited(
            session_metadata.id.as_str(),
            capture.exit_code,
            retain_completed_session,
            spool_safe_to_prune,
        )
        .await?;
        annotate_exec_run_response(&mut response, is_git_diff);

        Ok(response)
    }

    pub(super) async fn build_passthrough_exec_response(
        &self,
        session: &ResolvedExecSession,
        yield_duration: Duration,
        settle_until_terminal: bool,
        max_tokens: Option<usize>,
        progress_tool_name: &'static str,
    ) -> Result<Value> {
        let mut capture = self
            .capture_exec_session_output(
                session.metadata.id.as_str(),
                yield_duration,
                Some(progress_tool_name),
                settle_until_terminal,
            )
            .await?;
        let session_metadata = self
            .exec_session_metadata(session.metadata.id.as_str())
            .await
            .unwrap_or_else(|_| session.metadata.clone());
        let stopped = self.note_requested_stop(session.metadata.id.as_str(), &mut capture).await;
        let mut response =
            build_exec_passthrough_response(&session_metadata, &session.command_display, &capture, max_tokens);
        if stopped {
            response["termination_requested"] = json!(true);
        }

        let spool_safe_to_prune = self
            .attach_pipe_output_metadata(&mut response, session.metadata.id.as_str(), capture.exit_code.is_some())
            .await?;
        self.prune_session_if_exited(
            session.metadata.id.as_str(),
            capture.exit_code,
            session_metadata.background,
            spool_safe_to_prune,
        )
        .await?;

        Ok(response)
    }

    /// Whether the user ended this command. If so, its output says it: the exit
    /// code alone reads like a crash, which invites the agent to run it again.
    pub(super) async fn note_requested_stop(&self, session_id: &str, capture: &mut PtyEphemeralCapture) -> bool {
        let stopped = capture.exit_code.is_some() && self.exec_sessions.stopped_by_user(session_id).await;
        if stopped {
            if !capture.output.is_empty() && !capture.output.ends_with('\n') {
                capture.output.push('\n');
            }
            capture.output.push_str(USER_STOP_NOTE);
        }
        stopped
    }

    pub(super) async fn prune_session_if_exited(
        &self,
        session_id: &str,
        exit_code: Option<i32>,
        retain_completed_session: bool,
        spool_safe_to_prune: bool,
    ) -> Result<()> {
        if exit_code.is_some() && !retain_completed_session {
            if !spool_safe_to_prune {
                // The response observed a healthy but incomplete spool. Keep
                // the exited session so a later wait can expose its completed
                // reference, even if the writer finishes before this check.
                return Ok(());
            }
            // Do not abort the output task while it is still flushing the
            // complete, sanitized spool. A later explicit wait can finish
            // the checkpoint and safely prune the exited session.
            if !self.exec_session_output_drained(session_id).await.unwrap_or(false) {
                return Ok(());
            }
            self.prune_completed_exec_session(session_id).await?;
        }
        Ok(())
    }

    pub(super) async fn resolve_exec_session(
        &self,
        args: &Value,
        object_error: &str,
        session_id_error: &str,
        validation_context: &str,
    ) -> Result<ResolvedExecSession> {
        let session_id = resolve_exec_session_id(args, object_error, session_id_error, validation_context)?;
        let metadata = self.exec_session_metadata(&session_id).await?;
        Ok(ResolvedExecSession::new(metadata))
    }
}
