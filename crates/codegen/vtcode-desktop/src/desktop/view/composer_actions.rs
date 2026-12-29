//! Composer behavior: slash actions, suggestions, and composer pickers.
use super::composer_controls::{
    ComposerTriggerKind, DesktopSlashAction, composer_trigger, effort_at, effort_slider_value_changed, position_at,
};
use super::composer_render::{COMPOSER_COMPACT_MAX_LINES, COMPOSER_MIN_LINES};
use super::*;

impl DesktopView {
    /// Re-tokenize the live draft and re-apply its token decorations. Edits
    /// move existing ranges, but token boundaries change with the text, and
    /// programmatic `set_value` emits no `Change`; both paths call this.
    pub(super) fn refresh_composer_decorations(&mut self, cx: &mut Context<Self>) {
        let styles = self.composer_panel.composer_highlight_styles;
        let text = self.composer_panel.composer.read(cx).value();
        let decorations = composer_highlight::prompt_decorations(text.as_ref(), &styles);
        self.composer_panel
            .composer
            .update(cx, |composer, cx| composer.set_decorations(decorations, cx));
    }

    /// True when the draft needs more than the compact row budget.
    pub(super) fn composer_over_row_limit(&self, cx: &App) -> bool {
        self.composer_draft_rows(cx) > COMPOSER_COMPACT_MAX_LINES
    }

    /// Rows of the compact surface: the draft's own, within the compact range.
    pub(super) fn composer_compact_rows(&self, cx: &App) -> usize {
        self.composer_draft_rows(cx)
            .clamp(COMPOSER_MIN_LINES, COMPOSER_COMPACT_MAX_LINES)
    }

    fn composer_draft_rows(&self, cx: &App) -> usize {
        self.composer_panel.composer.read(cx).display_map().wrap_row_count()
    }

    /// Resolve the composer surface each render: `(expanded, auto_expanded)`.
    /// Deriving this from the current draft instead of an event covers programmatic
    /// edits (`set_value` emits no `Change`) and window resizes alike. A stale
    /// manual-collapse override retires as soon as the draft fits again.
    pub(super) fn composer_expansion(&self, cx: &App) -> (bool, bool) {
        let over = self.composer_over_row_limit(cx);
        if !over {
            self.composer_panel.composer_collapse_override.set(false);
        }
        let auto =
            over && !self.composer_panel.composer_expanded && !self.composer_panel.composer_collapse_override.get();
        (self.composer_panel.composer_expanded || auto, auto)
    }

    /// Toggle the tall composer surface used to edit long prompts. The same
    /// `TextareaState` backs both sizes, so drafts and undo history survive.
    /// A manual collapse while the draft is over the row limit suppresses
    /// auto-expansion until the draft shrinks back down.
    pub(super) fn toggle_composer_expanded(&mut self, cx: &mut Context<Self>) {
        let (expanded, _) = self.composer_expansion(cx);
        if expanded {
            self.composer_panel
                .composer_collapse_override
                .set(self.composer_over_row_limit(cx));
            self.composer_panel.composer_expanded = false;
        } else {
            self.composer_panel.composer_expanded = true;
            self.composer_panel.composer_collapse_override.set(false);
        }
        cx.notify();
    }

    /// Start the workspace mention scan in the background unless the list is
    /// current. The walk blocks for tens of milliseconds on large trees, so
    /// it never runs on the UI thread; the token guards against a workspace
    /// switch landing stale results. Every surface that lists these files
    /// calls this when it opens.
    pub(super) fn ensure_mention_scan(&mut self, cx: &mut Context<Self>) {
        if self.mention_files_scanned || self.mention_scan_task.is_some() {
            return;
        }
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        self.mention_scan_token = self.mention_scan_token.wrapping_add(1);
        let token = self.mention_scan_token;
        self.mention_scan_task = Some(cx.spawn(async move |view, cx| {
            let files = cx
                .background_spawn(async move { crate::desktop::files::scan_mention_files(&workspace) })
                .await;
            let _updated = view.update_in(cx, |view, window, cx| {
                view.mention_scan_task = None;
                if view.mention_scan_token == token {
                    view.mention_files = files;
                    view.mention_files_scanned = true;
                    view.refresh_command_palette_files();
                    view.refresh_file_mentions(window, cx);
                }
                cx.notify();
            });
        }));
    }

