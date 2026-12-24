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
        display_label: match entry.kind {
            LocalAgentKind::ExecSession => command_title(&entry.display_label),
            LocalAgentKind::Delegated | LocalAgentKind::Background => entry.display_label.clone(),
        },
        agent_name: entry.agent_name.clone(),
        color: entry.color.clone(),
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
        started_at_ms: entry.started_at,
    }
}

/// A session's label joins its argv, so a command started through the shell
/// reads `/bin/zsh -c make test`. The conversation shows `make test`; so does
/// the task list.
fn command_title(label: &str) -> String {
    let argv: Vec<String> = label.splitn(3, ' ').map(str::to_owned).collect();
    match vtcode_core::command_safety::shell_parser::shell_inline_script(&argv) {
        Some(script) if argv.len() == 3 && script == argv[2] => script.to_owned(),
        _ => label.to_owned(),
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
    if !session_listing_matches_workspace(&listing, &context.workspace) {
        bail!("subagent session belongs to a different workspace");
    }
    let messages = &listing.snapshot.messages;
    if params.before_index.is_some_and(|before| before > messages.len()) {
        bail!("subagent history cursor is out of range");
    }
    let mut page = restored_history_page(messages, params.before_index, params.limit);
    headline_tool_results(messages, &mut page.messages, &context.workspace);
    hide_harness_prompts(messages, &mut page.messages);
    Ok(serde_json::to_value(protocol::SessionHistoryPage {
        session_id: params.child_session_id,
        request_id: params.request_id,
        start_index: page.start_index,
        messages: page.messages,
        has_earlier: page.has_earlier,
    })?)
}

/// Replace each tool result in a child page with the headline of the call
/// that produced it (`Read Cargo.toml`, `Ran cargo check`), so the viewer
/// shows what the child did, not raw tool output. A result whose call is not
/// in the archive is blanked; the viewer skips empty rows.
pub(super) fn headline_tool_results(
    archived: &[vtcode_core::utils::session_archive::SessionMessage],
    messages: &mut [protocol::SessionHistoryMessage],
    workspace: &Path,
) {
    use vtcode_core::llm::provider::MessageRole;
    let calls = archived
        .iter()
        .filter_map(|message| message.tool_calls.as_deref())
        .flatten()
        .filter_map(|call| call.function.as_ref().map(|function| (call.id.as_str(), function)))
        .collect::<std::collections::HashMap<_, _>>();
    for message in messages.iter_mut().filter(|message| !message.hidden) {
        let Some(result) = message
            .archive_index
            .and_then(|index| archived.get(index))
            .filter(|archived| archived.role == MessageRole::Tool)
        else {
            continue;
        };
        let function = result.tool_call_id.as_deref().and_then(|id| calls.get(id.as_str()));
        message.text = function.map_or_else(String::new, |function| {
            let args = function.parsed_arguments().unwrap_or(Value::Null);
            vtcode_commons::tool_headlines::verb_callout_headline(&function.name, &args, Some(workspace))
        });
    }
}

/// Keep only what a child was told: the prompt inside each task frame and
/// input sent to it while it ran. The agent instructions that follow a frame
/// and the harness's own notices also have the user role, and would read as if
/// a person had typed them.
pub(super) fn hide_harness_prompts(
    archived: &[vtcode_core::utils::session_archive::SessionMessage],
    messages: &mut [protocol::SessionHistoryMessage],
) {
    use crate::agent::runloop::unified::turn::{exec_task_description, is_harness_authored_prompt};
    use vtcode_core::llm::provider::MessageRole;
    let user_text = |index: usize| {
        archived
            .get(index)
            .filter(|message| message.role == MessageRole::User)
            .map(|message| (message.content.as_text(), message.metadata.as_deref()))
    };
    let is_frame =
        |index: usize| user_text(index).is_some_and(|(text, _)| exec_task_description(text.trim()).is_some());
    for message in messages.iter_mut().filter(|message| !message.hidden) {
        let Some(index) = message.archive_index else { continue };
        let Some((text, metadata)) = user_text(index) else {
            continue;
        };
        if let Some(prompt) = exec_task_description(text.trim()) {
            message.text = restore::bounded_text_projection(prompt, MAX_RESTORED_MESSAGE_BYTES);
        } else if index.checked_sub(1).is_some_and(is_frame) || is_harness_authored_prompt(text.trim(), metadata) {
            message.hidden = true;
            message.text.clear();
        }
    }
}
