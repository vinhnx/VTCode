//! Ordinary-quit confirmation: assess live VT Code-owned work before an
//! interactive exit commits, and let Stay undo the request without
//! touching that work.
//!
//! Boundaries kept distinct: stop/cancel ([`super::stop_requests`]),
//! the terminal exit latch on `CtrlCState` (commit only), and the OS
//! double-SIGINT emergency path in `session_setup::signal`, which
//! bypasses this module entirely. The keyboard emergency escape is a
//! second quit keypress while the confirmation dialog is open.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::Notify;
use vtcode_tui_runtime::interfaces::ui::UiSession;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, InlineListSelection, ListOverlayRequest, TransientRequest};

use super::overlay_prompt::{OverlayWaitOutcome, show_overlay_and_wait};
use super::state::{CtrlCState, QuitIntent};
use crate::agent::runloop::ui_list::{self, Tone};

/// Hard cap for any single probe; a timeout is `Unknown`, never idle.
const ASSESS_TIMEOUT: Duration = Duration::from_secs(2);
/// Bounded exec probe width. Counts beyond the cap read as `cap+`.
pub(crate) const QUIT_EXEC_PROBE_CAP: usize = 64;

/// Dialog answers. Namespaced so a queued answer is never mistaken for
/// another surface's selection.
pub(crate) const QUIT_STAY_ACTION: &str = "quit:stay";
pub(crate) const QUIT_STOP_ACTION: &str = "quit:stop";

/// Bounded exec count for the confirmation message. Other work kinds are
/// already bounded by their own registries and are reported exactly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct QuitWorkSummary {
    pub active_turn: bool,
    pub delegated_agents: usize,
    pub background_agents: usize,
    pub exec_sessions: usize,
    pub exec_truncated: bool,
    pub queued_inputs: usize,
}

impl QuitWorkSummary {
    pub(crate) fn has_work(self) -> bool {
        self.active_turn
            || self.delegated_agents > 0
            || self.background_agents > 0
            || self.exec_sessions > 0
            || self.queued_inputs > 0
    }

    fn lines(self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.active_turn {
            lines.push("An active turn is still running.".to_string());
        }
        if self.delegated_agents > 0 {
            lines.push(format!(
                "{} delegated agent{} still running.",
                self.delegated_agents,
                plural(self.delegated_agents)
            ));
        }
        if self.background_agents > 0 {
            lines.push(format!(
                "{} background agent{} still running.",
                self.background_agents,
                plural(self.background_agents)
            ));
        }
        if self.exec_sessions > 0 {
            let suffix = if self.exec_truncated { "+" } else { "" };
            lines.push(format!(
                "{}{suffix} command session{} still running.",
                self.exec_sessions.min(QUIT_EXEC_PROBE_CAP),
                plural(self.exec_sessions)
            ));
        }
        if self.queued_inputs > 0 {
            lines.push(format!("{} queued input{} will be discarded.", self.queued_inputs, plural(self.queued_inputs)));
        }
        lines
    }
}

/// Session-scoped quit assessment. `Unknown` is a first-class outcome:
/// probe failure, timeout, or an unsupported mid-setup state must warn
/// rather than masquerade as proven idle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QuitAssessment {
    Known(QuitWorkSummary),
    Unknown { reason: String },
}

impl QuitAssessment {
    /// Idle quits keep the historic immediate behavior; work and
    /// unknown both require the explicit destructive choice.
    pub(crate) fn needs_confirmation(&self) -> bool {
        match self {
            Self::Known(summary) => summary.has_work(),
            Self::Unknown { .. } => true,
        }
    }
}

