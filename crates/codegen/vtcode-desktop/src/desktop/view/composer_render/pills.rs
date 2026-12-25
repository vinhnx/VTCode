//! Composer pill buttons: model, effort, policy, and attach.

use super::*;

impl DesktopView {
    pub(super) fn composer_trigger_pill(
        &self,
        pill: ComposerPill,
        element: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.entity().downgrade();
        div()
            .min_w_0()
            .on_prepaint(move |bounds, _, cx| {
                let _updated = view.update(cx, |view, _| view.composer_panel.composer_pill_bounds.set(pill, bounds));
            })
            .child(element)
            .into_any_element()
    }

    /// Model picker button, shared by every composer mode. Call sites add
    /// their own width and fade. The processing tier uses the filled badge in
    /// all modes; reasoning effort has its own pill (`render_effort_button`),
    /// so the model pill opens the model list, not the effort panel.
    pub(in crate::desktop::view) fn render_model_button(&self, cx: &Context<Self>) -> Button {
        let current_model = self
            .configuration
            .as_ref()
            .map(|configuration| {
                self.model_display_name(&configuration.provider, &configuration.model)
                    .map(str::to_owned)
                    .unwrap_or_else(|| configuration.model.clone())
            })
            .unwrap_or_else(|| rust_i18n::t!(i18n::COMPOSER_CHOOSE_MODEL).to_string());
        let selected_speed = self
            .session_options()
            .and_then(|options| options.speed.as_deref())
            .map(composer_controls::runtime_option_label);
        let running_local = self.configuration.as_ref().is_some_and(|configuration| {
            vtcode_commons::local_backends::is_local_model_route(&configuration.provider, &configuration.model)
        });
        let model_summary = std::iter::once(current_model.as_str())
            .chain(selected_speed.as_deref())
            .collect::<Vec<_>>()
            .join(display::MIDDOT);
        let model_label = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .child(div().min_w_0().max_w(px(176.)).truncate().font_medium().child(current_model))
            .when(running_local, |row| row.child(composer_controls::local_model_badge(cx)))
            .when_some(selected_speed, |row, speed| row.child(composer_controls::processing_tier_badge(&speed, cx)));
        desktop_ghost_button("pick-model")
            .accessibility_label(model_summary)
            .child(model_label)
            .dropdown_caret(true)
            .open(self.palette_open_for(&[PaletteKind::Models]))
            .small()
            .overflow_hidden()
            .tooltip_with_action(
                rust_i18n::t!("app.composer.choose_model_tooltip").to_string(),
                &OpenModelPicker,
                Some(key_context::DESKTOP),
            )
            .desktop_disabled(!self.model_selection_allowed())
            .dispatches_desktop_action(OpenModelPicker, self.focus_handle.clone())
    }

    /// Reasoning-effort picker button: the model pill's neighbor. Opens the
    /// effort panel (`PaletteKind::ModelOptions`) without touching the model
    /// selection, under the same gate the combined model pill used — the
    /// panel renders its own fallback rows where the route's effort levels
    /// are missing or unsupported.
    pub(in crate::desktop::view) fn render_effort_button(&self, _cx: &Context<Self>) -> Button {
        let effort = self
            .session_options()
            .map(|options| composer_controls::runtime_option_label(&options.reasoning_effort))
            .unwrap_or_else(|| rust_i18n::t!(i18n::CONFIGURATION_LOADING_VALUE).to_string());
        desktop_ghost_button("composer-effort")
            .accessibility_label(rust_i18n::t!(i18n::COMPOSER_REASONING_EFFORT, effort = effort.as_str()).to_string())
            .child(
                div()
                    .id("composer-effort-label")
                    .test_support()
                    .truncate()
                    .font_medium()
                    .child(effort),
            )
            .dropdown_caret(true)
            .open(self.palette_open_for(&[PaletteKind::ModelOptions]))
            .small()
            .min_w_0()
            .max_w(px(160.))
            .overflow_hidden()
            .tooltip_with_action(
                rust_i18n::t!("app.composer.reasoning_effort_generic").to_string(),
                &OpenEffortPicker,
                Some(key_context::DESKTOP),
            )
            .desktop_disabled(!self.model_selection_allowed())
            .dispatches_desktop_action(OpenEffortPicker, self.focus_handle.clone())
    }

