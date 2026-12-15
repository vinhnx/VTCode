//! `/goal` slash command: thread goal loop controls.
//!
//! Shared command application ([`apply_goal_command`], fully unit-tested below)
//! plus the thin async handler ([`handle_goal_command`]) that locks the shared
//! tracker, persists, emits `goal.updated`, and renders status lines.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use tokio::sync::Mutex;

use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use vtcode_core::exec::events::goal::GoalState;
use vtcode_desktop_protocol::slash_command::{GOAL_SLASH_HELP, GoalSlashCommand};
use vtcode_memory::{GoalPauseReason, GoalStatus, GoalTracker};
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::InlineListSelection;

use super::{SlashCommandContext, SlashCommandControl};

/// Shareable handle to the session's loop-lived goal tracker.
pub(crate) type SharedGoalTracker = Arc<Mutex<GoalTracker>>;

/// First-line sentinel that completes the goal at the turn boundary.
pub(crate) const GOAL_ACHIEVED_MARKER: &str = "GOAL ACHIEVED:";
/// First-line sentinel that blocks the goal (needs a human, an external
/// system, or a user decision) at the turn boundary.
pub(crate) const GOAL_BLOCKED_MARKER: &str = "GOAL BLOCKED:";
/// Stop contract taught to the model in every goal (re)start prompt: the
/// [`GOAL_ACHIEVED_MARKER`] and [`GOAL_BLOCKED_MARKER`] first-line sentinels
/// the turn-boundary gate accepts. Shared by `Set`, `Resume`, and the
/// auto-continue follow-up so all three teach one vocabulary. Open-ended
/// objectives must still end: "no further high-value work" counts as achieved.
pub(crate) const GOAL_COMPLETION_CONTRACT: &str = "If the goal is fully achieved and verified against current evidence, or an open-ended objective has no further high-value work left, end your turn without further tool calls and with a final message whose first line is exactly \"GOAL ACHIEVED:\" followed by a one-line summary. If the remaining work needs a human, an external system, or a user decision, end your turn with a final message whose first line is exactly \"GOAL BLOCKED:\" followed by what is needed; do not keep reporting the same remaining work.";
const GOAL_ACTIVATION_LABEL: &str = "\n\nGoal activation ID: ";
pub(crate) const GOAL_CONFIRM_REPLACE_ACTION: &str = "goal:confirm-replace";
pub(crate) const GOAL_CANCEL_REPLACE_ACTION: &str = "goal:cancel-replace";

fn goal_start_prompt(tracker: &GoalTracker, prompt: &str) -> Option<String> {
    let activation_id = tracker.active_activation_id()?;
    Some(format!("{prompt}\n\n{GOAL_COMPLETION_CONTRACT}{GOAL_ACTIVATION_LABEL}{activation_id}"))
}

/// Read the activation bound to an explicit goal prompt.
pub(crate) fn goal_prompt_activation(input: &str) -> Option<uuid::Uuid> {
    let (body, suffix) = input.trim_end().rsplit_once(GOAL_ACTIVATION_LABEL)?;
    body.ends_with(GOAL_COMPLETION_CONTRACT)
        .then(|| uuid::Uuid::parse_str(suffix).ok())
        .flatten()
}

/// Bind completion evidence to a goal started or continued by this input.
pub(crate) fn goal_activation_for_input(tracker: &GoalTracker, input: &str) -> Option<uuid::Uuid> {
    let active = tracker.active_activation_id()?;
    if let Some(id) = goal_prompt_activation(input) {
        return (id == active).then_some(active);
    }
    // Older explicit prompts had no activation identity.
    (!input.trim_end().ends_with(GOAL_COMPLETION_CONTRACT)).then_some(active)
}

/// Whether an explicit goal activation prompt still belongs to the live goal.
/// Ordinary follow-up text has no activation binding and remains admissible.
pub(crate) fn goal_activation_is_current(tracker: &GoalTracker, input: &str) -> bool {
    goal_prompt_activation(input).is_none_or(|activation| tracker.active_activation_id() == Some(activation))
}

/// Stable opening of the machine-queued goal auto-continue follow-up.
/// Shared with `is_internal_harness_follow_up` so goal turns preserve
/// recovery budgets instead of reading as fresh user requests. Deliberately
/// distinct from the user-initiated Resume prompt (`Continue working toward
/// the goal: ...`), which stays a user boundary.
pub(crate) const GOAL_AUTO_CONTINUE_PREFIX: &str = "Continue working toward the active thread goal: ";

