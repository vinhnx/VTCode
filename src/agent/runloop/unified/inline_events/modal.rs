use anyhow::Result;

use tracing::warn;

use vtcode_core::config::ToolDisplayMode;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::llm::provider::{self as uni};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineHandle, InlineHeaderContext, InlineListSelection, SubmittedInput, TransientRequest};

use crate::agent::runloop::model_picker::{ModelPickerProgress, ModelPickerStart, ModelPickerState};
use crate::agent::runloop::slash_commands::SessionPaletteMode;
use crate::agent::runloop::unified::model_selection::{ModelSwitchCompactionTargets, finalize_model_selection};
use crate::agent::runloop::unified::palettes::{
    ActivePalette, MODE_ACTION_PREFIX, handle_palette_cancel, handle_palette_preview, handle_palette_selection,
    show_fork_mode_palette, show_sessions_palette, show_theme_palette,
};
use crate::agent::runloop::unified::planning_workflow::{PlanExecutionContext, PlanExecutionTarget};
use crate::agent::runloop::unified::settings_interactive::secrets::{self, SecretPaletteAction};
use crate::agent::runloop::unified::settings_interactive::{
    ACTION_CONFIGURE_EDITOR, ACTION_DIAGNOSE_FIX, ACTION_PICK_MAIN_MODEL, ACTION_PREFIX_EDIT, apply_string_edit,
    begin_string_edit, show_settings_palette, string_editor_overlay,
};
use crate::agent::runloop::unified::ui_interaction::PlaceholderSpinner;
use crate::agent::runloop::unified::url_guard::{
    URL_GUARD_TITLE, UrlGuardDecision, UrlGuardPrompt, open_external_url, url_guard_decision,
};
use crate::agent::runloop::welcome::SessionBootstrap;

use super::action::InlineLoopAction;

pub(crate) struct InlineModalProcessor<'a> {
    model_picker: ModelPickerCoordinator<'a>,
    palette: PaletteCoordinator<'a>,
}

