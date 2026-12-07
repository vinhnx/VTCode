//! Desktop view of the CLI local-agents list and read-only child transcripts.
//!
//! The runloop publishes `InlineCommand::SetLocalAgents` from one producer
//! (`refresh_local_agents`) for both the terminal UI and this service, so the
//! desktop Subagents tab and the CLI sidebar never disagree.

use super::*;
use vtcode_ui::tui::app::{LocalAgentEntry, LocalAgentKind, LocalAgentStatus};

/// Project CLI local-agent rows into the bounded wire notification.
pub(super) fn subagents_changed(session_id: &str, entries: &[LocalAgentEntry]) -> protocol::SubagentsChanged {
    protocol::SubagentsChanged::bounded(session_id.to_owned(), entries.iter().map(summary))
}

fn summary(entry: &LocalAgentEntry) -> protocol::SubagentSummary {
    let (state, exit_code) = run_state(entry.status);
    protocol::SubagentSummary {
        id: entry.id.clone(),
        session_id: entry.session_id.clone(),
        display_label: entry.display_label.clone(),
        agent_name: entry.agent_name.clone(),
        kind: match entry.kind {
            LocalAgentKind::Delegated => protocol::SubagentKind::Delegated,
            LocalAgentKind::Background => protocol::SubagentKind::Background,
            LocalAgentKind::ExecSession => protocol::SubagentKind::ExecSession,
        },
        state,
        exit_code,
        summary: entry.summary.clone(),
        preview: entry.preview.clone(),
        updated_at_ms: entry.updated_at,
    }
}

const fn run_state(status: LocalAgentStatus) -> (protocol::SubagentRunState, Option<i32>) {
    use protocol::SubagentRunState as State;
    match status {
        LocalAgentStatus::Queued => (State::Queued, None),
        LocalAgentStatus::Starting => (State::Starting, None),
        LocalAgentStatus::Running => (State::Running, None),
        LocalAgentStatus::Waiting => (State::Waiting, None),
        LocalAgentStatus::Completed => (State::Completed, None),
        LocalAgentStatus::Failed => (State::Failed, None),
        LocalAgentStatus::Closed => (State::Closed, None),
        LocalAgentStatus::Stopped => (State::Stopped, None),
        LocalAgentStatus::Error => (State::Error, None),
        LocalAgentStatus::Exited { code } => (State::Exited, code),
        LocalAgentStatus::Unknown => (State::Unknown, None),
    }
}

/// `session/subagent/history`: one page of a child transcript, read-only.
///
/// Fails closed unless the child archive records the selected session as its
/// parent and lives in this workspace; it never starts or resumes a runtime.
pub(super) async fn read_history(context: &ServiceContext, params: protocol::SubagentHistoryParams) -> Result<Value> {
    if params.request_id.is_empty() || params.request_id.len() > 128 {
        bail!("invalid subagent history request identity");
    }
    if params.limit == 0 || params.limit > protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES {
        bail!("invalid subagent history page size");
    }
    if params.child_session_id.is_empty() || params.child_session_id.len() > protocol::MAX_SUBAGENT_LABEL_BYTES {
        bail!("invalid subagent session id");
    }
    let selected_id = context.state.lock().await.session_id.clone();
    if selected_id.as_deref() != Some(params.session_id.as_str()) {
        bail!("session is not selected");
    }
    let listing = find_session_by_identifier(&params.child_session_id)
        .await?
        .ok_or_else(|| anyhow!("subagent transcript is not available yet"))?;
    if listing.snapshot.metadata.parent_session_id.as_deref() != Some(params.session_id.as_str()) {
        bail!("session is not a subagent of the selected session");
    }
    if !listing_matches_workspace(&listing, &context.workspace) {
        bail!("subagent session belongs to a different workspace");
    }
    let messages = &listing.snapshot.messages;
    if params.before_index.is_some_and(|before| before > messages.len()) {
        bail!("subagent history cursor is out of range");
    }
    let page = restored_history_page(messages, params.before_index, params.limit);
    Ok(serde_json::to_value(protocol::SessionHistoryPage {
        session_id: params.child_session_id,
        request_id: params.request_id,
        start_index: page.start_index,
        messages: page.messages,
        has_earlier: page.has_earlier,
    })?)
}
