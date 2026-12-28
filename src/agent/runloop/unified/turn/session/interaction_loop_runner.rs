mod phases;
mod planning_model;
mod status_refresh;
mod submission;
mod support;

use anyhow::Result;
use std::time::Duration;
use vtcode_core::core::agent::events::tool_output_delta_event;
use vtcode_core::hooks::SessionEndReason;
use vtcode_core::llm::provider as uni;
use vtcode_core::session::SessionId;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineHandle, SubmissionPhase};

use super::interaction_loop::{InteractionLoopContext, InteractionOutcome, InteractionState};
use crate::agent::runloop::model_picker::ModelPickerProgress;
use crate::agent::runloop::unified::display::display_user_message;
use crate::agent::runloop::unified::inline_events::{
    InlineEventLoopResources, InlineInterruptCoordinator, InlineLoopAction, poll_inline_loop_action,
};
use crate::agent::runloop::unified::model_selection::{ModelSwitchCompactionTargets, finalize_model_selection};
use crate::agent::runloop::unified::palettes::ActivePalette;
use crate::agent::runloop::unified::session_setup::refresh_local_agents;
use crate::agent::runloop::unified::settings_interactive::{reload_state_from_disk, show_settings_palette};
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::state::is_follow_up_prompt_like;
use crate::agent::runloop::unified::status_line;
use crate::agent::runloop::unified::stop_requests::allows_auto_resume;
use crate::agent::runloop::unified::turn::background_completion::{
    background_completion_thread_event, drain_background_completions, drain_exec_session_completions,
    format_completion_banner, monitor_wake_summary_line, render_monitor_wake_note,
};
use crate::agent::runloop::unified::turn::session::{
    mcp_lifecycle, memory_prompt, slash_command_handler, tool_dispatch,
};
use phases::{
    InteractionLoopLocals, PollFlow, SchedulerFlow, drain_background_phase, poll_durable_scheduler,
    poll_inline_action_phase, refresh_iteration_head,
};
use planning_model::finish_planning_model_selection;
use status_refresh::{StatusRefreshContext, StatusRefreshReason, StatusRefreshRequest, refresh_interaction_ui};
use submission::{SubmissionFlow, process_submitted_input};
pub(crate) use support::handle_select_primary_agent;
pub(in crate::agent::runloop::unified::turn) use support::selected_model_supports_image_input;
use support::{
    InlineLoopActionResolution, apply_live_theme_and_appearance, build_durable_scheduler_daemon,
    build_user_message_content, emit_detached_exec_progress, extract_recent_follow_up_hint, fallback_args_preview,
    replace_submitted_input_text, resolve_inline_loop_action, scheduler_enabled, stalled_follow_up_recovery_prompt,
    stalled_verification_resume_directive, submitted_images_are_unsupported, sync_mcp_approval_policy_for_context,
};
use vtcode_config::loader::SimpleConfigWatcher;

/// Shared by both repeated-follow-up directives: structured next-step fields
/// from tool results are the cheapest recovery path.
const REPEATED_FOLLOW_UP_TOOL_GUIDANCE: &str = "If a recent tool result or tool error provides `fallback_tool`, \
`fallback_tool_args`, `hint`, or `next_action`, start from that guidance; repeating the failing call returns the same \
failure.";

fn repeated_follow_up_directive(stalled: bool) -> String {
    let situation = if stalled {
        "The previous turn stalled or aborted, and the user has asked to continue more than once. Identify the likely \
         cause from recent errors, try one adjusted approach, then end with either a completion summary or a blocker \
         report naming the specific next action; asking the user to continue again would repeat the stall."
    } else {
        "The user has asked to continue more than once without a visible update. Make your next response a concrete \
         status update: completed work, current blocker, and the exact next action."
    };
    format!("{situation} {REPEATED_FOLLOW_UP_TOOL_GUIDANCE}")
}
const SCHEDULED_PROMPT_INACTIVITY_GRACE: Duration = Duration::from_secs(2);
const DURABLE_SCHEDULER_POLL_INTERVAL: Duration = Duration::from_secs(1);

