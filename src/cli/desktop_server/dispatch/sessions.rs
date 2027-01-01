//! Desktop JSON-RPC dispatch: session lifecycle and history methods.

use super::*;

pub(super) async fn handle_sessions_method(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    use protocol::method;

    match request.method.as_str() {
        method::SESSION_LIST => {
            let params: protocol::SessionListParams = parse_params(&request.params)?;
            let sessions =
                list_recent_session_summaries_in_workspace(params.effective_limit(), &context.workspace).await?;
            let awaiting_input: std::collections::HashSet<String> = {
                let state = context.state.lock().await;
                state
                    .pending_interactions
                    .values()
                    .map(|pending| pending.session_id.clone())
                    .collect()
            };
            let sessions = sessions
                .into_iter()
                .map(|session| SessionSummary {
                    needs_attention: helpers::session_attention(
                        &session.identifier,
                        session.attention,
                        &awaiting_input,
                    ),
                    session_id: session.identifier,
                    title: session.title,
                    workspace: session.workspace_path,
                    completed: session.completed,
                    resumable: session.resumable,
                    size_bytes: session.size_bytes,
                    updated_at: (session.updated_at != 0).then_some(session.updated_at),
                })
                .collect::<Vec<_>>();
            Ok((serde_json::to_value(sessions)?, false))
        }
        method::SESSION_CREATE => {
            let params: protocol::SessionCreateParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            let create_started = Instant::now();
            let shutdown_started = Instant::now();
            let had_session = context.state.lock().await.session_id.is_some();
            shutdown_current_session(context, false).await?;
            context.state.lock().await.restored_route = None;
            if had_session {
                let mut state = context.state.lock().await;
                if state.session_options.permission_mode == Some(protocol::PermissionMode::FullAccess) {
                    state.session_options.permission_mode = state.permission_before_full_access.take();
                }
            }
            let shutdown_elapsed = shutdown_started.elapsed();
            let workspace_label = workspace_label(&context.workspace);
            let identifier_started = Instant::now();
            let session_id = if history_persistence_enabled() {
                reserve_session_archive_identifier(&workspace_label, None).await?
            } else {
                generate_session_archive_identifier(&workspace_label, None)
            };
            let identifier_elapsed = identifier_started.elapsed();
            let runtime_started = Instant::now();
            start_session(context, session_id.clone(), None).await?;
            let runtime_elapsed = runtime_started.elapsed();
            {
                let mut state = context.state.lock().await;
                state.session_id = Some(session_id.clone());
                state.restored_output_spools.clear();
                crate::agent::runloop::unified::turn::tool_outcomes::handlers::computer_use::preview::clear_previews();
            }
            tracing::debug!(
                target: "vtcode.desktop",
                shutdown_ms = shutdown_elapsed.as_millis(),
                archive_identifier_ms = identifier_elapsed.as_millis(),
                runtime_start_ms = runtime_elapsed.as_millis(),
                total_ms = create_started.elapsed().as_millis(),
                "desktop session created"
            );
            Ok((
                serde_json::to_value(SessionSummary {
                    session_id,
                    title: params.title,
                    workspace: context.workspace.to_string_lossy().into_owned(),
                    completed: false,
                    resumable: history_persistence_enabled(),
                    size_bytes: 0,
                    updated_at: None,
                    needs_attention: None,
                })?,
                false,
            ))
        }
        method::SESSION_LOAD => {
            let load_started = Instant::now();
            let params: protocol::SessionIdParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            ensure_session_not_held_elsewhere(&context.workspace, &params.session_id).await?;
            let archive_started = Instant::now();
            let listing = find_session_by_identifier(&params.session_id)
                .await?
                .ok_or_else(|| anyhow!("saved session was not found"))?;
            if !session_listing_matches_workspace(&listing, &context.workspace) {
                bail!("saved session belongs to a different workspace");
            }
            let resume = load_resume_session(&params.session_id, ArchivedSessionIntent::ResumeInPlace)
                .await?
                .ok_or_else(|| anyhow!("saved session could not be loaded"))?;
            let archive_elapsed = archive_started.elapsed();
            let previous_session_id = context.state.lock().await.session_id.clone();
            // Reloading the selected session keeps its live selection.
            let reload = previous_session_id.as_deref() == Some(params.session_id.as_str());
            let restored_route = if reload {
                None
            } else {
                catalog::resolve_restored_route(context, &listing.snapshot.metadata).await
            };
            let shutdown_started = Instant::now();
            shutdown_current_session(context, false).await?;
            let shutdown_elapsed = shutdown_started.elapsed();
            {
                let mut state = context.state.lock().await;
                if !reload {
                    state.restored_route = restored_route;
                }
                if previous_session_id.as_deref().is_some_and(|id| id != params.session_id)
                    && state.session_options.permission_mode == Some(protocol::PermissionMode::FullAccess)
                {
                    state.session_options.permission_mode = state.permission_before_full_access.take();
                }
            }
            let workspace = context.workspace.clone();
            let history_session_id = params.session_id.clone();
            let inspector_started = Instant::now();
            let inspector_history =
                tokio::task::spawn_blocking(move || restored_inspector_history(&workspace, &history_session_id))
                    .await
                    .context("inspector history task failed")??;
            let inspector_elapsed = inspector_started.elapsed();
            let resume_started = Instant::now();
            start_session(context, params.session_id.clone(), Some(resume)).await?;
            let resume_elapsed = resume_started.elapsed();
            let RestoredInspectorHistory {
                items: review_items,
                incomplete: review_history_incomplete,
                activity_items,
                activity_incomplete: activity_history_incomplete,
                activity_output_cursors,
                output_spools,
                mut timeline_events,
                mut timeline_incomplete,
            } = inspector_history;
            {
                let mut state = context.state.lock().await;
                state.session_id = Some(params.session_id.clone());
                state.restored_output_spools = output_spools;
            }
            let history = restored_history_page(&listing.snapshot.messages, None, MAX_RESTORED_MESSAGES);
            let mut result = protocol::SessionLoadResult {
                session: session_summary(&listing),
                messages: history.messages,
                history_start_index: history.start_index,
                history_has_earlier: history.has_earlier,
                review_items,
                review_history_incomplete,
                activity_items,
                activity_output_cursors,
                activity_history_incomplete,
                timeline_events: Vec::new(),
                timeline_incomplete,
            };
            // Session history and inspector projections share the same frame.
            // Keep a reserve for the response envelope and trim only the oldest
            // timeline events when the remaining wire budget is smaller.
            let base_bytes = serde_json::to_vec(&result)?.len();
            let budget = protocol::MAX_FRAME_BYTES.saturating_sub(base_bytes.saturating_add(8192));
            let mut used = 0_usize;
            let mut retained = 0_usize;
            for event in timeline_events.iter().rev() {
                let size = serde_json::to_vec(event)?.len().saturating_add(1);
                if used.saturating_add(size) > budget {
                    timeline_incomplete = true;
                    break;
                }
                used += size;
                retained += 1;
            }
            if retained < timeline_events.len() {
                drop(timeline_events.drain(..timeline_events.len() - retained));
            }
            result.timeline_events = timeline_events;
            result.timeline_incomplete = timeline_incomplete;
            let payload = serde_json::to_value(result)?;
            tracing::debug!(
                target: "vtcode.desktop",
                archive_ms = archive_elapsed.as_millis(),
                shutdown_ms = shutdown_elapsed.as_millis(),
                inspector_ms = inspector_elapsed.as_millis(),
                resume_ms = resume_elapsed.as_millis(),
                total_ms = load_started.elapsed().as_millis(),
                "desktop session loaded"
            );
            Ok((payload, false))
        }
        method::SESSION_HISTORY => {
            let params: protocol::SessionHistoryParams = parse_params(&request.params)?;
            if params.request_id.is_empty() || params.request_id.len() > 128 {
                bail!("invalid session history request identity");
            }
            if params.limit == 0 || params.limit > protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES {
                bail!("invalid session history page size");
            }
            let selected_id = context.state.lock().await.session_id.clone();
            if selected_id.as_deref() != Some(params.session_id.as_str()) {
                bail!("session is not selected");
            }
            let listing = find_session_by_identifier(&params.session_id)
                .await?
                .ok_or_else(|| anyhow!("saved session was not found"))?;
            if !session_listing_matches_workspace(&listing, &context.workspace) {
                bail!("saved session belongs to a different workspace");
            }
            if params.before_index > listing.snapshot.messages.len() {
                bail!("session history cursor is out of range");
            }
            let page = restored_history_page(&listing.snapshot.messages, Some(params.before_index), params.limit);
            let result = protocol::SessionHistoryPage {
                session_id: params.session_id,
                request_id: params.request_id,
                start_index: page.start_index,
                messages: page.messages,
                has_earlier: page.has_earlier,
            };
            Ok((serde_json::to_value(result)?, false))
        }
        method::SUBAGENT_HISTORY => {
            let params: protocol::SubagentHistoryParams = parse_params(&request.params)?;
            Ok((subagents::read_history(context, params).await?, false))
        }
        method::SUBAGENT_MESSAGE => {
            let params: protocol::SubagentMessageParams = parse_params(&request.params)?;
            Ok((serde_json::to_value(tasks::message_agent(context, params).await?)?, false))
        }
        method::TASK_STOP => {
            let params: protocol::TaskStopParams = parse_params(&request.params)?;
            Ok((serde_json::to_value(tasks::stop(context, params).await?)?, false))
        }
        method::MCP_APP_READ => {
            let params: protocol::McpAppReadParams = parse_params(&request.params)?;
            let result = mcp_app::read(context.workspace.clone(), params).await?;
            Ok((serde_json::to_value(result)?, false))
        }
        method::COMPUTER_PREVIEW_READ => {
            let params: protocol::ComputerPreviewReadParams = parse_params(&request.params)?;
            let result = computer_preview::read(params).await?;
            Ok((serde_json::to_value(result)?, false))
        }
        method::SESSION_CLOSE => {
            let params: protocol::SessionIdParams = parse_params(&request.params)?;
            let selected_id = context.state.lock().await.session_id.clone();
            if selected_id.as_deref() != Some(params.session_id.as_str()) {
                bail!("session is not selected");
            }
            ensure_no_active_turn(context).await?;
            shutdown_current_session(context, false).await?;
            {
                let mut state = context.state.lock().await;
                state.session_id = None;
                state.restored_route = None;
                if state.session_options.permission_mode == Some(protocol::PermissionMode::FullAccess) {
                    state.session_options.permission_mode = state.permission_before_full_access.take();
                }
                state.restored_output_spools.clear();
                state.live_output_spools.clear();
                // Retained screenshots are session-scoped pixels: a closed
                // session releases them so nothing resolves them afterwards.
                crate::agent::runloop::unified::turn::tool_outcomes::handlers::computer_use::preview::clear_previews();
            }
            Ok((json!({ "closed": true }), false))
        }
        _ => bail!("unknown desktop method"),
    }
}