/// The user's quit decision after assessment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitDecision {
    Stay,
    Quit,
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Assess live owned work from lifecycle state (never the presentation
/// projection). Side-effect-free and bounded; managed background
/// subprocesses that own an exec session are counted once, under exec.
pub(crate) async fn assess_quit_work(
    registry: Option<&vtcode_core::tools::registry::ToolRegistry>,
    active_turn: bool,
    queued_inputs: usize,
) -> QuitAssessment {
    let probe = async {
        let mut summary = QuitWorkSummary {
            active_turn,
            queued_inputs,
            ..QuitWorkSummary::default()
        };
        let Some(registry) = registry else {
            // No registry exists before sessions can own work, so this
            // state is proven idle for agents/exec (turn/queue above
            // still count).
            return Ok(summary);
        };
        let (exec_sessions, truncated) = registry.in_progress_exec_sessions_checked(QUIT_EXEC_PROBE_CAP).await?;
        summary.exec_sessions = exec_sessions.len();
        summary.exec_truncated = truncated;
        let exec_ids: std::collections::HashSet<&str> =
            exec_sessions.iter().map(|session| session.id.as_str()).collect();

        let Some(controller) = registry.subagent_controller() else {
            anyhow::bail!("subagent controller is not published yet");
        };
        let live = controller.live_work().await;
        summary.delegated_agents = live.delegated_agents;
        summary.background_agents = live
            .managed_exec_sessions
            .iter()
            .filter(|session_id| !exec_ids.contains(session_id.as_str()))
            .count();
        Ok::<QuitWorkSummary, anyhow::Error>(summary)
    };
    match tokio::time::timeout(ASSESS_TIMEOUT, probe).await {
        Ok(Ok(summary)) => QuitAssessment::Known(summary),
        Ok(Err(error)) => QuitAssessment::Unknown { reason: format!("work check failed: {error:#}") },
        Err(_) => QuitAssessment::Unknown { reason: "work check timed out".to_string() },
    }
}

/// Confirmation dialog with Stay pre-selected: an accidental Enter
/// stays, Esc stays, and only the explicit destructive row (or the
/// documented second-keypress escape) commits.
pub(crate) fn quit_confirm_request(assessment: &QuitAssessment) -> TransientRequest {
    let mut lines = vec!["Results of unfinished work may be lost if you quit now.".to_string()];
    match assessment {
        QuitAssessment::Known(summary) => lines.extend(summary.lines()),
        QuitAssessment::Unknown { .. } => {
            lines.push("VT Code could not confirm whether work is still running.".to_string());
        }
    }
    TransientRequest::List(ListOverlayRequest {
        title: "Quit with unfinished work?".to_string(),
        lines,
        footer_hint: Some("Esc stays · Ctrl+C again quits immediately".to_string()),
        items: vec![
            ui_list::action(
                "Stay",
                "Keep working; nothing is stopped",
                None,
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(QUIT_STAY_ACTION.into())),
            ),
            ui_list::action(
                "Stop work and quit",
                "Stop owned work and exit",
                Some("Destructive".to_string()),
                Tone::Warning,
                Some(InlineListSelection::ConfigAction(QUIT_STOP_ACTION.into())),
            ),
        ],
        selected: Some(InlineListSelection::ConfigAction(QUIT_STAY_ACTION.into())),
        search: None,
        hotkeys: Vec::new(),
        status: None,
        plan_markdown: None,
    })
}

fn quit_action_from_submission(submission: vtcode_ui::tui::app::TransientSubmission) -> Option<String> {
    if let vtcode_ui::tui::app::TransientSubmission::Selection(InlineListSelection::ConfigAction(action)) = submission {
        Some(action)
    } else {
        None
    }
}