impl<'a> InlineModalProcessor<'a> {
    #[expect(
        clippy::too_many_arguments,
        reason = "Intentional compatibility, platform, test, or API-shape suppression."
    )]
    pub(crate) fn new(
        handle: &'a InlineHandle,
        header_context: &'a mut InlineHeaderContext,
        model_picker_state: &'a mut Option<ModelPickerState>,
        palette_state: &'a mut Option<ActivePalette>,
        config: &'a mut CoreAgentConfig,
        vt_cfg: &'a mut Option<VTCodeConfig>,
        provider_client: &'a mut Box<dyn uni::LLMProvider>,
        session_bootstrap: &'a SessionBootstrap,
        full_auto: bool,
        compaction: ModelSwitchCompactionTargets<'a>,
    ) -> Self {
        let model_picker = ModelPickerCoordinator {
            state: model_picker_state,
            header_context,
            config,
            vt_cfg,
            provider_client,
            session_bootstrap,
            handle,
            full_auto,
            compaction,
        };
        let palette = PaletteCoordinator { state: palette_state, handle };

        Self { model_picker, palette }
    }

    /// Whether an open model picker owns the next submission, which may be an
    /// API key.
    pub(crate) fn model_picker_is_open(&self) -> bool {
        self.model_picker.state.is_some()
    }

    pub(crate) fn active_primary_agent_name(&self) -> Option<String> {
        self.model_picker.header_context.primary_agent.clone()
    }

    /// Keep the live config slot in step with a renderer-side tool display
    /// mode toggle, so per-turn execution reads the toggled mode.
    pub(crate) fn sync_live_tool_display_mode(&mut self, mode: ToolDisplayMode) {
        if let Some(cfg) = self.model_picker.vt_cfg.as_mut() {
            cfg.ui.tool_display_mode = mode;
        }
    }

    pub(crate) fn restore_input_draft(&self, input: SubmittedInput) {
        self.model_picker.handle.restore_input_draft(input);
    }

    pub(crate) fn request_url_guard(&mut self, renderer: &mut AnsiRenderer, url: String) -> Result<InlineLoopAction> {
        if matches!(self.palette.state.as_ref(), Some(ActivePalette::UrlGuard { .. })) {
            return Ok(InlineLoopAction::Continue);
        }

        let Some(prompt) = UrlGuardPrompt::parse(url) else {
            renderer.line(MessageStyle::Error, "Blocked unsupported external link target.")?;
            return Ok(InlineLoopAction::Continue);
        };

        let previous = self.palette.state.take().map(Box::new);
        self.show_url_guard(renderer, &prompt);
        *self.palette.state = Some(ActivePalette::UrlGuard { prompt, previous });

        Ok(InlineLoopAction::Continue)
    }

    pub(crate) async fn handle_submit(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: InlineListSelection,
    ) -> Result<InlineLoopAction> {
        // Handle plan approval selections (Claude Code style HITL)
        match &selection {
            InlineListSelection::PlanApprovalExecute => {
                return Ok(InlineLoopAction::PlanApproved {
                    target: PlanExecutionTarget::build(PlanExecutionContext::Current, false),
                });
            }
            InlineListSelection::PlanApprovalFreshContext => {
                return Ok(InlineLoopAction::PlanApproved {
                    target: PlanExecutionTarget::build(PlanExecutionContext::Fresh, false),
                });
            }
            InlineListSelection::PlanApprovalAutoAccept => {
                return Ok(InlineLoopAction::PlanApproved {
                    target: PlanExecutionTarget::build(PlanExecutionContext::Current, false),
                });
            }
            InlineListSelection::PlanApprovalSwitchBuild => {
                return Ok(InlineLoopAction::PlanApproved {
                    target: PlanExecutionTarget::build(PlanExecutionContext::Current, false),
                });
            }
            InlineListSelection::PlanApprovalSwitchAuto => {
                return Ok(InlineLoopAction::PlanApproved {
                    target: PlanExecutionTarget::auto(PlanExecutionContext::Current),
                });
            }
            InlineListSelection::PlanApprovalEditPlan | InlineListSelection::PlanApprovalDiscuss => {
                return Ok(InlineLoopAction::PlanEditRequested);
            }
            _ => {}
        }

        if let Some(action) = self.handle_url_guard_submit(renderer, &selection)? {
            return Ok(action);
        }

        match self.model_picker.handle_submit(renderer, selection).await? {
            ModelPickerOutcome::SkipPalette => Ok(InlineLoopAction::Continue),
            ModelPickerOutcome::ForwardToPalette(selection) => {
                if let Some(action) = self.handle_settings_submit(renderer, &selection)? {
                    return Ok(action);
                }
                if self.handle_palette_redirect(renderer, &selection).await? {
                    return Ok(InlineLoopAction::Continue);
                }
                self.palette
                    .handle_submit(
                        renderer,
                        selection,
                        self.model_picker.config,
                        self.model_picker.vt_cfg,
                        self.model_picker.provider_client.as_ref(),
                        self.model_picker.session_bootstrap,
                        self.model_picker.full_auto,
                    )
                    .await
            }
            ModelPickerOutcome::Continue => Ok(InlineLoopAction::Continue),
        }
    }

    pub(crate) fn handle_cancel(&mut self, renderer: &mut AnsiRenderer) -> Result<InlineLoopAction> {
        if self.handle_url_guard_cancel(renderer)? {
            return Ok(InlineLoopAction::Continue);
        }

        if self.model_picker.handle_cancel(renderer)? {
            return Ok(InlineLoopAction::Continue);
        }

        if let Some(ActivePalette::Settings { state, .. }) = self.palette.state.as_mut() {
            let cancelled_secret = state.pending_secret.take().is_some();
            if cancelled_secret {
                state.status = Some(vtcode_commons::ui_protocol::InlineStatus::info("Secret operation cancelled."));
            }
            if cancelled_secret || state.pending_edit_path.take().is_some() {
                show_settings_palette(renderer, state.as_ref(), state.selection_for_view(state.view_path.as_deref()))?;
                return Ok(InlineLoopAction::Continue);
            }
        }

        self.palette.handle_cancel(renderer)?;
        Ok(InlineLoopAction::Continue)
    }

    pub(crate) async fn handle_wizard_submit(
        &mut self,
        renderer: &mut AnsiRenderer,
        selections: Vec<InlineListSelection>,
    ) -> Result<InlineLoopAction> {
        let Some(ActivePalette::Settings { state, .. }) = self.palette.state.as_mut() else {
            return Ok(InlineLoopAction::Continue);
        };
        if let Some(pending) = state.pending_secret.take() {
            secrets::finish(
                state,
                pending,
                selections,
                self.model_picker.config,
                self.model_picker.vt_cfg.as_ref(),
                self.model_picker.provider_client,
            );
            show_settings_palette(renderer, state.as_ref(), None)?;
            return Ok(InlineLoopAction::Continue);
        }
        let Some(path) = state.pending_edit_path.take() else {
            return Ok(InlineLoopAction::Continue);
        };

        let value = selections.into_iter().find_map(|selection| match selection {
            InlineListSelection::RequestUserInputAnswer { other, selected, .. } => {
                other.or_else(|| selected.into_iter().next())
            }
            _ => None,
        });

        let Some(value) = value else {
            show_settings_palette(renderer, state.as_ref(), None)?;
            return Ok(InlineLoopAction::Continue);
        };

        let outcome = apply_string_edit(state, &path, value);
        match outcome {
            Ok(outcome) => {
                if let Some(message) = outcome.message {
                    renderer.line(MessageStyle::Info, &message)?;
                }
                if outcome.saved
                    && let Err(err) = crate::agent::runloop::unified::palettes::refresh_runtime_config_from_manager(
                        renderer,
                        self.model_picker.handle,
                        self.model_picker.config,
                        self.model_picker.vt_cfg,
                        self.model_picker.provider_client.as_ref(),
                        self.model_picker.session_bootstrap,
                        self.model_picker.full_auto,
                    )
                    .await
                {
                    renderer.line(
                        MessageStyle::Warning,
                        &format!("Settings saved, but the running session kept its last valid runtime config: {err:#}"),
                    )?;
                }
            }
            Err(err) => {
                renderer.line(
                    MessageStyle::Warning,
                    &format!("Could not apply settings change; keeping the last valid configuration: {err:#}"),
                )?;
            }
        }

        if let Some(ActivePalette::Settings { state, .. }) = self.palette.state.as_mut() {
            state.secret_config = self.model_picker.vt_cfg.as_ref().map(secrets::SecretPaletteConfig::from);
            let selected = InlineListSelection::ConfigAction(format!("{ACTION_PREFIX_EDIT}{path}"));
            show_settings_palette(renderer, state.as_ref(), Some(selected))?;
        }
        Ok(InlineLoopAction::Continue)
    }

    pub(crate) fn handle_preview(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: InlineListSelection,
    ) -> Result<InlineLoopAction> {
        if matches!(self.palette.state.as_ref(), Some(ActivePalette::UrlGuard { .. })) {
            return Ok(InlineLoopAction::Continue);
        }

        // Keep the active agent badge stable while approval owns input. The
        // session loop updates it only after the selected agent's permissions
        // and tool catalog have been refreshed.

        self.palette.handle_preview(renderer, selection)
    }

    fn handle_url_guard_submit(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: &InlineListSelection,
    ) -> Result<Option<InlineLoopAction>> {
        if !matches!(self.palette.state.as_ref(), Some(ActivePalette::UrlGuard { .. })) {
            return Ok(None);
        }

        let Some(ActivePalette::UrlGuard { prompt, previous }) = self.palette.state.take() else {
            return Ok(None);
        };

        match url_guard_decision(selection) {
            Some(UrlGuardDecision::Approve) => {
                if let Err(err) = open_external_url(prompt.url()) {
                    renderer.line(MessageStyle::Error, &format!("Failed to open link: {err}"))?;
                }
                self.restore_previous_palette(renderer, previous)?;
                Ok(Some(InlineLoopAction::Continue))
            }
            Some(UrlGuardDecision::Deny) => {
                self.restore_previous_palette(renderer, previous)?;
                Ok(Some(InlineLoopAction::Continue))
            }
            _ => {
                self.show_url_guard(renderer, &prompt);
                *self.palette.state = Some(ActivePalette::UrlGuard { prompt, previous });
                Ok(Some(InlineLoopAction::Continue))
            }
        }
    }

    fn handle_url_guard_cancel(&mut self, renderer: &mut AnsiRenderer) -> Result<bool> {
        if !matches!(self.palette.state.as_ref(), Some(ActivePalette::UrlGuard { .. })) {
            return Ok(false);
        }

        let Some(ActivePalette::UrlGuard { previous, .. }) = self.palette.state.take() else {
            return Ok(false);
        };

        self.restore_previous_palette(renderer, previous)?;
        Ok(true)
    }

    fn show_url_guard(&mut self, renderer: &mut AnsiRenderer, prompt: &UrlGuardPrompt) {
        renderer.show_list_modal(
            URL_GUARD_TITLE,
            prompt.lines(),
            prompt.items(),
            Some(prompt.default_selection()),
            None,
        );
    }

    fn restore_previous_palette(
        &mut self,
        renderer: &mut AnsiRenderer,
        previous: Option<Box<ActivePalette>>,
    ) -> Result<()> {
        let Some(previous) = previous else {
            return Ok(());
        };

        self.restore_palette(renderer, *previous)
    }

    fn restore_palette(&mut self, renderer: &mut AnsiRenderer, palette: ActivePalette) -> Result<()> {
        match palette {
            ActivePalette::Theme { mode, original_theme_id, original_diff_palette } => {
                if show_theme_palette(renderer, mode)? {
                    *self.palette.state = Some(ActivePalette::Theme { mode, original_theme_id, original_diff_palette });
                }
            }
            ActivePalette::Sessions { mode, listings, limit, show_all } => {
                if show_sessions_palette(renderer, mode, &listings, limit, show_all)? {
                    *self.palette.state = Some(ActivePalette::Sessions { mode, listings, limit, show_all });
                }
            }
            ActivePalette::ForkMode { session_id, listings, limit, show_all } => {
                if show_fork_mode_palette(renderer, &session_id)? {
                    *self.palette.state = Some(ActivePalette::ForkMode { session_id, listings, limit, show_all });
                }
            }
            ActivePalette::Settings { state, .. } => {
                if let Some(pending) = state.pending_secret.as_ref() {
                    self.palette.handle.show_transient(TransientRequest::Wizard(pending.wizard()));
                    *self.palette.state = Some(ActivePalette::Settings { state, esc_armed: false });
                } else if show_settings_palette(renderer, state.as_ref(), None)? {
                    *self.palette.state = Some(ActivePalette::Settings { state, esc_armed: false });
                }
            }
            ActivePalette::UrlGuard { previous, .. } => {
                self.restore_previous_palette(renderer, previous)?;
            }
            ActivePalette::Mode => {}
        }

        Ok(())
    }

    async fn handle_palette_redirect(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: &InlineListSelection,
    ) -> Result<bool> {
        let Some(active) = self.palette.state.as_ref() else {
            return Ok(false);
        };

        match (active, selection) {
            (ActivePalette::Settings { .. }, InlineListSelection::ConfigAction(action))
                if action == ACTION_PICK_MAIN_MODEL =>
            {
                self.palette.state.take();
                self.model_picker.start_picker(renderer).await?;
                Ok(true)
            }
            (ActivePalette::UrlGuard { .. }, _) => Ok(true),
            (ActivePalette::Mode, InlineListSelection::ConfigAction(action))
                if action.starts_with(MODE_ACTION_PREFIX) =>
            {
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn handle_settings_submit(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: &InlineListSelection,
    ) -> Result<Option<InlineLoopAction>> {
        if matches!(self.palette.state.as_ref(), Some(ActivePalette::Settings { state, .. }) if state.pending_secret.is_some())
        {
            return Ok(Some(InlineLoopAction::Continue));
        }
        if let (Some(ActivePalette::Settings { state, esc_armed }), InlineListSelection::ConfigAction(action)) =
            (self.palette.state.as_mut(), selection)
            && let Some(next) = secrets::handle_action(
                state,
                action,
                self.model_picker.config,
                self.model_picker.vt_cfg.as_ref(),
                self.model_picker.provider_client,
            )
        {
            *esc_armed = false;
            let view = state.view_path.clone();
            state.remember_selection(view.as_deref(), selection.clone());
            match next {
                SecretPaletteAction::Prompt(wizard) => {
                    self.model_picker.handle.show_transient(TransientRequest::Wizard(wizard))
                }
                SecretPaletteAction::Refresh => {
                    show_settings_palette(renderer, state.as_ref(), Some(selection.clone()))?;
                }
            }
            return Ok(Some(InlineLoopAction::Continue));
        }
        if let (Some(ActivePalette::Settings { state, .. }), InlineListSelection::ConfigAction(action)) =
            (self.palette.state.as_mut(), selection)
            && let Some(path) = action.strip_prefix(ACTION_PREFIX_EDIT)
        {
            let current = begin_string_edit(state, path)?;
            self.model_picker
                .handle
                .show_transient(TransientRequest::Wizard(string_editor_overlay(path, current)));
            return Ok(Some(InlineLoopAction::Continue));
        }

        match (self.palette.state.as_ref(), selection) {
            (Some(ActivePalette::Settings { .. }), InlineListSelection::ConfigAction(action))
                if action == ACTION_CONFIGURE_EDITOR =>
            {
                self.palette.state.take();
                Ok(Some(InlineLoopAction::Submit("/config tools.editor".into())))
            }
            (Some(ActivePalette::Settings { .. }), InlineListSelection::ConfigAction(action))
                if action == ACTION_DIAGNOSE_FIX =>
            {
                self.palette.state.take();
                Ok(Some(InlineLoopAction::Submit("/doctor".into())))
            }
            _ => Ok(None),
        }
    }
}

struct PaletteCoordinator<'a> {
    state: &'a mut Option<ActivePalette>,
    handle: &'a InlineHandle,
}

impl<'a> PaletteCoordinator<'a> {
    async fn handle_submit(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: InlineListSelection,
        config: &mut CoreAgentConfig,
        vt_cfg: &mut Option<VTCodeConfig>,
        provider_client: &dyn uni::LLMProvider,
        session_bootstrap: &SessionBootstrap,
        full_auto: bool,
    ) -> Result<InlineLoopAction> {
        if let Some(active) = self.state.take() {
            match (&active, &selection) {
                (
                    ActivePalette::Sessions { mode: SessionPaletteMode::Resume, .. },
                    InlineListSelection::Session(session_id),
                ) => {
                    renderer.line(MessageStyle::Info, &format!("Resuming session: {session_id}"))?;
                    return Ok(InlineLoopAction::ResumeSession(session_id.clone()));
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
                    show_fork_mode_palette(renderer, session_id)?;
                    *self.state = Some(ActivePalette::ForkMode {
                        session_id: session_id.clone(),
                        listings: listings.clone(),
                        limit: *limit,
                        show_all: *show_all,
                    });
                    return Ok(InlineLoopAction::Continue);
                }
                (ActivePalette::ForkMode { .. }, InlineListSelection::SessionForkMode { session_id, summarize }) => {
                    let mode_label = if *summarize { "summarized" } else { "full-copy" };
                    renderer.line(MessageStyle::Info, &format!("Forking session: {session_id} ({mode_label})"))?;
                    return Ok(InlineLoopAction::ForkSession {
                        session_id: session_id.clone(),
                        summarize: *summarize,
                    });
                }
                (ActivePalette::Mode, InlineListSelection::ConfigAction(action))
                    if action.starts_with(MODE_ACTION_PREFIX) =>
                {
                    let agent_name = action.trim_prefix(MODE_ACTION_PREFIX);
                    return Ok(InlineLoopAction::SelectPrimaryAgent { name: Some(agent_name.to_string()) });
                }
                _ => {}
            }

            let restore = handle_palette_selection(
                active,
                selection,
                renderer,
                self.handle,
                config,
                vt_cfg,
                provider_client,
                session_bootstrap,
                full_auto,
            )
            .await?;
            if let Some(state) = restore {
                *self.state = Some(state);
            }
            return Ok(InlineLoopAction::Continue);
        }

        // No active palette: this is a Selection event from a floating overlay
        // (e.g. subagent inspector, threads modal) whose own event loop has already
        // exited. Silently ignore it -- the overlay was already closed when the
        // event was emitted.
        tracing::debug!("Palette selection {:?} dropped -- no active palette (floating overlay event)", selection);

        Ok(InlineLoopAction::Continue)
    }

    fn handle_cancel(&mut self, renderer: &mut AnsiRenderer) -> Result<()> {
        if let Some(active) = self.state.take() {
            let restore = handle_palette_cancel(active, renderer, self.handle)?;
            if let Some(state) = restore {
                *self.state = Some(state);
            }
        }

        Ok(())
    }

    fn handle_preview(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: InlineListSelection,
    ) -> Result<InlineLoopAction> {
        if let Some(active) = self.state.take() {
            let restore = handle_palette_preview(active, selection, renderer, self.handle)?;
            if let Some(state) = restore {
                *self.state = Some(state);
            }
        }

        Ok(InlineLoopAction::Continue)
    }
}

struct ModelPickerCoordinator<'a> {
    state: &'a mut Option<ModelPickerState>,
    header_context: &'a mut InlineHeaderContext,
    config: &'a mut CoreAgentConfig,
    vt_cfg: &'a mut Option<VTCodeConfig>,
    provider_client: &'a mut Box<dyn uni::LLMProvider>,
    session_bootstrap: &'a SessionBootstrap,
    handle: &'a InlineHandle,
    full_auto: bool,
    compaction: ModelSwitchCompactionTargets<'a>,
}