    /// Whether the mode and effort pills have, or will soon have, a value.
    /// Both come from the workspace service, so without a folder there is
    /// nothing to choose and nothing is loading.
    pub(in crate::desktop::view) fn session_options_expected(&self) -> bool {
        self.workspace.is_some() || self.workspace_selection.workspace_selection_pending || self.connecting()
    }

    /// Execution-policy picker button shared by the normal composer and the
    /// zen option cluster.
    pub(in crate::desktop::view) fn render_policy_button(&self, cx: &Context<Self>) -> Button {
        let permission_mode = self.session_options().map(|options| options.permission_mode);
        let sandbox = self.configuration.as_ref().and_then(|config| config.sandbox.as_deref());
        let (policy, policy_label) = match (permission_mode, sandbox) {
            (Some(mode), _) => {
                let label = session_options::permission_mode_label(mode);
                (label.clone(), label)
            }
            (None, Some(policy)) => (policy.to_owned(), policy.to_owned()),
            (None, None) => (
                rust_i18n::t!("app.composer.permissions_unavailable").to_string(),
                rust_i18n::t!("app.composer.policy").to_string(),
            ),
        };
        let (permission_icon, permission_icon_color) =
            composer_controls::permission_indicator(permission_mode, cx.theme().colors);
        let selectable = self.can_select_session_options();
        desktop_ghost_button("composer-policy")
            .open(self.palette_open_for(&[PaletteKind::Permissions]))
            .accessibility_label(rust_i18n::t!("app.composer.execution_policy", policy = policy).to_string())
            .tooltip_with_action(
                rust_i18n::t!("app.composer.execution_policy", policy = policy).to_string(),
                &OpenPermissions,
                Some(key_context::DESKTOP),
            )
            // The mode color is live status; a locked picker dims as one piece.
            .icon(Icon::new(permission_icon).when(selectable, |icon| icon.text_color(permission_icon_color)))
            .child(
                div()
                    .id("composer-policy-label")
                    .test_support()
                    .truncate()
                    .font_medium()
                    .child(policy_label.to_string()),
            )
            .dropdown_caret(true)
            .small()
            .min_w_0()
            // The longest English mode name fits; longer translations truncate
            // and the tooltip carries the full name. Zen shares the row with
            // more controls, so a wider cap there would wrap the footer.
            .max_w(px(if self.pane_layout.zen_mode { 224. } else { 272. }))
            .desktop_disabled(!selectable)
            .dispatches_desktop_action(OpenPermissions, self.focus_handle.clone())
    }

    /// Attachments entry point shared by the normal composer and the zen
    /// option cluster: same id, enablement, and picker in both modes.
    pub(in crate::desktop::view) fn render_attach_button(&self, cx: &Context<Self>) -> Button {
        desktop_ghost_button("attach-files")
            .icon(IconName::Plus)
            .accessibility_label(rust_i18n::t!("app.composer.attach_files").to_string())
            .tooltip(rust_i18n::t!("app.composer.attach_files").to_string())
            .small()
            .desktop_disabled(
                self.workspace.is_none()
                    || self.attachment_panel.attachments_picker_open
                    || self.session_load.session_request.is_some(),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.attach_files(window, cx);
            }))
    }

    // NOTE: no computer-use composer button. The composer rows hold a
    // pixel-contract single line (see composer_alignment tests); a fifth
    // labeled button wraps the zen row. Activation lives in Settings →
    // Computer Use (master Switch) and the ⌘K "Computer use: Turn on/off"
}