/// Render lines plus whether the tracker mutated (persist + emit when true).
pub(crate) struct GoalCommandEffect {
    /// Lines to render, in order.
    pub lines: Vec<(MessageStyle, String)>,
    /// Whether the tracker changed and must be persisted and emitted.
    pub mutated: bool,
    /// Turn prompt to submit after rendering (`Set` starts work on the
    /// objective; successful `Resume` continues it; otherwise `None`).
    pub submit: Option<String>,
}

/// Apply a parsed `/goal` command to the tracker.
pub(crate) fn apply_goal_command(
    tracker: &mut GoalTracker,
    command: &GoalSlashCommand,
    session_tokens: i64,
) -> GoalCommandEffect {
    tracker.record_token_observation(session_tokens);
    match command {
        GoalSlashCommand::Status => effect(status_lines(tracker), false),
        GoalSlashCommand::Set { objective } => {
            let replaced = tracker.has_goal();
            tracker.create_goal(
                format!("goal-{}", uuid::Uuid::new_v4()),
                objective.clone(),
                None,
                session_tokens,
                chrono::Utc::now().to_rfc3339(),
            );
            let mut lines = if replaced {
                vec![(MessageStyle::Info, "Replaced previous goal.".to_string())]
            } else {
                Vec::new()
            };
            lines.push((MessageStyle::Info, format!("Goal set: {objective}")));
            lines.extend(status_lines(tracker));
            GoalCommandEffect {
                lines,
                mutated: true,
                submit: goal_start_prompt(tracker, objective),
            }
        }
        GoalSlashCommand::Pause => {
            if tracker.pause(GoalPauseReason::User) {
                let mut lines = vec![(MessageStyle::Info, "Goal paused.".to_string())];
                lines.extend(status_lines(tracker));
                effect(lines, true)
            } else if !tracker.has_goal() {
                effect(no_goal_lines(), false)
            } else {
                let status = tracker.status().map(|s| s.display_name()).unwrap_or("unknown");
                effect(vec![(MessageStyle::Info, format!("Goal is already {status}."))], false)
            }
        }
        GoalSlashCommand::Resume => {
            if tracker.resume() {
                if tracker.enforce_budget() {
                    return effect(status_lines(tracker), true);
                }
                let mut lines = vec![(MessageStyle::Info, "Goal resumed.".to_string())];
                lines.extend(status_lines(tracker));
                let objective = tracker.objective().unwrap_or_default();
                let submit = goal_start_prompt(tracker, &format!("Continue working toward the goal: \"{objective}\"."));
                GoalCommandEffect { lines, mutated: true, submit }
            } else if !tracker.has_goal() {
                effect(no_goal_lines(), false)
            } else {
                match tracker.status().map(|s| s.display_name()) {
                    Some("Active") => effect(vec![(MessageStyle::Info, "Goal is already active.".to_string())], false),
                    Some("Complete") => {
                        effect(vec![(MessageStyle::Info, "Goal is already complete.".to_string())], false)
                    }
                    Some("Budget limited") => effect(
                        vec![(MessageStyle::Info, "Goal hit its budget; clear it or set a new goal.".to_string())],
                        false,
                    ),
                    _ => effect(vec![(MessageStyle::Info, "Goal cannot resume.".to_string())], false),
                }
            }
        }
        GoalSlashCommand::Clear => {
            if !tracker.has_goal() {
                return effect(no_goal_lines(), false);
            }
            tracker.clear();
            effect(vec![(MessageStyle::Info, "Goal cleared.".to_string())], true)
        }
        GoalSlashCommand::Budget { limit } => {
            if !tracker.has_goal() {
                return effect(no_goal_lines(), false);
            }
            match limit {
                None => effect(budget_lines(tracker), false),
                Some(0) => {
                    tracker.set_token_budget(None);
                    effect(vec![(MessageStyle::Info, "Budget cleared.".to_string())], true)
                }
                Some(cap) => {
                    tracker.set_token_budget(Some(*cap));
                    tracker.enforce_budget();
                    let mut lines = vec![(MessageStyle::Info, format!("Budget set: {cap} tokens."))];
                    lines.extend(status_lines(tracker));
                    effect(lines, true)
                }
            }
        }
        GoalSlashCommand::Edit => match tracker.objective() {
            Some(objective) => effect(
                vec![
                    (MessageStyle::Info, format!("Current objective: {objective}")),
                    (MessageStyle::Info, "Use \"/goal <new objective>\" to replace it.".to_string()),
                ],
                false,
            ),
            None => effect(no_goal_lines(), false),
        },
    }
}

