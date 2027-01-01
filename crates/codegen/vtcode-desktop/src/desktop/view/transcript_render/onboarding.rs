//! First-run onboarding panel: guided permission and agent setup.
//!
//! Rendered inside the welcome prelude for every workspace that has not been
//! set up yet. The panel retires only when the user declares themselves ready
//! or has confirmed both actionable recommendations, so a single choice never
//! dismisses the remaining guidance. The triggers mirror the composer's own
//! picker buttons (current value plus caret, same actions and tooltips), so no
//! protocol calls are introduced.

use super::super::composer_controls::{capitalize_agent_label, permission_indicator};
use super::super::session_options::permission_mode_label;
use super::*;

impl DesktopView {
    /// Show once per workspace until the user is ready or has confirmed every
    /// actionable recommendation. Gated on `session_list_received` so the
    /// panel does not flash while the session list is still loading. Existing
    /// sessions in a newly opened folder do not suppress the panel: completion
    /// is tracked per workspace, not per conversation.
    pub(in crate::desktop::view) fn should_show_onboarding(&self) -> bool {
        if self.workspace.is_none() || !self.session_list.session_list_received || self.should_show_trust_wizard() {
            return false;
        }
        self.permission_workspace_key()
            .is_none_or(|key| !self.preferences.onboarding_done(&key))
    }

    /// Retire the setup panel at the user's explicit request and remember the
    /// choice for this workspace so reopening it stays clean.
    pub(in crate::desktop::view) fn complete_onboarding(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.permission_workspace_key()
            && self.preferences.complete_onboarding(&key)
        {
            if let Err(error) = self.preferences.try_save() {
                self.error =
                    Some(rust_i18n::t!("app.welcome.onboarding_save_failed", error = error.to_string()).to_string());
            }
            cx.notify();
        }
    }

    /// The CLI wizard owns global setup. When its config snapshot reports a
    /// completed setup for this workspace, the local panel would ask the same
    /// questions a second time, so retire it from the shared signal. Older
    /// services omit the field (deserialized as false) and keep the panel.
    pub(in crate::desktop::view) fn sync_onboarding_with_cli_setup(&mut self, cx: &mut Context<Self>) {
        if !self.configuration.as_ref().is_some_and(|config| config.setup_completed) {
            return;
        }
        let Some(key) = self.permission_workspace_key() else {
            return;
        };
        if self.preferences.complete_onboarding(&key)
            && let Err(error) = self.preferences.try_save()
        {
            self.error =
                Some(rust_i18n::t!("app.welcome.onboarding_save_failed", error = error.to_string()).to_string());
        }
        cx.notify();
    }

    pub(super) fn render_onboarding_panel(&self, cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        let title = rust_i18n::t!("app.welcome.onboarding_title").to_string();

        let mut panel = div()
            .id("onboarding-panel")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(title.clone())
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .mt_4()
            .child(
                div()
                    .id("onboarding-title")
                    .test_support()
                    .role(gpui_kit::Role::Heading)
                    .aria_label(title.clone())
                    .text_sm()
                    .font_semibold()
                    .text_color(colors.foreground)
                    .child(title),
            )
            .child(self.render_onboarding_row(
                "onboarding-permissions",
                rust_i18n::t!("app.welcome.onboarding_permissions_label").to_string(),
                rust_i18n::t!("app.welcome.onboarding_permissions_detail").to_string(),
                self.render_onboarding_permission_trigger(cx),
                cx,
            ))
            .child(self.render_onboarding_row(
                "onboarding-agent",
                rust_i18n::t!("app.welcome.onboarding_agent_label").to_string(),
                rust_i18n::t!("app.welcome.onboarding_agent_detail").to_string(),
                self.render_onboarding_agent_trigger(),
                cx,
            ));

        let (chosen, total) = self
            .permission_workspace_key()
            .map_or((0, 2), |key| self.preferences.onboarding_progress(&key));
        panel = panel.child(
            div()
                .id("onboarding-progress")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(rust_i18n::t!("app.welcome.onboarding_progress", count = chosen, total = total).to_string())
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(rust_i18n::t!("app.welcome.onboarding_progress", count = chosen, total = total).to_string()),
        );

        if let Some(auth) = self.render_onboarding_auth(cx) {
            panel = panel.child(auth);
        }

        let ready_label = rust_i18n::t!("app.welcome.onboarding_ready").to_string();
        panel
            .child(
                div()
                    .id("onboarding-trust-note")
                    .test_support()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(rust_i18n::t!("app.welcome.onboarding_trust_note").to_string()),
            )
            .child(
                desktop_secondary_button("onboarding-ready-button")
                    .self_start()
                    .small()
                    .accessibility_label(ready_label.clone())
                    .tooltip_with_action(ready_label.clone(), &OnboardingReady, Some(key_context::DESKTOP))
                    .dispatches_desktop_action(OnboardingReady, self.focus_handle.clone())
                    .child(
                        div()
                            .id("onboarding-ready-label")
                            .test_support()
                            .font_medium()
                            .child(ready_label),
                    ),
            )
            .into_any_element()
    }

