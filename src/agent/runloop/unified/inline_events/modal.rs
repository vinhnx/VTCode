//! Answers to the dialogs of the idle session: plan approval, link guard, model
//! picker, and palettes.

use anyhow::Result;
use vtcode_commons::ui_protocol::InlineStatus;
use vtcode_core::core::threads::ArchivedSessionIntent;
use vtcode_core::exec::events::PlanApprovalDecision;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{
    InlineListSelection, TransientEvent, TransientRequest, TransientSelectionChange, TransientSubmission,
};

use super::InlineLoopAction;
use crate::agent::agents::load_resume_session;
use crate::agent::runloop::slash_commands::SessionPaletteMode;
use crate::agent::runloop::unified::model_selection::{advance_model_picker, open_model_picker};
use crate::agent::runloop::unified::palettes::{
    ActivePalette, MODE_ACTION_PREFIX, apply_settings_change, handle_palette_cancel, handle_palette_preview,
    handle_palette_selection, reopen_palette, show_fork_mode_palette,
};
use crate::agent::runloop::unified::planning_workflow::{
    PlanExecutionContext, PlanExecutionTarget, resolve_plan_approval,
};
use crate::agent::runloop::unified::settings_interactive::secrets::{self, SecretPaletteAction, SecretPaletteConfig};
use crate::agent::runloop::unified::settings_interactive::{
    ACTION_CONFIGURE_EDITOR, ACTION_DIAGNOSE_FIX, ACTION_PICK_MAIN_MODEL, ACTION_PREFIX_EDIT, apply_string_edit,
    begin_string_edit, show_settings_palette, string_editor_overlay,
};
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::primary_agent_switch::select_primary_agent;
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;
use crate::agent::runloop::unified::url_guard::{
    URL_GUARD_TITLE, UrlGuardDecision, UrlGuardPrompt, open_external_url, url_guard_decision,
};

pub(super) async fn handle_transient(s: &mut Session<'_>, event: TransientEvent) -> Result<InlineLoopAction> {
    match event {
        TransientEvent::SelectionChanged(TransientSelectionChange::List(selection)) => preview(s, selection)?,
        TransientEvent::Submitted(TransientSubmission::Selection(selection)) => return submit(s, selection).await,
        TransientEvent::Submitted(TransientSubmission::Wizard(answers)) => submit_wizard(s, answers).await?,
        TransientEvent::Cancelled => cancel(s)?,
        // The dialogs that send these wait for the answer themselves. That
        // includes `LaunchEditor` (`Ctrl+G`) of the plan approval overlay, which
        // opens the plan file and shows the overlay again. An `/edit` from here
        // would close it, lose the approval, and open an empty draft.
        TransientEvent::SelectionChanged(TransientSelectionChange::DiffTrustMode { .. })
        | TransientEvent::Submitted(
            TransientSubmission::DiffApply
            | TransientSubmission::DiffReject
            | TransientSubmission::DiffProceed
            | TransientSubmission::DiffReload
            | TransientSubmission::DiffAbort
            | TransientSubmission::Hotkey(_),
        ) => {}
    }
    Ok(InlineLoopAction::Continue)
}

fn preview(s: &mut Session<'_>, selection: InlineListSelection) -> Result<()> {
    if let Some(palette) = s.palette_state.take() {
        s.palette_state = handle_palette_preview(palette, selection, &mut s.renderer, &s.handle)?;
    }
    Ok(())
}