/// Explicit user attestation for replacing an unfinished goal.
///
/// Raw slash/RPC input starts unconfirmed; only a surface that actually
/// presented a confirmation passes [`Self::Confirmed`]. The shared command
/// core refuses an unconfirmed replacement so no client can bypass the gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoalOverrideConsent {
    /// No confirmation was presented to the user.
    Unconfirmed,
    /// The user explicitly approved replacing the unfinished goal.
    Confirmed,
}

/// Whether applying `Set` would discard a goal that is still being pursued.
///
/// The wire `Paused` state covers every resumable pause reason. `Blocked`,
/// `Complete`, and `BudgetLimited` are deliberately excluded: they are
/// terminal-looking to users and can be replaced without a prompt.
#[must_use]
pub(crate) fn goal_replacement_needs_confirmation(tracker: &GoalTracker) -> bool {
    tracker
        .goal_snapshot()
        .is_some_and(|snapshot| matches!(snapshot.state, GoalState::Active | GoalState::Paused))
}

/// Apply an explicit command, retaining the live state if persistence fails.
///
/// # Errors
/// Returns an error when replacing an unfinished goal without user consent,
/// or when the goal snapshot cannot be persisted.
pub(crate) fn commit_goal_command(
    tracker: &mut GoalTracker,
    command: &GoalSlashCommand,
    session_tokens: i64,
    consent: GoalOverrideConsent,
) -> Result<GoalCommandEffect> {
    if consent == GoalOverrideConsent::Unconfirmed
        && matches!(command, GoalSlashCommand::Set { .. })
        && goal_replacement_needs_confirmation(tracker)
    {
        bail!("an unfinished goal is active; confirm the replacement or clear it with `/goal clear` first");
    }
    if matches!(
        command,
        GoalSlashCommand::Status | GoalSlashCommand::Edit | GoalSlashCommand::Budget { limit: None }
    ) {
        return Ok(apply_goal_command(tracker, command, session_tokens));
    }
    let mut staged = tracker.clone();
    let effect = apply_goal_command(&mut staged, command, session_tokens);
    if effect.mutated {
        tracker.commit(staged).context("goal snapshot persist failed")?;
    }
    Ok(effect)
}

fn effect(lines: Vec<(MessageStyle, String)>, mutated: bool) -> GoalCommandEffect {
    GoalCommandEffect { lines, mutated, submit: None }
}

/// One-line TUI indicator for the goal loop, printed once per turn boundary
/// while a goal is active or paused. Terminal states return `None`: their
/// transitions already printed.
#[must_use]
pub(crate) fn goal_indicator_line(tracker: &GoalTracker) -> Option<String> {
    let snapshot = tracker.goal_snapshot()?;
    use vtcode_core::exec::events::goal::GoalState;
    let label = match snapshot.state {
        GoalState::Active => "Pursuing goal",
        GoalState::Paused | GoalState::Unknown => "Paused goal",
        GoalState::Complete | GoalState::Blocked | GoalState::BudgetLimited => return None,
    };
    Some(format!("[i] {label}: {} ({})", snapshot.objective, snapshot.elapsed_label()))
}

fn no_goal_lines() -> Vec<(MessageStyle, String)> {
    vec![
        (MessageStyle::Info, "No thread goal.".to_string()),
        (MessageStyle::Info, GOAL_SLASH_HELP.to_string()),
    ]
}

fn budget_lines(tracker: &GoalTracker) -> Vec<(MessageStyle, String)> {
    match tracker.goal_snapshot() {
        Some(snapshot) => match snapshot.token_budget {
            Some(_) => {
                vec![(MessageStyle::Info, format!("Budget: {} used.", snapshot.tokens_label()))]
            }
            None => {
                vec![(MessageStyle::Info, format!("No budget set ({} tokens used).", snapshot.tokens_used))]
            }
        },
        None => no_goal_lines(),
    }
}

fn status_lines(tracker: &GoalTracker) -> Vec<(MessageStyle, String)> {
    let (Some(status), Some(snapshot)) = (tracker.status(), tracker.goal_snapshot()) else {
        return no_goal_lines();
    };
    let checkmark = if status == GoalStatus::Complete { "✓ " } else { "" };
    let mut lines =
        vec![(MessageStyle::Info, format!("Goal {checkmark}[{}]: {}", status.display_name(), snapshot.objective))];
    let mut usage = format!("Elapsed {} · {}", snapshot.elapsed_label(), snapshot.tokens_label());
    if let Some(turns) = snapshot.continuation_label() {
        usage.push_str(&format!(" · automatic {turns}"));
    }
    lines.push((MessageStyle::Info, usage));
    if let Some(message) = &snapshot.pause_message {
        lines.push((MessageStyle::Info, format!("Note: {message}")));
    }
    lines
}

