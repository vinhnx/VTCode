//! Composer pill buttons: model, effort, policy, attach, and webmcp status.

use super::*;

impl DesktopView {
    /// Trigger pill wrapper: records the pill's window-space bounds at
    /// prepaint every frame. The palette popup mounts at the composer panel
    /// level (mounting inside this subtree detaches its focus trap) and
    /// anchors to the recorded bounds via `anchored().attach`, so the panel
    /// follows the CTA that opened it while keyboard navigation keeps
    /// working.
    pub(super) fn render_webmcp_connection_pill(&self, cx: &mut Context<Self>) -> Button {
        let running = self.webmcp_panel.webmcp_status.as_ref().is_some_and(|status| status.running);
        let button = desktop_ghost_button("composer-cli-webmcp")
            .tooltip(rust_i18n::t!("app.composer.webmcp_tooltip").to_string())
            .small()
            .on_click(cx.listener(|view, _, window, cx| view.open_webmcp_settings(window, cx)));
        if running {
            let label = rust_i18n::t!("app.composer.webmcp_connected").to_string();
            button.icon(IconName::Plug).accessibility_label(label.clone()).child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("composer-webmcp-connected-dot")
                            .test_support()
                            .size(px(6.))
                            .rounded_full()
                            .bg(cx.theme().colors.success),
                    )
                    .child(label),
            )
        } else {
            button
                .icon(IconName::Plug)
                .label(rust_i18n::t!(i18n::COMPOSER_CONTEXT_WEBMCP).to_string())
        }
    }

    pub(super) fn composer_trigger_pill(
        &self,
        pill: ComposerPill,
        element: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.composer_trigger_pill_with_layout(pill, element, false, cx)
    }

    /// Flexible variant for the model trigger when the footer has room for a
    /// single row. The wrapper shares the model button's width cap so a
    /// wrapped trailing cluster stays grouped and popup click-away bounds do
    /// not extend past the visible control. The wrapped fallback restores
    /// shrinkable wrappers so long labels truncate at large text scales.
    pub(super) fn composer_flexible_trigger_pill(
        &self,
        pill: ComposerPill,
        element: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.composer_trigger_pill_with_layout(pill, element, true, cx)
    }

    fn composer_trigger_pill_with_layout(
        &self,
        pill: ComposerPill,
        element: impl IntoElement,
        flexible: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.entity().downgrade();
        div()
            .min_w_0()
            .when(flexible, |pill| pill.flex_1().max_w(px(COMPOSER_MODEL_MAX_WIDTH_PX)))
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
            .when(running_local, |row| row.child(composer_controls::local_model_premium_badge(cx)))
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
        desktop_ghost_button("composer-policy")
            .open(self.palette_open_for(&[PaletteKind::Permissions]))
            .accessibility_label(rust_i18n::t!("app.composer.execution_policy", policy = policy).to_string())
            .tooltip_with_action(
                rust_i18n::t!("app.composer.execution_policy", policy = policy).to_string(),
                &OpenPermissions,
                Some(key_context::DESKTOP),
            )
            .icon(Icon::new(permission_icon).text_color(permission_icon_color))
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
            .max_w(px(224.))
            .desktop_disabled(!self.can_select_session_options())
            .dispatches_desktop_action(OpenPermissions, self.focus_handle.clone())
    }

    /// Attachments entry point shared by the normal composer and the zen
    /// option cluster: same id, enablement, and picker in both modes.
    pub(in crate::desktop::view) fn render_attach_button(&self, cx: &Context<Self>) -> Button {
        desktop_ghost_button("attach-files")
            .icon(IconName::Plus)
            .open(self.attachment_panel.attachment_picker.is_some())
            .accessibility_label(rust_i18n::t!("app.composer.attach_files").to_string())
            .tooltip(rust_i18n::t!("app.composer.attach_files").to_string())
            .small()
            .desktop_disabled(
                self.workspace.is_none()
                    || self.attachment_panel.attachments_picker_open
                    || self.session_load.session_request.is_some(),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_attachment_picker(window, cx);
            }))
    }

    // NOTE: no computer-use composer button. The composer rows hold a
    // pixel-contract single line (see composer_alignment tests); a fifth
    // labeled button wraps the zen row. Activation lives in Settings →
    // Computer Use (master Switch) and the ⌘K "Computer use: Turn on/off"
}
