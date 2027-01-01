//! Dispatch helpers: request parsing, notification send, review scope,
//! interaction-kind mapping, and session-summary projection.

use super::*;

pub(crate) async fn handle_request(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    let transition = matches!(
        request.method.as_str(),
        protocol::method::SHUTDOWN
            | protocol::method::CONFIG_SETTINGS_WRITE
            | protocol::method::WORKSPACE_TRUST_UPDATE
            | protocol::method::CONFIG_SELECT
            | protocol::method::CONFIG_OPTIONS
            | protocol::method::CONFIG_THEME
            | protocol::method::CONFIG_SECRET_STORE
            | protocol::method::DIAGNOSTICS_APPLY
            | protocol::method::SESSION_CREATE
            | protocol::method::SESSION_LOAD
            | protocol::method::SESSION_CLOSE
    );
    if !transition {
        return handle_request_inner(context, request).await;
    }
    {
        let mut state = context.state.lock().await;
        if state.session_transitioning {
            bail!("a session change is already in progress");
        }
        if request.method != protocol::method::SHUTDOWN && state.active_turn_id.is_some() {
            bail!("cancel the active turn and wait for cleanup before switching sessions");
        }
        if request.method != protocol::method::SHUTDOWN && !state.pending_interactions.is_empty() {
            bail!("resolve the pending CLI interaction before switching sessions or settings");
        }
        state.session_transitioning = true;
    }
    let result = handle_request_inner(context, request).await;
    context.state.lock().await.session_transitioning = false;
    context.turn_finished.notify_waiters();
    result
}

/// Delay before re-asserting a cancel signal: long enough to land after the
/// runloop's Submit-time latch reset (in-memory work), short enough that a
/// raced single press still stops the turn promptly.
pub(super) const CANCEL_REFIRE_DELAY: Duration = Duration::from_millis(100);

/// Join the host command bridge thread within `bound`. A wedged bridge must
/// degrade to a warning — never hang shutdown or escalation — so both paths
/// share this bound. Returns whether the thread is confirmed done.
pub(crate) async fn join_host_command_bridge(command_forwarder: std::thread::JoinHandle<()>, bound: Duration) -> bool {
    match timeout(bound, tokio::task::spawn_blocking(move || command_forwarder.join())).await {
        Ok(Ok(Ok(()))) => true,
        Ok(Ok(Err(_))) => {
            tracing::warn!(target: "vtcode.desktop", "desktop host command bridge panicked");
            true
        }
        Ok(Err(error)) => {
            tracing::warn!(target: "vtcode.desktop", %error, "failed to join desktop host command bridge");
            false
        }
        Err(_) => {
            tracing::warn!(target: "vtcode.desktop", "timed out joining desktop host command bridge");
            false
        }
    }
}

pub(crate) async fn ensure_no_active_turn(context: &ServiceContext) -> Result<()> {
    if context.state.lock().await.active_turn_id.is_some() {
        bail!("cancel the active turn and wait for cleanup before switching sessions");
    }
    Ok(())
}

pub(crate) async fn send_notification(
    sender: &mpsc::Sender<OutboundNotification>,
    method: &str,
    params: Value,
) -> Result<()> {
    sender
        .send(OutboundNotification::Value(protocol::Notification {
            jsonrpc: "2.0".to_string(),
            method: method.to_string(),
            params,
        }))
        .await
        .map_err(|_error| anyhow!("desktop client disconnected"))
}

pub(crate) fn resolve_review_scope(workspace: &Path, scope: Option<&str>) -> Result<PathBuf> {
    let scope = scope.filter(|scope| !scope.is_empty()).unwrap_or(".");
    if scope.len() > 4096 {
        bail!("Git review folder path is too long");
    }
    let resolved = vtcode_commons::resolve_workspace_path(workspace, Path::new(scope))?;
    if !resolved.starts_with(workspace) || !resolved.is_dir() {
        bail!("Git review scope must be a directory within the selected workspace");
    }
    Ok(resolved)
}

pub(crate) fn parse_params<T: DeserializeOwned>(value: &Value) -> Result<T> {
    serde_json::from_value(value.clone()).context("invalid request parameters")
}

pub(crate) fn protocol_interaction_kind(kind: vtcode_ui::tui::app::HostInteractionKind) -> InteractionKind {
    match kind {
        vtcode_ui::tui::app::HostInteractionKind::Approval => InteractionKind::Approval,
        vtcode_ui::tui::app::HostInteractionKind::PlanApproval => InteractionKind::PlanApproval,
        vtcode_ui::tui::app::HostInteractionKind::Question => InteractionKind::Question,
        vtcode_ui::tui::app::HostInteractionKind::Choice => InteractionKind::Choice,
        vtcode_ui::tui::app::HostInteractionKind::Other => InteractionKind::Other,
    }
}

pub(super) fn session_summary(listing: &SessionListing) -> SessionSummary {
    SessionSummary {
        session_id: listing.identifier(),
        title: listing.first_prompt_preview(),
        workspace: listing.snapshot.metadata.workspace_path.clone(),
        completed: listing.snapshot.progress.is_none(),
        resumable: !listing.snapshot.messages.is_empty(),
        size_bytes: listing.size_bytes(),
        updated_at: Some(listing.updated_at()).filter(|updated| *updated > 0),
        needs_attention: listing.snapshot.metadata.attention.map(attention_kind),
    }
}

/// Why a listed session needs the user. A pending interaction on the live
/// session outranks the persisted outcome of its last finished turn.
pub(super) fn session_attention(
    session_id: &str,
    persisted: Option<vtcode_core::utils::session_archive::SessionAttention>,
    awaiting_input: &std::collections::HashSet<String>,
) -> Option<protocol::SessionAttentionKind> {
    if awaiting_input.contains(session_id) {
        return Some(protocol::SessionAttentionKind::AwaitingInput);
    }
    persisted.map(attention_kind)
}

fn attention_kind(attention: vtcode_core::utils::session_archive::SessionAttention) -> protocol::SessionAttentionKind {
    match attention {
        vtcode_core::utils::session_archive::SessionAttention::Blocked => protocol::SessionAttentionKind::Blocked,
        vtcode_core::utils::session_archive::SessionAttention::Failed => protocol::SessionAttentionKind::Failed,
    }
}

#[cfg(test)]
mod attention_tests {
    use std::collections::HashSet;

    use vtcode_core::utils::session_archive::SessionAttention;

    use super::*;

    #[test]
    fn pending_interaction_outranks_the_persisted_turn_outcome() {
        let awaiting: HashSet<String> = HashSet::from(["live".to_owned()]);
        assert_eq!(
            session_attention("live", Some(SessionAttention::Failed), &awaiting),
            Some(protocol::SessionAttentionKind::AwaitingInput)
        );
        assert_eq!(
            session_attention("old", Some(SessionAttention::Blocked), &awaiting),
            Some(protocol::SessionAttentionKind::Blocked)
        );
        assert_eq!(
            session_attention("old", Some(SessionAttention::Failed), &awaiting),
            Some(protocol::SessionAttentionKind::Failed)
        );
        assert_eq!(session_attention("old", None, &awaiting), None);
    }
}