/// Ask the user before discarding a goal that is still being pursued.
///
/// Mirrors `confirm_delete_agent`: a two-option list modal with Cancel
/// preselected, so Enter and Escape both preserve the current goal. When no
/// selection UI is available (headless), this fails closed.
async fn confirm_goal_replacement(ctx: &mut SlashCommandContext<'_>, command: &GoalSlashCommand) -> Result<bool> {
    if !super::ui::ensure_selection_ui_available(ctx, "replace an unfinished goal")? {
        return Ok(false);
    }
    // The desktop service runs the shared runloop without inline UI. Parking
    // a modal there would wedge the turn waiting for a selection nobody can
    // make, so fail closed with a text path to the same outcome.
    if !ctx.renderer.supports_inline_ui() {
        ctx.renderer.line(
            MessageStyle::Info,
            "Replacing an unfinished goal needs inline UI confirmation; run `/goal clear` first, then set the new goal.",
        )?;
        return Ok(false);
    }
    let current = {
        let tracker = ctx.goal_tracker.lock().await;
        tracker.objective().unwrap_or("(no objective)").to_string()
    };
    present_goal_replacement_modal(ctx.handle, &current, command)?;
    let Some(selection) = super::ui::wait_for_list_modal_selection(ctx).await else {
        return Ok(false);
    };
    Ok(matches!(selection, InlineListSelection::ConfigAction(action) if action == GOAL_CONFIRM_REPLACE_ACTION))
}

/// Present the shared replacement confirmation used by idle and busy `/goal`.
pub(crate) fn present_goal_replacement_modal(
    handle: &vtcode_ui::tui::app::InlineHandle,
    current: &str,
    command: &GoalSlashCommand,
) -> Result<()> {
    let GoalSlashCommand::Set { objective } = command else {
        return Ok(());
    };
    handle.show_list_modal(
        "Replace unfinished goal?".to_string(),
        vec![
            format!("Current goal: {current}"),
            format!("New goal: {objective}"),
            "The current goal is still being pursued; its progress will be lost.".to_string(),
        ],
        vec![
            ui_list::action(
                "Replace goal",
                "Clear the current goal and start the new one".to_string(),
                Some("Confirm".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(GOAL_CONFIRM_REPLACE_ACTION.to_string())),
            )
            .with_search_value("confirm replace".to_string()),
            ui_list::action(
                "Cancel",
                "Keep the current goal".to_string(),
                None,
                Tone::Neutral,
                Some(InlineListSelection::ConfigAction(GOAL_CANCEL_REPLACE_ACTION.to_string())),
            )
            .with_search_value("cancel".to_string()),
        ],
        Some(InlineListSelection::ConfigAction(GOAL_CANCEL_REPLACE_ACTION.to_string())),
        None,
    );
    Ok(())
}

/// Execute `/goal`: confirm a replacement when needed, then lock the shared
/// tracker, apply, persist, emit, and render.
pub(crate) async fn handle_goal_command(
    mut ctx: SlashCommandContext<'_>,
    command: GoalSlashCommand,
) -> Result<SlashCommandControl> {
    let needs_confirmation = {
        let tracker = ctx.goal_tracker.lock().await;
        matches!(command, GoalSlashCommand::Set { .. }) && goal_replacement_needs_confirmation(&tracker)
    };
    let consent = if needs_confirmation && !confirm_goal_replacement(&mut ctx, &command).await? {
        ctx.renderer.line(MessageStyle::Info, "Goal unchanged.")?;
        return Ok(SlashCommandControl::Continue);
    } else if needs_confirmation {
        GoalOverrideConsent::Confirmed
    } else {
        GoalOverrideConsent::Unconfirmed
    };

    // Sample usage after any confirmation wait so tokens produced while the
    // prompt was open are still charged to the goal being replaced.
    let session_tokens = ctx.session_stats.total_tokens_i64();
    let mut tracker = ctx.goal_tracker.lock().await;
    let effect = match commit_goal_command(&mut tracker, &command, session_tokens, consent) {
        Ok(effect) => effect,
        Err(err) => {
            drop(tracker);
            ctx.renderer
                .line(MessageStyle::Error, &format!("Could not apply goal: {err:#}"))?;
            return Ok(SlashCommandControl::Continue);
        }
    };
    let mut extra = Vec::new();
    if effect.mutated {
        if let Some(emitter) = ctx.harness_emitter
            && let Err(err) = emitter.emit(tracker.to_goal_updated_event())
        {
            extra.push((MessageStyle::Error, format!("Could not emit goal event: {err:#}")));
        }
    }
    drop(tracker);
    for (style, line) in effect.lines.into_iter().chain(extra) {
        ctx.renderer.line(style, &line)?;
    }
    if let Some(prompt) = effect.submit {
        return Ok(SlashCommandControl::SubmitPrompt(prompt));
    }
    Ok(SlashCommandControl::Continue)
}