async fn submit(s: &mut Session<'_>, selection: InlineListSelection) -> Result<InlineLoopAction> {
    match &selection {
        InlineListSelection::PlanApprovalExecute
        | InlineListSelection::PlanApprovalAutoAccept
        | InlineListSelection::PlanApprovalSwitchBuild => {
            return approve_plan(s, PlanExecutionTarget::build(PlanExecutionContext::Current, false));
        }
        InlineListSelection::PlanApprovalFreshContext => {
            return approve_plan(s, PlanExecutionTarget::build(PlanExecutionContext::Fresh, false));
        }
        InlineListSelection::PlanApprovalSwitchAuto => {
            return approve_plan(s, PlanExecutionTarget::auto(PlanExecutionContext::Current));
        }
        InlineListSelection::PlanApprovalEditPlan | InlineListSelection::PlanApprovalDiscuss => {
            revise_plan(s)?;
            return Ok(InlineLoopAction::Continue);
        }
        _ => {}
    }
    if answer_url_guard(s, &selection)? {
        return Ok(InlineLoopAction::Continue);
    }
    if let Some(picker) = s.model_picker_state.as_mut() {
        let progress = picker.handle_list_selection(&mut s.renderer, selection)?;
        advance_model_picker(s, progress).await?;
        return Ok(InlineLoopAction::Continue);
    }
    if let Some(action) = open_setting(s, &selection).await? {
        return Ok(action);
    }
    let Some(palette) = s.palette_state.take() else {
        // The floating overlay that sent this (subagent inspector, threads
        // modal) has already closed.
        tracing::debug!(?selection, "selection dropped: no palette is open");
        return Ok(InlineLoopAction::Continue);
    };
    match (palette, selection) {
        (ActivePalette::Sessions { mode: SessionPaletteMode::Resume, .. }, InlineListSelection::Session(id)) => {
            s.renderer.line(MessageStyle::Info, &format!("Resuming session: {id}"))?;
            return open_archived_session(s, &id, ArchivedSessionIntent::ResumeInPlace).await;
        }
        (
            ActivePalette::Sessions {
                mode: SessionPaletteMode::Fork,
                listings,
                limit,
                show_all,
            },
            InlineListSelection::Session(session_id),
        ) => {
            show_fork_mode_palette(&mut s.renderer, &session_id)?;
            s.palette_state = Some(ActivePalette::ForkMode { session_id, listings, limit, show_all });
        }
        (ActivePalette::ForkMode { .. }, InlineListSelection::SessionForkMode { session_id, summarize }) => {
            let mode = if summarize { "summarized" } else { "full-copy" };
            s.renderer
                .line(MessageStyle::Info, &format!("Forking session: {session_id} ({mode})"))?;
            let intent = ArchivedSessionIntent::ForkNewArchive { custom_suffix: None, summarize };
            return open_archived_session(s, &session_id, intent).await;
        }
        (ActivePalette::Mode, InlineListSelection::ConfigAction(action)) => {
            if let Some(agent) = action.strip_prefix(MODE_ACTION_PREFIX) {
                select_primary_agent(s, Some(agent)).await?;
            }
        }
        (palette, selection) => s.palette_state = handle_palette_selection(s, palette, selection).await?,
    }
    Ok(InlineLoopAction::Continue)
}

/// Close the innermost open dialog, or go one step back in it.
pub(super) fn cancel(s: &mut Session<'_>) -> Result<()> {
    if s.model_picker_state.is_some() && !matches!(s.palette_state, Some(ActivePalette::UrlGuard { .. })) {
        s.model_picker_state = None;
        if !s.renderer.supports_inline_ui() {
            s.renderer.line(MessageStyle::Info, "Model picker cancelled.")?;
        }
        return Ok(());
    }
    match s.palette_state.take() {
        None => {}
        Some(ActivePalette::UrlGuard { previous, .. }) => s.palette_state = reopen_palette(s, previous)?,
        Some(ActivePalette::Settings { mut state, .. })
            if state.pending_secret.is_some() || state.pending_edit_path.is_some() =>
        {
            if state.pending_secret.take().is_some() {
                state.status = Some(InlineStatus::info("Secret operation cancelled."));
            }
            state.pending_edit_path = None;
            let selected = state.selection_for_view(state.view_path.as_deref());
            show_settings_palette(&mut s.renderer, &state, selected)?;
            s.palette_state = Some(ActivePalette::Settings { state, esc_armed: false });
        }
        Some(palette) => s.palette_state = handle_palette_cancel(palette, &mut s.renderer, &s.handle)?,
    }
    Ok(())
}