impl<'a> ModelPickerCoordinator<'a> {
    async fn start_picker(&mut self, renderer: &mut AnsiRenderer) -> Result<()> {
        if self.state.is_some() {
            renderer.line(
                MessageStyle::Error,
                "A model picker session is already active. Complete or cancel it before starting another.",
            )?;
            return Ok(());
        }

        let reasoning = self
            .vt_cfg
            .as_ref()
            .map(|cfg| cfg.agent.reasoning_effort)
            .unwrap_or(self.config.reasoning_effort);
        let service_tier = self.vt_cfg.as_ref().and_then(|cfg| cfg.provider.openai.service_tier);
        let workspace_hint = Some(self.config.workspace.clone());
        let picker_start = {
            let loading_spinner = if renderer.supports_inline_ui() {
                let spinner = PlaceholderSpinner::new(self.handle, None, None, "Loading model lists...");
                spinner.set_defer_restore(true);
                Some(spinner)
            } else {
                renderer.line(MessageStyle::Info, "Loading model lists...")?;
                None
            };
            let result = ModelPickerState::new(
                renderer,
                self.vt_cfg.clone(),
                reasoning,
                service_tier,
                workspace_hint,
                self.config.provider.clone(),
                self.config.model.clone(),
            )
            .await;
            if let Some(ref s) = loading_spinner {
                // Explicitly restore after loading is done (override defer_restore).
                s.finish_with_restore(true);
            }
            drop(loading_spinner);
            result
        };

        match picker_start {
            Ok(ModelPickerStart::InProgress(picker)) => {
                *self.state = Some(picker);
            }
            Ok(ModelPickerStart::Completed { state, selection }) => {
                if let Err(err) = finalize_model_selection(
                    renderer,
                    &state,
                    selection,
                    self.config,
                    self.vt_cfg,
                    self.provider_client,
                    self.session_bootstrap,
                    self.handle,
                    self.header_context,
                    self.full_auto,
                    ModelSwitchCompactionTargets {
                        history: self.compaction.history,
                        session_stats: self.compaction.session_stats,
                        context_manager: self.compaction.context_manager,
                        session_id: self.compaction.session_id,
                        thread_id: self.compaction.thread_id,
                        lifecycle_hooks: self.compaction.lifecycle_hooks,
                        harness_emitter: self.compaction.harness_emitter,
                    },
                )
                .await
                {
                    renderer.line(MessageStyle::Error, &format!("Failed to apply model selection: {err}"))?;
                }
            }
            Ok(ModelPickerStart::Exit) => {
                *self.state = None;
            }
            Err(err) => {
                renderer.line(MessageStyle::Error, &format!("Failed to start model picker: {err}"))?;
            }
        }

        Ok(())
    }