/// Pause message left on the goal when its driving session ends.
const SESSION_END_PAUSE_MESSAGE: &str = "Session ended; resume to continue.";

/// Pause an Active goal, persist the snapshot, and publish the transition.
///
/// Non-Active goals and lock contention fail closed (`false`): the turn-tail
/// observation (or restore, at session start) handles the goal later. The
/// token cursor is recorded while the goal is still Active so usage already
/// produced by the interrupted turn is charged before the timer freezes.
pub(crate) fn pause_goal_for_stop(
    tracker: &SharedGoalTracker,
    session_tokens: i64,
    emitter: Option<&HarnessEventEmitter>,
    reason: GoalPauseReason,
    message: &str,
) -> bool {
    let Ok(mut guard) = tracker.try_lock() else {
        return false;
    };
    guard.record_token_observation(session_tokens);
    if !guard.pause_with_message(reason, message.to_string()) {
        return false;
    }
    if let Err(err) = guard.persist() {
        tracing::warn!("goal snapshot persist failed: {err:#}");
    }
    if let Some(emitter) = emitter
        && let Err(err) = emitter.emit(guard.to_goal_updated_event())
    {
        tracing::warn!("goal event emit failed: {err:#}");
    }
    true
}

/// Pause an Active goal at session teardown so neither the persisted
/// snapshot nor the live UI claims a dead session is still pursuing it.
pub(crate) fn pause_goal_at_session_end(
    tracker: &SharedGoalTracker,
    session_tokens: i64,
    emitter: Option<&HarnessEventEmitter>,
) -> bool {
    pause_goal_for_stop(tracker, session_tokens, emitter, GoalPauseReason::SessionEnd, SESSION_END_PAUSE_MESSAGE)
}

/// Pause note left on a goal whose driving turn was stopped or interrupted.
pub(crate) const TURN_STOP_PAUSE_MESSAGE: &str = "Turn stopped; resume to continue.";

