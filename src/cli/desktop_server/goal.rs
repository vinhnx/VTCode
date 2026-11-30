//! Quiet `/goal` execution for desktop clients.
//!
//! Typed slash commands submitted as turns would wedge: a non-turn slash
//! produces no terminal turn event, so the client's pending turn never
//! resolves. `goal/execute` instead applies the shared runloop core directly
//! to the published tracker and returns render lines plus the fresh snapshot;
//! a `submit` prompt starts a real turn when set.

use super::*;
use vtcode_desktop_protocol::slash_command::{GoalSlashCommandParseError, parse_goal_slash_command};

use crate::agent::runloop::unified::stop_requests;
use crate::agent::runloop::unified::turn::session::slash_commands::{GoalOverrideConsent, commit_goal_command};

/// Freeze an Active goal as soon as a stop is accepted, without waiting for
/// the turn tail or a cancellation watchdog. The try-locked helper skips a
/// contended tracker; the turn-tail observation repeats the pause.
pub(super) fn pause_goal_at_stop(goal: stop_requests::HostGoalHandles) {
    crate::agent::runloop::unified::turn::session::slash_commands::pause_goal_at_turn_stop(
        &goal.tracker,
        goal.token_total.load(std::sync::atomic::Ordering::Relaxed),
        goal.emitter.as_ref(),
    );
}

/// Identity bound for session ids, mirroring turn undo.
const MAX_ID_BYTES: usize = 256;
/// Argument bound after `/goal`.
const MAX_GOAL_ARGS_BYTES: usize = 8 * 1024;

pub(super) async fn handle_goal_execute(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    let params: protocol::GoalExecuteParams = parse_params(&request.params)?;
    if params.session_id.is_empty() || params.session_id.len() > MAX_ID_BYTES {
        bail!("invalid goal command identity");
    }
    if params.args.len() > MAX_GOAL_ARGS_BYTES {
        bail!("goal command arguments are too long");
    }
    let goal = {
        let state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("goal commands are only available for the selected session");
        }
        let runtime = state
            .runtime
            .as_ref()
            .ok_or_else(|| anyhow!("selected session is not running"))?;
        stop_requests::host_goal_handles(&runtime.stop).ok_or_else(|| anyhow!("session is still starting"))?
    };
    let command = match parse_goal_slash_command(&params.args) {
        Ok(command) => command,
        Err(GoalSlashCommandParseError::InvalidBudget) => {
            bail!("invalid budget: expected /goal budget [<tokens>|0 to clear]");
        }
    };
    let mut guard = goal.tracker.lock().await;
    let session_tokens = goal.token_total.load(std::sync::atomic::Ordering::Relaxed);
    let consent = if params.override_confirmed {
        GoalOverrideConsent::Confirmed
    } else {
        GoalOverrideConsent::Unconfirmed
    };
    if matches!(command, vtcode_desktop_protocol::slash_command::GoalSlashCommand::Set { .. }) {
        // Bind the attestation to the goal the user actually saw. A stale
        // confirm must never replace a different goal that arrived meanwhile.
        if consent == GoalOverrideConsent::Confirmed
            && let Some(current_id) = guard.goal_id()
            && params.override_goal_id.as_deref() != Some(current_id)
        {
            bail!("the confirmed goal changed; read the current goal and confirm again");
        }
    }
    let effect = commit_goal_command(&mut guard, &command, session_tokens, consent)?;
    if effect.mutated {
        if let Some(emitter) = &goal.emitter
            && let Err(err) = emitter.emit(guard.to_goal_updated_event())
        {
            tracing::warn!("goal event emit failed: {err:#}");
        }
    }
    let snapshot = guard.goal_snapshot();
    drop(guard);
    let lines = effect.lines;

    let result = protocol::GoalExecuteResult {
        session_id: params.session_id,
        lines: lines.into_iter().map(|(_, line)| line).collect(),
        mutated: effect.mutated,
        submit: effect.submit,
        goal: snapshot,
    };
    Ok((serde_json::to_value(result)?, false))
}