/// The approval overlay is answered inside the turn loop. A plan selection that
/// reaches the idle loop is only valid while a published plan still awaits a
/// decision (e.g. a host approval card for a headless plan). After Cancel/Revise
/// resolved the request, a late or duplicate selection must not run the
/// execution handoff, which would silently leave planning and start an
/// approved-plan turn.
fn approve_plan(s: &mut Session<'_>, target: PlanExecutionTarget) -> Result<InlineLoopAction> {
    if !s.plan_session.has_pending_plan_approval() {
        tracing::warn!(
            target: "vtcode.planning_workflow",
            destination = ?target.destination,
            "Ignoring plan approval selection with no pending plan approval"
        );
        s.renderer.line(
            MessageStyle::Info,
            "No plan is awaiting approval; ignoring the selection. Type `implement` to review the plan again.",
        )?;
        return Ok(InlineLoopAction::Continue);
    }
    let message = match target.execution_context {
        PlanExecutionContext::Current => "Plan approved. Starting execution in the current context.",
        PlanExecutionContext::Fresh => "Plan approved. Preparing a fresh execution thread.",
    };
    s.renderer.line(MessageStyle::Info, message)?;
    Ok(InlineLoopAction::Outcome(InteractionOutcome::PlanApproved { target }))
}

/// Choosing to revise resolves the published request, so a later stale selection
/// cannot start execution for the plan the user asked to change.
fn revise_plan(s: &mut Session<'_>) -> Result<()> {
    resolve_plan_approval(
        &mut s.plan_session,
        s.harness_emitter.as_ref(),
        &s.turn_run_id.0,
        &s.turn_run_id.0,
        PlanApprovalDecision::Revise,
        false,
    );
    s.renderer
        .line(MessageStyle::Info, "Continuing the planning workflow. Refine the plan before execution.")
}

async fn open_archived_session(
    s: &mut Session<'_>,
    session_id: &str,
    intent: ArchivedSessionIntent,
) -> Result<InlineLoopAction> {
    match load_resume_session(session_id, intent).await {
        Ok(Some(resume)) => {
            return Ok(InlineLoopAction::Outcome(InteractionOutcome::Resume { resume_session: Box::new(resume) }));
        }
        Ok(None) => s
            .renderer
            .line(MessageStyle::Error, &format!("Session not found: {session_id}"))?,
        Err(err) => s
            .renderer
            .line(MessageStyle::Error, &format!("Failed to load session: {err}"))?,
    }
    Ok(InlineLoopAction::Continue)
}

/// Ask before a link opens in the browser.
pub(super) fn guard_url(s: &mut Session<'_>, url: String) -> Result<()> {
    if matches!(s.palette_state, Some(ActivePalette::UrlGuard { .. })) {
        return Ok(());
    }
    let Some(prompt) = UrlGuardPrompt::parse(url) else {
        return s
            .renderer
            .line(MessageStyle::Error, "Blocked unsupported external link target.");
    };
    show_url_guard(s, &prompt);
    let previous = s.palette_state.take().map(Box::new);
    s.palette_state = Some(ActivePalette::UrlGuard { prompt, previous });
    Ok(())
}

/// Returns whether the link guard was open, and so took the answer.
fn answer_url_guard(s: &mut Session<'_>, selection: &InlineListSelection) -> Result<bool> {
    let (prompt, previous) = match s.palette_state.take() {
        Some(ActivePalette::UrlGuard { prompt, previous }) => (prompt, previous),
        other => {
            s.palette_state = other;
            return Ok(false);
        }
    };
    let Some(decision) = url_guard_decision(selection) else {
        show_url_guard(s, &prompt);
        s.palette_state = Some(ActivePalette::UrlGuard { prompt, previous });
        return Ok(true);
    };
    if decision == UrlGuardDecision::Approve
        && let Err(err) = open_external_url(prompt.url())
    {
        s.renderer.line(MessageStyle::Error, &format!("Failed to open link: {err}"))?;
    }
    s.palette_state = reopen_palette(s, previous)?;
    Ok(true)
}