/// Run one ordinary-quit decision against a fresh assessment.
///
/// Records (or coalesces onto) the pending gate intent first, so a
/// callback-recorded intent and this funnel share one generation.
/// Idle commits immediately; otherwise the confirmation dialog decides.
/// Without inline UI the text equivalent applies: warn once, and a
/// repeated quit intent commits.
pub(crate) async fn run_quit_guard<S>(
    handle: &InlineHandle,
    session: &mut S,
    renderer: &mut AnsiRenderer,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    assessment: QuitAssessment,
) -> Result<QuitDecision>
where
    S: UiSession + ?Sized,
{
    let intent = ctrl_c_state.request_quit_intent();
    let generation = match intent {
        QuitIntent::AlreadyConfirmed => return Ok(QuitDecision::Quit),
        QuitIntent::Requested { generation } | QuitIntent::AlreadyPending { generation } => generation,
    };
    if matches!(intent, QuitIntent::AlreadyPending { .. }) && ctrl_c_state.is_quit_dialog_open() {
        // The open dialog owns the decision; never stack a second one.
        return Ok(QuitDecision::Stay);
    }

    if !assessment.needs_confirmation() {
        ctrl_c_state.clear_quit_text_warned();
        let _ = ctrl_c_state.confirm_quit(generation);
        return Ok(QuitDecision::Quit);
    }

    if !renderer.supports_inline_ui() {
        // Text equivalent of the dialog: the first intent warns and
        // stays (pending cleared so queued work keeps flowing); a
        // later quit intent commits. A callback-recorded intent alone
        // never commits here because the warning has not shown yet.
        if ctrl_c_state.quit_text_ever_warned() {
            let _ = ctrl_c_state.confirm_quit(generation);
            return Ok(QuitDecision::Quit);
        }
        ctrl_c_state.mark_quit_text_warned(generation);
        let _ = ctrl_c_state.cancel_quit(generation);
        renderer
            .line(MessageStyle::Warning, "VT Code still has unfinished work. Quitting now may lose its results.")?;
        for line in assessment_lines(&assessment) {
            renderer.line(MessageStyle::Warning, &line)?;
        }
        renderer.line(MessageStyle::Info, "Run exit again to stop the work and quit, or keep working.")?;
        return Ok(QuitDecision::Stay);
    }

    ctrl_c_state.set_quit_dialog_open(true);
    let outcome = show_overlay_and_wait(
        handle,
        session,
        quit_confirm_request(&assessment),
        ctrl_c_state,
        ctrl_c_notify,
        quit_action_from_submission,
    )
    .await;
    ctrl_c_state.set_quit_dialog_open(false);
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            // Never strand the gate pending on a dialog failure: later
            // overlay waits would keep interrupting and queued dispatch
            // would stay held. A fresh quit intent can re-ask.
            let _ = ctrl_c_state.cancel_quit(generation);
            return Err(error);
        }
    };
    handle.close_modal();
    handle.force_redraw();
    match outcome {
        OverlayWaitOutcome::Submitted(action) if action == QUIT_STOP_ACTION => {
            let _ = ctrl_c_state.confirm_quit(generation);
            Ok(QuitDecision::Quit)
        }
        // Second quit keypress while the dialog stood open: the
        // documented emergency escape, distinct from Enter/Esc.
        OverlayWaitOutcome::Exit => {
            ctrl_c_state.force_quit();
            Ok(QuitDecision::Quit)
        }
        _ => {
            let _ = ctrl_c_state.cancel_quit(generation);
            Ok(QuitDecision::Stay)
        }
    }
}

/// Assess then decide in one call, for funnels that already hold the
/// registry (slash commands, inline-event driver boundary).
pub(crate) async fn guarded_quit_decision<S>(
    handle: &InlineHandle,
    session: &mut S,
    renderer: &mut AnsiRenderer,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    registry: Option<&vtcode_core::tools::registry::ToolRegistry>,
    active_turn: bool,
    queued_inputs: usize,
) -> Result<QuitDecision>
where
    S: UiSession + ?Sized,
{
    // Record the intent before assessing: from here on the driver
    // holds queued dispatch, so work admitted between the probe and
    // the decision cannot escape the warning. The guard's own intent
    // recording coalesces onto this generation.
    let _ = ctrl_c_state.request_quit_intent();
    let assessment = assess_quit_work(registry, active_turn, queued_inputs).await;
    run_quit_guard(handle, session, renderer, ctrl_c_state, ctrl_c_notify, assessment).await
}

/// Hand a quit keypress that closed an idle prompt back to the interaction
/// loop, which owns the confirmation. Dropping it would leave the pending
/// gate set with nobody to resolve it, and that gate holds queued input.
pub(crate) fn redeliver_quit(handle: &InlineHandle, ctrl_c_state: &CtrlCState) {
    ctrl_c_state.reset();
    if let Err(error) = handle.defer_event(InlineEvent::Exit) {
        tracing::warn!(%error, "could not redeliver a quit request; press the quit key again");
        if let Some(generation) = ctrl_c_state.pending_quit_generation() {
            let _ = ctrl_c_state.cancel_quit(generation);
        }
    }
}

fn assessment_lines(assessment: &QuitAssessment) -> Vec<String> {
    match assessment {
        QuitAssessment::Known(summary) => summary.lines(),
        QuitAssessment::Unknown { .. } => {
            vec!["VT Code could not confirm whether work is still running.".to_string()]
        }
    }
}

#[cfg(test)]
mod tests;