/// Freeze a goal immediately when the user stops its driving turn, before a
/// slow cancellation escalation can finish. The turn-tail observation repeats
/// the pause idempotently if this fast path loses a lock race.
pub(crate) fn pause_goal_at_turn_stop(
    tracker: &SharedGoalTracker,
    session_tokens: i64,
    emitter: Option<&HarnessEventEmitter>,
) -> bool {
    pause_goal_for_stop(tracker, session_tokens, emitter, GoalPauseReason::TurnStopped, TURN_STOP_PAUSE_MESSAGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_goal_prompt_is_bound_even_when_the_same_objective_is_set_twice() {
        let (_dir, mut tracker) = test_tracker();
        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        let first = apply_goal_command(&mut tracker, &set, 0).submit.unwrap();
        let first_id = goal_prompt_activation(&first).unwrap();
        assert_eq!(goal_activation_for_input(&tracker, &first), Some(first_id));
        let second = apply_goal_command(&mut tracker, &set, 8).submit.unwrap();
        let second_id = goal_prompt_activation(&second).unwrap();
        assert_ne!(second_id, first_id);
        assert_eq!(goal_activation_for_input(&tracker, &first), None);
        assert_eq!(goal_activation_for_input(&tracker, &second), Some(second_id));
        assert_eq!(goal_activation_for_input(&tracker, "regular user input"), Some(second_id));
    }

    fn test_tracker() -> (tempfile::TempDir, GoalTracker) {
        let dir = tempfile::tempdir().unwrap();
        let tracker = GoalTracker::new(dir.path().join("session-1"));
        (dir, tracker)
    }

    fn texts(effect: &GoalCommandEffect) -> Vec<&str> {
        effect.lines.iter().map(|(_, line)| line.as_str()).collect()
    }

    #[test]
    fn status_without_goal_shows_help_and_does_not_mutate() {
        let (_dir, mut tracker) = test_tracker();
        let effect = apply_goal_command(&mut tracker, &GoalSlashCommand::Status, 0);
        assert!(!effect.mutated);
        let lines = texts(&effect);
        assert!(lines.iter().any(|l| l.contains("No thread goal")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("/goal")), "{lines:?}");
    }

    #[test]
    fn set_creates_goal_and_second_set_reports_replacement() {
        let (_dir, mut tracker) = test_tracker();
        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        let first = apply_goal_command(&mut tracker, &set, 100);
        assert!(first.mutated);
        assert!(texts(&first).iter().any(|l| l.contains("Goal set: Ship it")));
        assert!(!texts(&first).iter().any(|l| l.contains("Replaced")));
        let submit = first.submit.as_deref().expect("Set must submit a turn");
        assert!(submit.starts_with("Ship it"), "submit must lead with the objective: {submit}");
        assert!(
            submit.contains("GOAL ACHIEVED:"),
            "submit must teach the completion contract from the first turn: {submit}"
        );

        let first_id = tracker.goal_id().unwrap().to_owned();
        let second = apply_goal_command(&mut tracker, &set, 200);
        assert_ne!(tracker.goal_id(), Some(first_id.as_str()));
        assert!(second.mutated);
        assert!(texts(&second).iter().any(|l| l.contains("Replaced previous goal")));
    }

    #[test]
    fn replacement_confirmation_gate_distinguishes_unfinished_from_terminal_goals() {
        let (_dir, mut tracker) = test_tracker();
        let replacement = GoalSlashCommand::Set { objective: "Write docs".into() };
        let unconfirmed = GoalOverrideConsent::Unconfirmed;
        let confirmed = GoalOverrideConsent::Confirmed;

        // No goal: there is nothing to override.
        assert!(!goal_replacement_needs_confirmation(&tracker));
        assert!(commit_goal_command(&mut tracker, &replacement, 0, unconfirmed).unwrap().mutated);
        assert_eq!(tracker.objective(), Some("Write docs"));

        // Active and resumable paused goals both need an attestation, and a
        // refused command must leave the objective and state untouched.
        apply_goal_command(&mut tracker, &GoalSlashCommand::Set { objective: "Ship it".into() }, 0);
        assert!(goal_replacement_needs_confirmation(&tracker));
        let err = commit_goal_command(&mut tracker, &replacement, 0, unconfirmed)
            .err()
            .expect("an active goal must refuse an unconfirmed replacement");
        assert!(err.to_string().contains("confirm"), "{err:#}");
        assert_eq!(tracker.objective(), Some("Ship it"));

        assert!(tracker.pause(GoalPauseReason::User));
        assert!(goal_replacement_needs_confirmation(&tracker));
        assert!(commit_goal_command(&mut tracker, &replacement, 0, unconfirmed).is_err());
        assert_eq!(tracker.objective(), Some("Ship it"));

        let replaced = commit_goal_command(&mut tracker, &replacement, 0, confirmed).unwrap();
        assert!(replaced.mutated);
        assert_eq!(tracker.objective(), Some("Write docs"));
        assert_eq!(tracker.status(), Some(GoalStatus::Active));

        // Blocked, complete, and budget-limited goals read as settled to the
        // user and can be replaced without a prompt.
        assert!(tracker.pause_with_message(GoalPauseReason::ModelBlocked, "missing keys".into()));
        assert_eq!(tracker.goal_snapshot().unwrap().state, GoalState::Blocked);
        assert!(!goal_replacement_needs_confirmation(&tracker));
        assert!(commit_goal_command(&mut tracker, &replacement, 0, unconfirmed).unwrap().mutated);

        assert!(tracker.complete());
        assert!(!goal_replacement_needs_confirmation(&tracker));
        assert!(commit_goal_command(&mut tracker, &replacement, 0, unconfirmed).unwrap().mutated);

        assert!(tracker.budget_limit());
        assert!(!goal_replacement_needs_confirmation(&tracker));
        assert!(commit_goal_command(&mut tracker, &replacement, 0, unconfirmed).unwrap().mutated);
    }

    #[test]
    fn pause_and_resume_round_trip_with_precise_repeat_messages() {
        let (_dir, mut tracker) = test_tracker();
        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        apply_goal_command(&mut tracker, &set, 0);

        let paused = apply_goal_command(&mut tracker, &GoalSlashCommand::Pause, 0);
        assert!(paused.mutated);
        assert!(texts(&paused).iter().any(|l| l.contains("Goal paused")));

        let repeat = apply_goal_command(&mut tracker, &GoalSlashCommand::Pause, 0);
        assert!(!repeat.mutated);
        assert!(texts(&repeat).iter().any(|l| l.contains("already Paused")), "{:?}", texts(&repeat));

        let resumed = apply_goal_command(&mut tracker, &GoalSlashCommand::Resume, 0);
        assert!(resumed.mutated);
        let submit = resumed
            .submit
            .as_deref()
            .expect("successful Resume must submit a continue prompt");
        assert!(submit.contains("Ship it"), "resume prompt must name the objective: {submit}");
        assert!(submit.contains("GOAL ACHIEVED:"), "resume prompt must re-teach the completion contract: {submit}");

        let repeat = apply_goal_command(&mut tracker, &GoalSlashCommand::Resume, 0);
        assert!(!repeat.mutated);
        assert!(texts(&repeat).iter().any(|l| l.contains("already active")));
        assert!(repeat.submit.is_none(), "failed Resume must not submit");
    }

    #[test]
    fn goal_indicator_line_covers_active_paused_and_terminal() {
        let (_dir, mut tracker) = test_tracker();
        assert_eq!(goal_indicator_line(&tracker), None);

        tracker.create_goal("goal-1".into(), "Ship it".into(), None, 0, "2026-01-01T00:00:00Z".into());
        let active = goal_indicator_line(&tracker).expect("active goal shows");
        assert!(active.starts_with("[i] Pursuing goal: Ship it ("), "{active}");
        assert!(active.ends_with(")"), "{active}");

        assert!(tracker.pause(GoalPauseReason::User));
        let paused = goal_indicator_line(&tracker).expect("paused goal shows");
        assert!(paused.starts_with("[i] Paused goal: Ship it ("), "{paused}");

        assert!(tracker.resume());
        assert!(tracker.complete());
        assert_eq!(goal_indicator_line(&tracker), None, "terminal states stay quiet");
    }

    #[test]
    fn only_set_and_successful_resume_submit_a_turn() {
        let (_dir, mut tracker) = test_tracker();
        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        apply_goal_command(&mut tracker, &set, 0);

        for command in [
            GoalSlashCommand::Status,
            GoalSlashCommand::Pause,
            GoalSlashCommand::Clear,
            GoalSlashCommand::Edit,
        ] {
            let effect = apply_goal_command(&mut tracker, &command, 0);
            assert!(effect.submit.is_none(), "{command:?} must not submit a turn");
        }
    }

    #[test]
    fn resume_terminal_states_explain_instead_of_resuming() {
        let (_dir, mut tracker) = test_tracker();
        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        apply_goal_command(&mut tracker, &set, 0);
        assert!(tracker.budget_limit());

        let effect = apply_goal_command(&mut tracker, &GoalSlashCommand::Resume, 0);
        assert!(!effect.mutated);
        assert!(texts(&effect).iter().any(|l| l.contains("budget")), "{:?}", texts(&effect));
    }

    #[test]
    fn clear_removes_goal_and_second_clear_is_a_noop() {
        let (_dir, mut tracker) = test_tracker();
        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        apply_goal_command(&mut tracker, &set, 0);

        let cleared = apply_goal_command(&mut tracker, &GoalSlashCommand::Clear, 0);
        assert!(cleared.mutated);
        assert!(!tracker.has_goal());

        let repeat = apply_goal_command(&mut tracker, &GoalSlashCommand::Clear, 0);
        assert!(!repeat.mutated);
        assert!(texts(&repeat).iter().any(|l| l.contains("No thread goal")));
    }

    #[test]
    fn budget_shows_sets_and_clears() {
        use vtcode_desktop_protocol::slash_command::GoalSlashCommand;

        let (_dir, mut tracker) = test_tracker();
        let show = GoalSlashCommand::Budget { limit: None };
        let effect = apply_goal_command(&mut tracker, &show, 0);
        assert!(!effect.mutated);
        assert!(texts(&effect).iter().any(|l| l.contains("No thread goal")));

        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        apply_goal_command(&mut tracker, &set, 0);
        let effect = apply_goal_command(&mut tracker, &show, 0);
        assert!(!effect.mutated);
        assert!(texts(&effect).iter().any(|l| l.contains("No budget set")));

        let set_budget = GoalSlashCommand::Budget { limit: Some(100_000) };
        let effect = apply_goal_command(&mut tracker, &set_budget, 0);
        assert!(effect.mutated);
        assert!(texts(&effect).iter().any(|l| l.contains("Budget set: 100000 tokens")));
        assert_eq!(tracker.token_budget(), Some(100_000));

        let clear = GoalSlashCommand::Budget { limit: Some(0) };
        let effect = apply_goal_command(&mut tracker, &clear, 0);
        assert!(effect.mutated);
        assert!(texts(&effect).iter().any(|l| l.contains("Budget cleared")));
        assert_eq!(tracker.token_budget(), None);
    }

    #[test]
    fn edit_shows_objective_or_no_goal() {
        let (_dir, mut tracker) = test_tracker();
        let empty = apply_goal_command(&mut tracker, &GoalSlashCommand::Edit, 0);
        assert!(!empty.mutated);
        assert!(texts(&empty).iter().any(|l| l.contains("No thread goal")));

        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        apply_goal_command(&mut tracker, &set, 0);
        let shown = apply_goal_command(&mut tracker, &GoalSlashCommand::Edit, 0);
        assert!(!shown.mutated);
        assert!(texts(&shown).iter().any(|l| l.contains("Current objective: Ship it")));
    }

    #[tokio::test]
    async fn session_end_pauses_active_goal_persists_and_emits() {
        let dir = tempfile::tempdir().unwrap();
        let tracker: SharedGoalTracker = Arc::new(Mutex::new(GoalTracker::new(dir.path().join("session-1"))));
        tracker
            .lock()
            .await
            .create_goal("goal-1".into(), "Ship it".into(), None, 0, "2026-01-01T00:00:00Z".into());
        let events_path = dir.path().join("events.jsonl");
        let emitter = HarnessEventEmitter::new(events_path.clone()).unwrap();

        assert!(pause_goal_at_session_end(&tracker, 73, Some(&emitter)));
        assert_eq!(tracker.lock().await.status(), Some(GoalStatus::UserPaused));
        assert_eq!(tracker.lock().await.tokens_used(), 73);
        assert_eq!(tracker.lock().await.pause_message(), Some("Session ended; resume to continue."));
        assert!(dir.path().join("session-1").join("goal").join("goal.json").exists(), "teardown pause must persist");
        let log = std::fs::read_to_string(&events_path).unwrap();
        assert!(log.contains("\"goal.updated\""), "teardown pause must emit: {log}");
        assert!(log.contains("\"paused\""), "emit must carry the paused state: {log}");

        assert!(!pause_goal_at_session_end(&tracker, 73, Some(&emitter)), "repeat pause must no-op");
    }

    #[tokio::test]
    async fn session_end_leaves_settled_missing_and_locked_goals_alone() {
        let dir = tempfile::tempdir().unwrap();
        let tracker: SharedGoalTracker = Arc::new(Mutex::new(GoalTracker::new(dir.path().join("session-1"))));
        assert!(!pause_goal_at_session_end(&tracker, 0, None), "no goal must no-op");

        tracker
            .lock()
            .await
            .create_goal("goal-1".into(), "Ship it".into(), None, 0, "2026-01-01T00:00:00Z".into());
        {
            let _held = tracker.lock().await;
            assert!(!pause_goal_at_session_end(&tracker, 0, None), "contended lock must fail closed");
        }

        assert!(tracker.lock().await.complete());
        assert!(!pause_goal_at_session_end(&tracker, 0, None), "complete goal must no-op");
    }

    #[test]
    fn status_lines_show_budget_and_pause_note_only_when_present() {
        let (_dir, mut tracker) = test_tracker();
        let set = GoalSlashCommand::Set { objective: "Ship it".into() };
        let effect = apply_goal_command(&mut tracker, &set, 0);
        assert!(texts(&effect).iter().any(|l| l.contains("Goal [Active]: Ship it")));
        assert!(texts(&effect).iter().any(|l| l.contains("0 tokens") && !l.contains('/')));
        tracker.set_continuation_limit(12);
        assert!(tracker.claim_auto_continue_turn(12).is_some());
        let effect = apply_goal_command(&mut tracker, &GoalSlashCommand::Status, 0);
        assert!(texts(&effect).iter().any(|l| l.ends_with("· automatic turn 1/12")), "{:?}", texts(&effect));

        tracker.pause_with_message(GoalPauseReason::User, "taking a break".into());
        let effect = apply_goal_command(&mut tracker, &GoalSlashCommand::Status, 0);
        assert!(texts(&effect).iter().any(|l| l.contains("Goal [Paused]: Ship it")));
        assert!(texts(&effect).iter().any(|l| l.contains("Note: taking a break")));

        tracker.resume();
        assert!(tracker.complete());
        let effect = apply_goal_command(&mut tracker, &GoalSlashCommand::Status, 0);
        assert!(texts(&effect).iter().any(|l| l.contains("Goal ✓ [Complete]: Ship it")), "{:?}", texts(&effect));
    }
}

#[cfg(test)]
#[path = "goal_activation_tests.rs"]
mod activation_tests;