fn show_url_guard(s: &mut Session<'_>, prompt: &UrlGuardPrompt) {
    s.renderer
        .show_list_modal(URL_GUARD_TITLE, prompt.lines(), prompt.items(), Some(prompt.default_selection()), None);
}

/// Settings rows that open something else. `None` leaves the row to the palette.
async fn open_setting(s: &mut Session<'_>, selection: &InlineListSelection) -> Result<Option<InlineLoopAction>> {
    let Some(ActivePalette::Settings { state, esc_armed }) = s.palette_state.as_mut() else {
        return Ok(None);
    };
    if state.pending_secret.is_some() {
        return Ok(Some(InlineLoopAction::Continue));
    }
    let InlineListSelection::ConfigAction(action) = selection else {
        return Ok(None);
    };
    if let Some(next) = secrets::handle_action(state, action, s.config, s.vt_cfg.as_ref(), &mut s.provider_client) {
        *esc_armed = false;
        let view = state.view_path.clone();
        state.remember_selection(view.as_deref(), selection.clone());
        match next {
            SecretPaletteAction::Prompt(wizard) => s.handle.show_transient(TransientRequest::Wizard(wizard)),
            SecretPaletteAction::Refresh => {
                show_settings_palette(&mut s.renderer, state, Some(selection.clone()))?;
            }
        }
        return Ok(Some(InlineLoopAction::Continue));
    }
    if let Some(path) = action.strip_prefix(ACTION_PREFIX_EDIT) {
        let current = begin_string_edit(state, path)?;
        s.handle
            .show_transient(TransientRequest::Wizard(string_editor_overlay(path, current)));
        return Ok(Some(InlineLoopAction::Continue));
    }
    let command = match action.as_str() {
        ACTION_PICK_MAIN_MODEL => {
            s.palette_state = None;
            open_model_picker(s).await?;
            return Ok(Some(InlineLoopAction::Continue));
        }
        ACTION_CONFIGURE_EDITOR => "/config tools.editor",
        ACTION_DIAGNOSE_FIX => "/doctor",
        _ => return Ok(None),
    };
    s.palette_state = None;
    Ok(Some(InlineLoopAction::Submit(command.into())))
}

/// The settings palette asks for secrets and text values in a wizard.
async fn submit_wizard(s: &mut Session<'_>, answers: Vec<InlineListSelection>) -> Result<()> {
    let Some(ActivePalette::Settings { state, .. }) = s.palette_state.as_mut() else {
        return Ok(());
    };
    if let Some(pending) = state.pending_secret.take() {
        secrets::finish(state, pending, answers, s.config, s.vt_cfg.as_ref(), &mut s.provider_client);
        show_settings_palette(&mut s.renderer, state, None)?;
        return Ok(());
    }
    let Some(path) = state.pending_edit_path.take() else {
        return Ok(());
    };
    let value = answers.into_iter().find_map(|answer| match answer {
        InlineListSelection::RequestUserInputAnswer { other, selected, .. } => {
            other.or_else(|| selected.into_iter().next())
        }
        _ => None,
    });
    let Some(value) = value else {
        show_settings_palette(&mut s.renderer, state, None)?;
        return Ok(());
    };
    let outcome = apply_string_edit(state, &path, value);
    let status = apply_settings_change(s, outcome).await?;
    if let Some(ActivePalette::Settings { state, .. }) = s.palette_state.as_mut() {
        state.status = status.or(state.status.take());
        state.secret_config = s.vt_cfg.as_ref().map(SecretPaletteConfig::from);
        let selected = InlineListSelection::ConfigAction(format!("{ACTION_PREFIX_EDIT}{path}"));
        show_settings_palette(&mut s.renderer, state, Some(selected))?;
    }
    Ok(())
}