    /// Files on disk may have moved: list them again the next time they are
    /// needed, or now when something is already waiting for them. The current
    /// list stays usable until then.
    pub(super) fn mention_files_changed(&mut self, cx: &mut Context<Self>) {
        self.mention_files_scanned = false;
        self.mention_scan_token = self.mention_scan_token.wrapping_add(1);
        if self.mention_scan_task.take().is_some() {
            self.ensure_mention_scan(cx);
        }
    }

    /// Release the model-options slider and its subscriptions as one unit, so a
    /// stale observed value cannot suppress the first repaint after reopening.
    pub(super) fn release_effort_slider(&mut self) {
        self.appearance_controls._effort_slider_subscriptions.clear();
        self.appearance_controls.effort_slider = None;
        self.appearance_controls.observed_effort_slider_value = None;
    }

    fn clear_submitted_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_panel
            .composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.refresh_composer_decorations(cx);
        self.reset_history_recall();
    }

    pub(super) fn handle_desktop_slash_action(
        &mut self,
        action: DesktopSlashAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            DesktopSlashAction::StopTurn => {
                self.clear_submitted_command(window, cx);
                if self.running {
                    self.cancel_turn(cx);
                } else {
                    self.status = rust_i18n::t!("app.composer.no_turn_to_stop").to_string();
                    cx.notify();
                }
                true
            }
            DesktopSlashAction::NewSession => {
                if self.create_session_from_ui(window, cx) {
                    self.clear_submitted_command(window, cx);
                }
                true
            }
            DesktopSlashAction::CloseSession => {
                if self.selected_session_id.is_some() {
                    if self.close_session_from_ui(window, cx) {
                        self.clear_submitted_command(window, cx);
                    }
                } else {
                    self.status = rust_i18n::t!("app.composer.no_thread_to_close").to_string();
                    self.clear_submitted_command(window, cx);
                    cx.notify();
                }
                true
            }
            DesktopSlashAction::ModelPicker => {
                if !self.session_change_allowed(None) || self.attachment_panel.attachments_picker_open {
                    return false;
                }
                self.clear_submitted_command(window, cx);
                self.open_model_palette(window, cx);
                true
            }
            DesktopSlashAction::History => {
                self.clear_submitted_command(window, cx);
                self.open_prompt_history(window, cx);
                true
            }
            DesktopSlashAction::Configuration(target) => {
                self.clear_submitted_command(window, cx);
                self.open_config_link(target, window, cx);
                true
            }
            DesktopSlashAction::Settings(tab) => {
                if self.palette_panel.palette.is_some() {
                    self.close_palette(window, cx);
                }
                self.settings_page.settings_tab = tab.unwrap_or(settings::SettingsTab::Appearance);
                self.clear_submitted_command(window, cx);
                self.open_settings(window, cx);
                if self.settings_page.settings_tab == settings::SettingsTab::VtCode {
                    self.refresh_login_item_status(cx);
                }
                // open_settings early-returns (without notifying) when
                // Settings is already open; the tab switch and refresh
                // above still need a render.
                cx.notify();
                true
            }
            DesktopSlashAction::Permissions => {
                if !self.can_select_session_options() {
                    return false;
                }
                self.clear_submitted_command(window, cx);
                self.open_permissions(window, cx);
                true
            }
            DesktopSlashAction::Modes => {
                if !self.can_select_session_options() {
                    return false;
                }
                self.clear_submitted_command(window, cx);
                self.open_modes(window, cx);
                true
            }
            DesktopSlashAction::Files(filter) => {
                if self.workspace.is_none() {
                    self.error = Some(rust_i18n::t!("app.composer.choose_workspace_files").to_string());
                    cx.notify();
                    return true;
                }
                self.composer_panel
                    .composer
                    .update(cx, |input, cx| input.set_value(format!("@{filter}"), window, cx));
                self.refresh_composer_decorations(cx);
                self.ensure_mention_scan(cx);
                self.update_composer_suggestions(window, cx);
                true
            }
            DesktopSlashAction::FastMode(enable) => {
                let Some(options) = self.session_options().filter(|options| options.fast_mode_supported) else {
                    return false;
                };
                let enable = enable.unwrap_or(!options.fast_mode_enabled);
                if self.select_session_options(
                    protocol::SessionOptionsSelectParams { fast_mode: Some(enable), ..Default::default() },
                    cx,
                ) {
                    self.clear_submitted_command(window, cx);
                }
                true
            }
            DesktopSlashAction::Theme(theme) => {
                if let Some(theme) = theme {
                    // Theme ids are lowercase; the CLI lowercases before lookup
                    // (`handle_theme_command`), so mirror that instead of
                    // rejecting a capitalized id the CLI would accept.
                    let canonical = theme.to_ascii_lowercase();
                    // `mode_for_id` covers the palette catalog plus the
                    // system-light/system-dark sentinels the picker accepts;
                    // `find` alone would reject the sentinels here.
                    if themes::mode_for_id(&canonical).is_none() {
                        self.clear_submitted_command(window, cx);
                        self.error =
                            Some(rust_i18n::t!("app.composer.theme_unavailable", theme = theme.as_str()).to_string());
                        cx.notify();
                        return true;
                    }
                    self.clear_submitted_command(window, cx);
                    self.apply_theme(canonical, window, cx);
                    self.sync_theme_to_cli(cx);
                } else {
                    self.settings_page.settings_tab = settings::SettingsTab::Appearance;
                    self.clear_submitted_command(window, cx);
                    self.open_settings(window, cx);
                    // Already-open settings early-return above without
                    // notifying; the tab switch still needs a render.
                    cx.notify();
                }
                true
            }
            DesktopSlashAction::Help => {
                self.clear_submitted_command(window, cx);
                self.open_command_palette(window, cx);
                true
            }
            DesktopSlashAction::Splash => {
                self.clear_submitted_command(window, cx);
                self.open_settings(window, cx);
                true
            }
            DesktopSlashAction::Cli => {
                self.clear_submitted_command(window, cx);
                self.open_cli_handoff(cx);
                true
            }
            DesktopSlashAction::Desktop => {
                self.clear_submitted_command(window, cx);
                // English literal: the repo does not add locale keys without
                // full native-quality translations.
                self.status = "You are already using VT Code Desktop.".to_string();
                cx.notify();
                true
            }
            DesktopSlashAction::Goal(args) => {
                self.clear_submitted_command(window, cx);
                self.execute_goal_command(args, window, cx)
            }
            DesktopSlashAction::Go(target) => {
                if target.trim().is_empty() {
                    self.clear_submitted_command(window, cx);
                    self.open_goto_palette(window, cx);
                    return true;
                }
                self.clear_submitted_command(window, cx);
                self.error = Some(rust_i18n::t!(i18n::ERRORS_UNKNOWN_DESTINATION, target = target.trim()).to_string());
                cx.notify();
                true
            }
        }
    }

    pub(super) fn render_workspace_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let current_label = self
            .workspace_file_name()
            .unwrap_or_else(|| rust_i18n::t!("app.workspace.choose_folder").to_string());
        let disabled = !self.workspace_switch_idle()
            || self.submissions.retained_submission.is_some()
            || self.workspace_selection.workspace_picker_open;
        let trigger = desktop_ghost_button("composer-workspace")
            .icon(IconName::Folder)
            .label(current_label.clone())
            .small()
            .max_w(px(240.))
            .overflow_hidden()
            .accessibility_label(current_label)
            .tooltip(rust_i18n::t!("app.workspace.choose_or_recent").to_string())
            .desktop_disabled(disabled);

        workspace_picker_popover(
            "composer-workspace-popover",
            WorkspacePickerSurface::Composer,
            self.workspace_selection.workspace_picker_popover == Some(WorkspacePickerSurface::Composer),
            trigger,
            cx.entity().downgrade(),
            self.visible_recent_workspaces(),
            self.workspace.as_ref().map(|path| path.display().to_string()),
            disabled,
        )
        .into_any_element()
    }

    pub(super) fn open_add_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_palette_kind(PaletteKind::AddContext, window, cx) {
            return;
        }
        if self.workspace.is_none()
            || self.attachment_panel.attachments_picker_open
            || self.session_load.session_request.is_some()
        {
            return;
        }
        self.show_palette(PaletteKind::AddContext, Vec::new(), window, cx);
        self.ensure_mention_scan(cx);
        if !self.composer_panel.resources_loaded && !self.composer_panel.resources_loading && self.session_change_idle()
        {
            self.composer_panel.resources_loading = self.request(protocol::method::COMPOSER_RESOURCES, json!({}));
            if !self.composer_panel.resources_loading {
                self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
                cx.notify();
            }
        }
    }

    /// Whether Tab enqueues the draft (TUI Tab-to-queue parity): a
    /// non-empty draft with no picker claiming Tab and no silent submit
    /// block. Otherwise Tab keeps native focus navigation.
    pub(super) fn tab_enqueue_allowed(&self, cx: &App) -> bool {
        self.palette_panel.palette.is_none()
            && !self.attachment_panel.attachments_picker_open
            && self.submissions.retained_submission.is_none()
            && self.submit_allowed()
            && !self.composer_panel.composer.read(cx).value().trim().is_empty()
    }

    pub(super) fn handle_composer_enter(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if action.secondary {
            // Cmd+Enter carries the batched-queue intent: leave it for the
            // QueueBatched binding instead of submitting a standalone turn.
            cx.propagate();
            return;
        }
        match self.palette_panel.palette_kind {
            PaletteKind::FileMentions => {
                if !self.accept_composer_suggestion(window, cx) {
                    self.submit_or_jump_to_latest(window, cx);
                }
            }
            PaletteKind::PromptHistory => {
                if !self.accept_composer_suggestion(window, cx) {
                    // Empty history or a filter matching nothing: Enter
                    // submits the draft instead of dying silently.
                    self.close_palette(window, cx);
                    self.submit_or_jump_to_latest(window, cx);
                }
            }
            PaletteKind::SlashCommands => {
                let _accepted = self.accept_composer_suggestion(window, cx);
                self.submit_or_jump_to_latest(window, cx);
            }
            _ => self.submit_or_jump_to_latest(window, cx),
        }
    }

    /// Plain-Enter submit with viewport reconciliation: a non-empty draft
    /// while scrolled away from the tail first jumps to the latest message
    /// (draft and focus preserved) instead of submitting; the next Enter
    /// submits. The Send and Queue buttons keep explicit queue semantics;
    /// only Enter detours and requests live steering for eligible busy text.
    fn submit_or_jump_to_latest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.composer_panel.composer.read(cx).value().to_string();
        if !draft.trim().is_empty() && !self.message_scroller.read(cx).is_following_tail() {
            self.transcript.follow_latest();
            cx.notify();
            return;
        }
        self.submit_steered_prompt(window, cx);
    }

    pub(super) fn open_model_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_palette_kind(PaletteKind::ModelOptions, window, cx) {
            return;
        }
        if !self.session_change_allowed(None) || self.attachment_panel.attachments_picker_open {
            return;
        }
        self.show_palette(PaletteKind::ModelOptions, Vec::new(), window, cx);
        // Reopening must not reuse a previous knob: the fallback paths below
        // leave the slider untouched, so a stale range would mislabel the new
        // levels.
        self.release_effort_slider();
        let Some(config) = self.configuration.as_ref() else {
            return;
        };
        let Some(options) = config.session_options.as_ref() else {
            return;
        };
        let levels = self.visible_effort_levels();
        if options.supported_efforts.len() > 8 {
            return;
        }
        let Some(selected) = levels.iter().position(|effort| effort == &options.reasoning_effort) else {
            // An inherited CLI value can be unsupported after a model switch. Offer
            // explicit valid choices without pretending that the knob is already set.
            // These ignore the visibility preference: the user must pick a level
            // the route actually supports.
            if options.supported_efforts.is_empty() {
                return;
            }
            let entries = options
                .supported_efforts
                .iter()
                .map(|effort| {
                    command(
                        rust_i18n::t!("app.composer.use_effort", effort = effort.as_str()).to_string(),
                        PaletteAction::SelectSessionOptions(protocol::SessionOptionsSelectParams {
                            reasoning_effort: Some(effort.clone()),
                            ..Default::default()
                        }),
                    )
                })
                .collect();
            self.palette_panel.palette_groups =
                share_palette_commands(vec![(rust_i18n::t!("app.composer.palette_group_effort").to_string(), entries)]);
            cx.notify();
            return;
        };
        if levels.len() < 2 {
            return;
        }
        let provider = config.provider.clone();
        let model = config.model.clone();
        let slider = cx.new(|_| {
            gpui_kit::component::slider::SliderState::new()
                .min(0.)
                .max((levels.len() - 1) as f32)
                .step(1.)
                .default_value(selected as f32)
        });
        self.appearance_controls.observed_effort_slider_value = Some(slider.read(cx).value());
        let palette_id = self.palette_panel.palette.as_ref().map(|state| state.entity_id());
        let slider_observation = cx.observe(&slider, |view, slider, cx| {
            let value = slider.read(cx).value();
            if effort_slider_value_changed(&mut view.appearance_controls.observed_effort_slider_value, value) {
                cx.notify();
            }
        });
        let slider_events = cx.subscribe_in(&slider, window, move |_view, _, event, window, cx| {
            // The observer above invalidates the view when slider state changes;
            // this typed event only commits a released value to the CLI.
            if let gpui_kit::component::slider::SliderEvent::Release(value) = event {
                let Some(effort) = effort_at(&levels, value.start()).cloned() else {
                    return;
                };
                let provider = provider.clone();
                let model = model.clone();
                let revert_levels = levels.clone();
                // Deferred past the emit: the subscription borrows the view,
                // so the commit runs after the current update releases it.
                cx.defer_in(window, move |view, window, cx| {
                    if view.palette_panel.palette_kind != PaletteKind::ModelOptions
                        || view.palette_panel.palette.as_ref().map(|state| state.entity_id()) != palette_id
                        || !view.model_is_current(&provider, &model)
                    {
                        return;
                    }
                    let params = protocol::SessionOptionsSelectParams {
                        reasoning_effort: Some(effort),
                        ..Default::default()
                    };
                    let selected = view.select_session_options(params.clone(), cx);
                    if selected {
                        // A committed effort choice completes the picker:
                        // dismiss it and restore focus instead of leaving
                        // the knob open for another adjustment.
                        view.close_palette(window, cx);
                        return;
                    }
                    if !view.session_option_is_current(&params) {
                        // Blocked by a pending request. Revert the knob to
                        // the CLI value so the panel never shows an
                        // uncommitted level as selected. No commit means
                        // the panel stays open for a retry.
                        let current = view.session_options().and_then(|options| {
                            revert_levels.iter().position(|level| level == &options.reasoning_effort)
                        });
                        if let Some(index) = current
                            && let Some(slider) = view.appearance_controls.effort_slider.clone()
                        {
                            slider.update(cx, |state, cx| state.set_value(index as f32, window, cx));
                        }
                    }
                });
            }
        });
        self.appearance_controls.effort_slider = Some(slider);
        self.appearance_controls._effort_slider_subscriptions = vec![slider_observation, slider_events];
        cx.notify();
    }
}

mod suggestions;

#[cfg(test)]
mod tests;