fn idle_completion_outcome(
    action: &InlineLoopAction,
    ordinary_completions: usize,
    matrix_ready: bool,
) -> Option<InteractionOutcome> {
    (matches!(action, InlineLoopAction::Continue) && (ordinary_completions > 0 || matrix_ready))
        .then_some(InteractionOutcome::BackgroundCompletionReady)
}

/// Whether nothing the user is doing holds back an accepted steer. The idle
/// wait polls without a delay only while this is true, so both must agree.
fn may_start_accepted_steer(model_picker_open: bool, ctrl_c_state: &CtrlCState) -> bool {
    !model_picker_open && allows_auto_resume(ctrl_c_state) && !ctrl_c_state.is_quit_pending()
}

/// Whether a steer the last turn accepted but never applied (it ended blocked
/// or failed first) can start the next turn. Buffered events go first, so a
/// queue edit can still take the message back.
fn accepted_steer_ready(ctx: &mut InteractionLoopContext<'_>, state: &InteractionState<'_>) -> bool {
    if !ctx.session.events.is_empty() || !may_start_accepted_steer(state.model_picker_state.is_some(), ctx.ctrl_c_state)
    {
        return false;
    }
    ctx.ctrl_c_state.drop_cancelled_pending_intents(ctx.runtime_steering);
    ctx.runtime_steering.has_pending_follow_up_inputs()
}

/// Tell the host that the last submission ended without a turn. A dialog the
/// command opened keeps the submission open until the user answers it.
fn settle_submission_without_turn(status: &mut status_line::InputStatusState, handle: &InlineHandle) {
    if status.submission_open && !handle.transient_active() {
        status.submission_open = false;
        handle.set_submission_phase(SubmissionPhase::Settled);
    }
}

/// Hand an open submission over to the turn it started. Outcomes that start no
/// turn leave it open, so the next iteration settles it.
fn close_submission_for_turn(
    status: &mut status_line::InputStatusState,
    handle: &InlineHandle,
    outcome: &InteractionOutcome,
) {
    let starts_turn = matches!(outcome, InteractionOutcome::Continue { .. } | InteractionOutcome::PlanApproved { .. });
    if status.submission_open && starts_turn {
        status.submission_open = false;
        handle.set_submission_phase(SubmissionPhase::TurnStarted);
    }
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(super) async fn run_interaction_loop_impl(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
) -> Result<InteractionOutcome> {
    let mut locals = InteractionLoopLocals::new(ctx);
    loop {
        settle_submission_without_turn(state.input_status_state, ctx.handle);
        if let Some(outcome) = refresh_iteration_head(ctx, state, &mut locals).await? {
            return Ok(outcome);
        }
        if ctx.ctrl_c_state.is_exit_requested() {
            return Ok(InteractionOutcome::Exit { reason: SessionEndReason::Exit });
        }
        let inline_action = match poll_inline_action_phase(ctx, state, &locals).await? {
            PollFlow::Proceed(action) => action,
            PollFlow::Finished(outcome) => {
                close_submission_for_turn(state.input_status_state, ctx.handle, &outcome);
                return Ok(outcome);
            }
        };
        if let Some(outcome) = drain_background_phase(ctx, &inline_action).await? {
            return Ok(outcome);
        }
        if matches!(inline_action, InlineLoopAction::Continue) && accepted_steer_ready(ctx, state) {
            // The outer loop delivers it as the next turn's input.
            return Ok(InteractionOutcome::BackgroundCompletionReady);
        }
        if matches!(poll_durable_scheduler(ctx, state, &mut locals).await?, SchedulerFlow::RestartIteration) {
            continue;
        }
        match process_submitted_input(ctx, state, inline_action).await? {
            SubmissionFlow::ContinueLoop => continue,
            SubmissionFlow::Finished(outcome) => {
                close_submission_for_turn(state.input_status_state, ctx.handle, &outcome);
                return Ok(outcome);
            }
        }
    }
}

#[cfg(test)]
mod tests;