    async fn handle_submit(
        &mut self,
        renderer: &mut AnsiRenderer,
        selection: InlineListSelection,
    ) -> Result<ModelPickerOutcome> {
        let Some(picker) = self.state.as_mut() else {
            return Ok(ModelPickerOutcome::ForwardToPalette(selection));
        };

        let progress = picker.handle_list_selection(renderer, selection)?;
        match progress {
            ModelPickerProgress::InProgress => {}
            ModelPickerProgress::NeedsRefresh => {
                picker.refresh_dynamic_models(renderer).await?;
                return Ok(ModelPickerOutcome::SkipPalette);
            }
            ModelPickerProgress::Cancelled => {
                *self.state = None;
                if !renderer.supports_inline_ui() {
                    renderer.line(MessageStyle::Info, "Model picker cancelled.")?;
                }
            }
            ModelPickerProgress::ExternalPreset(preset) => {
                let Some(picker_state) = self.state.take() else {
                    warn!("Model picker selected an external agent but no state was available");
                    return Ok(ModelPickerOutcome::Continue);
                };
                if let Err(err) = picker_state.persist_external_preset(preset).await {
                    renderer
                        .line(MessageStyle::Error, &format!("Could not save the external agent selection: {err}"))?;
                }
            }
            ModelPickerProgress::Completed(selection) => {
                let Some(picker_state) = self.state.take() else {
                    warn!("Model picker completed but no state was available");
                    return Ok(ModelPickerOutcome::Continue);
                };
                if let Err(err) = finalize_model_selection(
                    renderer,
                    &picker_state,
                    selection,
                    self.config,
                    self.vt_cfg,
                    self.provider_client,
                    self.session_bootstrap,
                    self.handle,
                    self.header_context,
                    self.full_auto,
                    ModelSwitchCompactionTargets {
                        history: self.compaction.history,
                        session_stats: self.compaction.session_stats,
                        context_manager: self.compaction.context_manager,
                        session_id: self.compaction.session_id,
                        thread_id: self.compaction.thread_id,
                        lifecycle_hooks: self.compaction.lifecycle_hooks,
                        harness_emitter: self.compaction.harness_emitter,
                    },
                )
                .await
                {
                    renderer.line(MessageStyle::Error, &format!("Failed to apply model selection: {err}"))?;
                }
            }
        }

        Ok(ModelPickerOutcome::Continue)
    }

    fn handle_cancel(&mut self, renderer: &mut AnsiRenderer) -> Result<bool> {
        if self.state.take().is_some() {
            if !renderer.supports_inline_ui() {
                renderer.line(MessageStyle::Info, "Model picker cancelled.")?;
            }
            return Ok(true);
        }

        Ok(false)
    }
}

enum ModelPickerOutcome {
    Continue,
    ForwardToPalette(InlineListSelection),
    SkipPalette,
}