    fn render_onboarding_row(
        &self,
        id: &'static str,
        label: String,
        detail: String,
        trigger: AnyElement,
        cx: &App,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        div()
            .id(id)
            .test_support()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().text_sm().font_medium().text_color(colors.foreground).child(label))
                    .child(div().text_xs().text_color(colors.muted_foreground).child(detail)),
            )
            .child(trigger)
            .into_any_element()
    }

    fn render_onboarding_permission_trigger(&self, cx: &App) -> AnyElement {
        let mode = self.session_options().map(|options| options.permission_mode);
        let label = mode
            .map(permission_mode_label)
            .unwrap_or_else(|| rust_i18n::t!(i18n::CONFIGURATION_LOADING_VALUE).to_string());
        let mut trigger = desktop_ghost_button("onboarding-permissions-button")
            .open(self.palette_open_for(&[PaletteKind::Permissions]));
        if let Some(mode) = mode {
            let (icon, icon_color) = permission_indicator(Some(mode), cx.theme().colors);
            trigger = trigger.icon(Icon::new(icon).text_color(icon_color));
        }
        trigger
            .child(
                div()
                    .id("onboarding-permissions-label")
                    .test_support()
                    .truncate()
                    .font_medium()
                    .child(label.clone()),
            )
            .dropdown_caret(true)
            .small()
            .min_w_0()
            .accessibility_label(rust_i18n::t!("app.composer.execution_policy", policy = label.as_str()).to_string())
            .tooltip_with_action(
                rust_i18n::t!("app.composer.execution_policy", policy = label.as_str()).to_string(),
                &OpenPermissions,
                Some(key_context::DESKTOP),
            )
            .desktop_disabled(!self.can_select_session_options())
            .dispatches_desktop_action(OpenPermissions, self.focus_handle.clone())
            .into_any_element()
    }

    fn render_onboarding_agent_trigger(&self) -> AnyElement {
        let mode = self
            .session_options()
            .map(|options| {
                options
                    .available_modes
                    .iter()
                    .find(|mode| mode.name == options.mode)
                    .map_or(options.mode.as_str(), |mode| mode.display_name.as_str())
            })
            .map(capitalize_agent_label)
            .unwrap_or_else(|| rust_i18n::t!(i18n::CONFIGURATION_LOADING_VALUE).to_string());
        desktop_ghost_button("onboarding-agent-button")
            .open(self.palette_open_for(&[PaletteKind::Modes]))
            .child(
                div()
                    .id("onboarding-agent-label")
                    .test_support()
                    .truncate()
                    .font_medium()
                    .child(mode.clone()),
            )
            .dropdown_caret(true)
            .small()
            .min_w_0()
            .accessibility_label(rust_i18n::t!("app.composer.agent_mode_aria", mode = mode.as_str()).to_string())
            .tooltip_with_action(
                rust_i18n::t!("app.composer.choose_agent_mode").to_string(),
                &OpenModePicker,
                Some(key_context::DESKTOP),
            )
            .desktop_disabled(!self.can_select_session_options())
            .dispatches_desktop_action(OpenModePicker, self.focus_handle.clone())
            .into_any_element()
    }

    fn render_onboarding_auth(&self, cx: &App) -> Option<AnyElement> {
        let configuration = self.configuration.as_ref()?;
        let colors = cx.theme().colors;
        let text = if configuration.authenticated {
            rust_i18n::t!(
                "app.welcome.onboarding_auth_ready",
                provider = configuration.provider.as_str(),
                model = configuration.model.as_str()
            )
            .to_string()
        } else {
            rust_i18n::t!(
                "app.welcome.onboarding_auth_command",
                command = configuration.credential_setup_command.as_str()
            )
            .to_string()
        };
        Some(
            div()
                .id("onboarding-auth")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(text)
                .into_any_element(),
        )
    }
}
