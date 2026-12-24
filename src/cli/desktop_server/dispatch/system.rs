//! Desktop JSON-RPC dispatch: system, diagnostic, WebMCP, and update methods.

use super::*;
use vtcode_core::git;

pub(super) async fn handle_system_method(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    use protocol::method;

    match request.method.as_str() {
        method::WORKSPACE_REVIEW => {
            let params: protocol::WorkspaceReviewParams = parse_params(&request.params)?;
            check_review_identity(&params.request_id)?;
            let mut result = protocol::WorkspaceReviewResult {
                include_untracked: params.include_untracked,
                request_id: params.request_id,
                workspace: context.workspace.to_string_lossy().into_owned(),
                captured_at: chrono::Utc::now().to_rfc3339(),
                compare: params.compare,
                ignore_whitespace: params.ignore_whitespace,
                path: params.path,
                ..Default::default()
            };
            match resolve_review_scope(&context.workspace, params.scope.as_deref()) {
                Ok(scope_path) => {
                    result.scope = scope_path
                        .strip_prefix(&context.workspace)
                        .context("Git review scope escaped workspace")?
                        .to_string_lossy()
                        .into_owned();
                    let review = git::capture_workspace_review(
                        &scope_path,
                        &git::WorkspaceReviewRequest {
                            comparison: match &result.compare {
                                protocol::WorkspaceReviewComparison::Uncommitted => git::ReviewComparison::Uncommitted,
                                protocol::WorkspaceReviewComparison::Branch { name } => {
                                    git::ReviewComparison::Branch(name.clone())
                                }
                                protocol::WorkspaceReviewComparison::Commit { id } => {
                                    git::ReviewComparison::Commit(id.clone())
                                }
                            },
                            include_untracked: result.include_untracked,
                            ignore_whitespace: result.ignore_whitespace,
                            path: result.path.clone(),
                        },
                    )
                    .await;
                    result.captured_at = review.snapshot.captured_at;
                    result.patch = review.snapshot.text;
                    result.truncated = review.snapshot.truncated;
                    result.note = review.snapshot.note;
                    // A captured subfolder is part of the review folder's own path.
                    let scope = if result.scope.is_empty() {
                        String::new()
                    } else {
                        format!("{}/", result.scope.replace(std::path::MAIN_SEPARATOR, "/"))
                    };
                    result.path_prefix = review.folder.strip_suffix(&scope).unwrap_or_default().to_owned();
                    result.files = review
                        .files
                        .into_iter()
                        .map(|file| protocol::WorkspaceReviewFile {
                            path: file.path,
                            additions: file.counts.map(|(additions, _)| additions),
                            deletions: file.counts.map(|(_, deletions)| deletions),
                        })
                        .collect();
                }
                Err(error) => {
                    result.note = format!("Git review unavailable: {}", sanitize_public_error(&error.to_string()))
                }
            }
            Ok((serde_json::to_value(result)?, false))
        }
        method::WORKSPACE_REVIEW_REFS => {
            let params: protocol::WorkspaceReviewRefsParams = parse_params(&request.params)?;
            check_review_identity(&params.request_id)?;
            let refs = git::list_review_refs(&context.workspace).await?;
            let result = protocol::WorkspaceReviewRefsResult {
                request_id: params.request_id,
                workspace: context.workspace.to_string_lossy().into_owned(),
                branches: refs
                    .branches
                    .into_iter()
                    .map(|branch| protocol::WorkspaceReviewBranch { name: branch.name, current: branch.current })
                    .collect(),
                branches_truncated: refs.branches_truncated,
                commits: refs
                    .commits
                    .into_iter()
                    .map(|commit| protocol::WorkspaceReviewCommit {
                        id: commit.id,
                        subject: commit.subject,
                        committed_at: commit.committed_at,
                    })
                    .collect(),
                commits_truncated: refs.commits_truncated,
            };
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

fn check_review_identity(request_id: &str) -> Result<()> {
    if request_id.is_empty() || request_id.len() > 128 {
        bail!("invalid workspace review request identity");
    }
    Ok(())
}
