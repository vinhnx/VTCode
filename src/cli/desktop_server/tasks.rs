//! Requests about one piece of running work: move the foreground command to the
//! background, stop one background task, or message one agent.
//!
//! They act on the runloop's published handles instead of its event queue,
//! which it reads only between turns, and these are asked for during one.

use super::*;
use crate::agent::runloop::unified::stop_requests;
use vtcode_core::subagents::SendInputRequest;
use vtcode_core::tools::exec_session::BackgroundShortcutResult;

/// The stop slot of the selected session's live runtime.
async fn selected_runtime(context: &ServiceContext, session_id: &str) -> Result<StopHandleSlot> {
    let state = context.state.lock().await;
    if state.session_id.as_deref() != Some(session_id) {
        bail!("session is not selected");
    }
    let runtime = state
        .runtime
        .as_ref()
        .ok_or_else(|| anyhow!("selected session is not running"))?;
    if runtime.input.is_closed() {
        bail!("selected session runtime has stopped");
    }
    Ok(runtime.stop.clone())
}

fn check_task_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > protocol::MAX_SUBAGENT_LABEL_BYTES {
        bail!("invalid task id");
    }
    Ok(())
}

/// `session/exec/background`: the wait loop of the running command picks the
/// request up at once, as it does for the terminal's own shortcut.
pub(super) async fn background_foreground(
    context: &ServiceContext,
    params: protocol::SessionIdParams,
) -> Result<protocol::ExecBackgroundResult> {
    let stop = selected_runtime(context, &params.session_id).await?;
    // No manager yet means no command yet.
    let requested = stop_requests::host_exec_sessions(&stop).and_then(|sessions| {
        let requested = sessions.request_foreground_background();
        // The terminal reads this outcome from its event queue. Left behind, it
        // would answer the next request instead of this one.
        let _answered_here = sessions.take_background_shortcut_result();
        requested
    });
    Ok(protocol::ExecBackgroundResult {
        session_id: params.session_id,
        outcome: match requested {
            Some(BackgroundShortcutResult::Requested) => protocol::ExecBackgroundOutcome::Requested,
            Some(BackgroundShortcutResult::AtCapacity) => protocol::ExecBackgroundOutcome::AtCapacity,
            None => protocol::ExecBackgroundOutcome::NoForeground,
        },
    })
}

/// `session/task/stop`. Commands and delegated agents belong to the selected
/// session alone, so another session's id is unknown and fails. A command is
/// also known by the call that started it: one that still runs in the
/// foreground is on no list, and stopping it leaves the turn running.
pub(super) async fn stop(
    context: &ServiceContext,
    params: protocol::TaskStopParams,
) -> Result<protocol::TaskActionResult> {
    check_task_id(&params.task_id)?;
    let stop = selected_runtime(context, &params.session_id).await?;
    let registry = stop_requests::host_exec_registry(&stop).ok_or_else(|| anyhow!("task not found"))?;
    let (id, kind) = (params.task_id.clone(), params.kind);
    // A task of its own: giving up on the answer must not abandon a tree of
    // agents half closed.
    let ended = tokio::spawn(async move {
        let controller = || {
            registry
                .subagent_controller()
                .ok_or_else(|| anyhow!("agents are not available in this session"))
        };
        match kind {
            protocol::SubagentKind::ExecSession => {
                if registry.stop_command_of_call_and_observe_cleanup(&id).await? {
                    return Ok(());
                }
                registry.stop_background_exec_session_and_observe_cleanup(&id).await
            }
            protocol::SubagentKind::Delegated => controller()?.stop_by_user(&id).await.map(drop),
            protocol::SubagentKind::Background => controller()?.close_background(&id).await.map(drop),
        }
    });
    timeout(cancel::ESCALATION_KILL_TIMEOUT, ended)
        .await
        .map_err(|_elapsed| anyhow!("the task is still stopping"))???;
    Ok(protocol::TaskActionResult {
        session_id: params.session_id,
        task_id: params.task_id,
    })
}

/// `session/subagent/message`. The controller decides whether the agent can
/// still take one.
pub(super) async fn message_agent(
    context: &ServiceContext,
    params: protocol::SubagentMessageParams,
) -> Result<protocol::TaskActionResult> {
    check_task_id(&params.agent_id)?;
    if params.message.trim().is_empty() || params.message.len() > protocol::MAX_SUBAGENT_MESSAGE_BYTES {
        bail!("a message must have text and at most {} bytes", protocol::MAX_SUBAGENT_MESSAGE_BYTES);
    }
    let stop = selected_runtime(context, &params.session_id).await?;
    let controller = stop_requests::host_exec_registry(&stop)
        .and_then(|registry| registry.subagent_controller())
        .ok_or_else(|| anyhow!("agents are not available in this session"))?;
    let _delivered = controller
        .send_input(SendInputRequest::to(params.agent_id.as_str(), params.message))
        .await?;
    Ok(protocol::TaskActionResult {
        session_id: params.session_id,
        task_id: params.agent_id,
    })
}
