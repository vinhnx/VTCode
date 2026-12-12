//! Desktop JSON-RPC dispatch: system, diagnostic, WebMCP, and update methods.

use super::*;

pub(super) async fn handle_system_method(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    use protocol::method;

    match request.method.as_str() {
        method::WORKSPACE_REVIEW => {
            let params: protocol::WorkspaceReviewParams = parse_params(&request.params)?;
            if params.request_id.is_empty() || params.request_id.len() > 128 {
                bail!("invalid workspace review request identity");
            }
            let mut result = protocol::WorkspaceReviewResult {
                include_untracked: params.include_untracked,
                scope: String::new(),
                request_id: params.request_id,
                workspace: context.workspace.to_string_lossy().into_owned(),
                captured_at: chrono::Utc::now().to_rfc3339(),
                patch: None,
                truncated: false,
                note: String::new(),
            };
            match resolve_review_scope(&context.workspace, params.scope.as_deref()) {
                Ok(scope_path) => {
                    result.scope = scope_path
                        .strip_prefix(&context.workspace)
                        .context("Git review scope escaped workspace")?
                        .to_string_lossy()
                        .into_owned();
                    let snapshot =
                        vtcode_core::git::capture_workspace_review_diff(&scope_path, params.include_untracked).await;
                    result.captured_at = snapshot.captured_at;
                    result.patch = snapshot.text;
                    result.truncated = snapshot.truncated;
                    result.note = snapshot.note;
                }
                Err(error) => {
                    result.note = format!("Git review unavailable: {}", sanitize_public_error(&error.to_string()))
                }
            }
            Ok((serde_json::to_value(result)?, false))
        }
        method::DIAGNOSTICS_CHECKUP => {
            let result = diagnostics::checkup(&context.workspace);
            Ok((serde_json::to_value(result)?, false))
        }
        method::DIAGNOSTICS_APPLY => {
            let params: protocol::DiagnosticsApplyParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            if !context.state.lock().await.pending_interactions.is_empty() {
                bail!("Resolve the pending CLI interaction before changing configuration");
            }
            let result = diagnostics::apply(&context.workspace, &params.repair_id)?;
            if result.applied {
                stop_webmcp_bridge(context).await;
                // The repair targets disk; keep the thread across the restart.
                restart_session_preserving_thread(context, |_| {}).await?;
            }
            Ok((serde_json::to_value(result)?, false))
        }
        method::WEBMCP_STATUS => {
            let status = webmcp_status(context).await;
            Ok((serde_json::to_value(status)?, false))
        }
        method::WEBMCP_PAIR => {
            let params: protocol::WebmcpPairParams = parse_params(&request.params)?;
            let result = pair_webmcp(context, params).await?;
            Ok((serde_json::to_value(result)?, false))
        }
        method::WEBMCP_STOP => {
            stop_webmcp_bridge(context).await;
            Ok((json!({ "stopped": true }), false))
        }
        method::UPDATE_STATUS => {
            let status = update_status_snapshot()?;
            Ok((serde_json::to_value(status)?, false))
        }
        method::UPDATE_CHECK => {
            // Unlike `update/status`, this one does network I/O: it refreshes
            // the cache so a release published since the last check is
            // visible. A failure propagates instead of re-serving stale data.
            update_install::check_for_updates().await?;
            let status = update_status_snapshot()?;
            Ok((serde_json::to_value(status)?, false))
        }
        method::UPDATE_INSTALL => {
            let state = update_install::start_install(context).await?;
            Ok((serde_json::to_value(state)?, false))
        }
        method::UPDATE_ACKNOWLEDGE => {
            // Best-effort: the banner already rendered, so a cache write
            // failure only risks one extra reminder next launch.
            crate::updater::record_current_version_seen();
            let status = update_status_snapshot()?;
            Ok((serde_json::to_value(status)?, false))
        }
        _ => bail!("unknown desktop method"),
    }
}
