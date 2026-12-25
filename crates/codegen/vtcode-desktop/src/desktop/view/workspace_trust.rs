//! Restricted Mode surface: a first-open confirmation dialog, a passive
//! banner, and a workspace-trust wizard.
//!
//! Trust is owned by the shared CLI store and arrives in `ConfigurationSnapshot`.
//! This module only presents that state and sends explicit, consent-gated
//! grants or revocations back to the service. The confirmation dialog opens
//! once per newly selected untrusted folder; the wizard stays available for
//! later management from the banner or the cross-route chip. Local dismissal flags are
//! desktop preferences, never a source of trust.

use super::*;
use gpui_kit::component::checkbox::Checkbox;

/// Number of trust entries shown before the explicit "Show more" affordance.
const TRUST_ENTRY_PAGE_SIZE: usize = 8;
/// Documentation target behind the banner and wizard "Learn more" actions.
fn trust_docs_url() -> String {
    format!("{}/blob/main/docs/guides/security.md#full-access", bootstrap::HELP_URL)
}

impl DesktopView {
    /// The wizard appears while the active workspace has no trust entry and
    /// the user has not dismissed it. `Manage` can force it open again.
    pub(in crate::desktop::view) fn should_show_trust_wizard(&self) -> bool {
        if self.workspace.is_none()
            || !self
                .configuration
                .as_ref()
                .is_some_and(|config| config.workspace_trust.is_restricted())
        {
            return false;
        }
        if self.trust_panel.workspace_trust_wizard_forced {
            return true;
        }
        self.permission_workspace_key()
            .is_none_or(|key| !self.preferences.trust_ui(&key).wizard_dismissed)
    }

    /// Persistent CTA predicate. Unlike the banner and wizard, the chip
    /// deliberately ignores local dismissal flags: restricted mode must stay
    /// discoverable from any route, in Zen, and after a user dismisses the
    /// inline notice.
    pub(in crate::desktop::view) fn should_show_trust_chip(&self) -> bool {
        self.workspace.is_some()
            && self
                .configuration
                .as_ref()
                .is_some_and(|config| config.workspace_trust.is_restricted())
    }

    /// Small cross-route button that opens the wizard. It carries the state in
    /// its label and an accessible explanation, so the affordance does not
    /// depend on the shield icon alone.
    pub(super) fn render_trust_chip(&self, cx: &mut Context<Self>) -> Button {
        let colors = cx.theme().colors;
        let label = rust_i18n::t!("app.trust.chip_label").to_string();
        let tooltip = rust_i18n::t!("app.trust.chip_tooltip").to_string();
        desktop_ghost_button("workspace-trust-chip")
            .icon(Icon::new(IconName::ShieldAlert).text_color(colors.warning))
            .label(label)
            .small()
            .accessibility_label(tooltip.clone())
            .tooltip(tooltip)
            .on_click(cx.listener(|view, _, window, cx| view.manage_workspace_trust(window, cx)))
    }

    /// `Manage` opens the wizard from the banner even while a thread is
    /// selected. The welcome prelude owns the automatic first-open wizard; the
    /// forced copy mounts inline above the transcript instead, so reopening
    /// never has to close the user's session. An arriving approval or question
    /// closes it, and Manage opens it again beside the waiting request.
    pub(in crate::desktop::view) fn should_render_forced_trust_panel(&self) -> bool {
        self.trust_panel.workspace_trust_wizard_forced && self.should_show_trust_wizard()
    }

    /// The banner is passive and stays until dismissed, even when the wizard
    /// was retired with "Stay restricted".
    pub(in crate::desktop::view) fn should_show_trust_banner(&self) -> bool {
        if self.workspace.is_none()
            || !self
                .configuration
                .as_ref()
                .is_some_and(|config| config.workspace_trust.is_restricted())
        {
            return false;
        }
        self.permission_workspace_key()
            .is_none_or(|key| !self.preferences.trust_ui(&key).banner_dismissed)
    }

    pub(super) fn render_trust_banner(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let message = rust_i18n::t!("app.trust.banner_text").to_string();
        let manage = rust_i18n::t!("app.trust.banner_manage").to_string();
        let learn_more = rust_i18n::t!("app.trust.banner_learn_more").to_string();
        let dismiss = rust_i18n::t!("app.trust.banner_dismiss").to_string();

        div()
            .w_full()
            .flex()
            .justify_center()
            .px(themes::layout::conversation::GUTTER)
            .pt_2()
            .child(
                div()
                    .id("workspace-trust-banner")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(message.clone())
                    .w_full()
                    .max_w(px(self.content_width()))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(themes::soft_edge_color(&colors))
                    .bg(colors.secondary)
                    .text_sm()
                    .text_color(colors.secondary_foreground)
                    .child(Icon::new(IconName::ShieldAlert).small().text_color(colors.warning))
                    // The second sentence says what to do, so it wraps instead
                    // of being cut off.
                    .child(
                        div()
                            .id("workspace-trust-message")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .child(message),
                    )
                    .child(
                        desktop_ghost_button("workspace-trust-manage")
                            .label(manage)
                            .small()
                            .on_click(cx.listener(|view, _, window, cx| view.manage_workspace_trust(window, cx))),
                    )
                    .child(
                        desktop_ghost_button("workspace-trust-learn-more")
                            .label(learn_more)
                            .small()
                            .role(gpui_kit::Role::Link)
                            .on_click(|_, _, cx| cx.open_url(&trust_docs_url())),
                    )
                    .child(
                        desktop_dismiss_button("workspace-trust-dismiss", dismiss)
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| view.dismiss_trust_banner(cx))),
                    ),
            )
            .fade_in("workspace-trust-banner-fade", cx.theme())
            .into_any_element()
    }

    /// Wizard body for the welcome prelude. Two comparison cards make the
    /// current state and the consequence of trusting explicit. A `docked` copy
    /// shares a window with the transcript, so it scrolls above its actions.
    pub(super) fn render_trust_wizard(&self, docked: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let title = rust_i18n::t!("app.trust.wizard_title").to_string();
        // The service rejects trust transitions during a turn; disable the
        // commit actions rather than letting the user send a doomed request.
        let pending = self.trust_panel.workspace_trust_pending || self.running;

        div()
            .id("workspace-trust-wizard")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(title.clone())
            .w_full()
            .max_w(px(self.content_width()))
            .mx_auto()
            .flex()
            .flex_col()
            .gap_4()
            .mt_4()
            .when(docked, |wizard| wizard.min_h_0())
            .child(
                div()
                    .id("workspace-trust-body")
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .when(docked, |body| body.min_h_0().overflow_y_scroll())
                    .child(
                        div()
                            .id("workspace-trust-wizard-title")
                            .test_support()
                            .role(gpui_kit::Role::Heading)
                            .aria_label(title.clone())
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(IconName::ShieldAlert).text_color(colors.warning))
                            .child(panel_title(title, &colors)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors.muted_foreground)
                            .child(rust_i18n::t!("app.trust.wizard_description").to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(themes::layout::typography::ROW)
                            .text_color(colors.muted_foreground)
                            .child(rust_i18n::t!("app.trust.wizard_settings_prefix").to_string())
                            .child(
                                desktop_ghost_button("workspace-trust-settings")
                                    .label(rust_i18n::t!("app.trust.wizard_settings_link").to_string())
                                    .small()
                                    .on_click(cx.listener(|view, _, window, cx| view.open_settings(window, cx))),
                            )
                            .child(rust_i18n::t!("app.trust.wizard_or").to_string())
                            .child(
                                desktop_ghost_button("workspace-trust-wizard-learn-more")
                                    .label(rust_i18n::t!("app.trust.wizard_learn_more").to_string())
                                    .small()
                                    .role(gpui_kit::Role::Link)
                                    .on_click(|_, _, cx| cx.open_url(&trust_docs_url())),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .gap_3()
                            .child(self.render_trust_card(true, cx))
                            .child(self.render_trust_card(false, cx)),
                    )
                    .child(self.render_trusted_entries(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(
                        desktop_primary_button("workspace-trust-grant")
                            .label(rust_i18n::t!("app.trust.trust_button").to_string())
                            .desktop_disabled(pending)
                            .on_click(cx.listener(|view, _, window, cx| view.open_trust_consent(window, cx))),
                    )
                    .child(
                        desktop_secondary_button("workspace-trust-stay")
                            .label(rust_i18n::t!("app.trust.stay_restricted").to_string())
                            // Local, so it can close the page during a turn.
                            .desktop_disabled(self.trust_panel.workspace_trust_pending)
                            .on_click(cx.listener(|view, _, _, cx| view.stay_restricted(cx))),
                    ),
            )
            .into_any_element()
    }

    /// `trusted` selects the trusted-window card; the restricted card is the
    /// current mode while the wizard is visible.
    fn render_trust_card(&self, trusted: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let (title, description, bullets) = if trusted {
            (
                rust_i18n::t!("app.trust.trusted_card_title").to_string(),
                rust_i18n::t!("app.trust.trusted_card_description").to_string(),
                [
                    rust_i18n::t!("app.trust.trusted_bullet_1").to_string(),
                    rust_i18n::t!("app.trust.trusted_bullet_2").to_string(),
                    rust_i18n::t!("app.trust.trusted_bullet_3").to_string(),
                ],
            )
        } else {
            (
                rust_i18n::t!("app.trust.restricted_card_title").to_string(),
                rust_i18n::t!("app.trust.restricted_card_description").to_string(),
                [
                    rust_i18n::t!("app.trust.restricted_bullet_1").to_string(),
                    rust_i18n::t!("app.trust.restricted_bullet_2").to_string(),
                    rust_i18n::t!("app.trust.restricted_bullet_3").to_string(),
                ],
            )
        };
        let current = rust_i18n::t!("app.trust.current_label").to_string();
        let is_current = !trusted;
        let card_id = if trusted {
            "workspace-trust-card-trusted"
        } else {
            "workspace-trust-card-restricted"
        };

        div()
            .id(card_id)
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(if is_current {
                format!("{title}. {current}")
            } else {
                title.clone()
            })
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(if is_current {
                colors.success
            } else {
                themes::soft_edge_color(&colors)
            })
            .bg(colors.secondary)
            .p_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(section_label(title, &colors))
                    .when(is_current, |row| {
                        row.child(
                            div()
                                .id("workspace-trust-current-badge")
                                .test_support()
                                .text_xs()
                                .font_semibold()
                                .text_color(colors.success)
                                .child(current),
                        )
                    }),
            )
            .child(div().text_sm().text_color(colors.muted_foreground).child(description))
            .child(div().flex().flex_col().gap_1().children(bullets.into_iter().map(|bullet| {
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .text_sm()
                    .text_color(colors.foreground)
                    .child(
                        Icon::new(if trusted {
                            IconName::ShieldCheck
                        } else {
                            IconName::ShieldAlert
                        })
                        .small()
                        .flex_shrink_0()
                        .text_color(if trusted {
                            colors.success
                        } else {
                            colors.muted_foreground
                        }),
                    )
                    .child(div().min_w_0().child(bullet))
            })))
            .into_any_element()
    }

    fn render_trusted_entries(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let entries = self
            .configuration
            .as_ref()
            .map(|config| config.workspace_trust.entries.as_slice())
            .unwrap_or_default();
        let shown = if self.trust_panel.workspace_trust_entries_expanded {
            entries.len()
        } else {
            entries.len().min(TRUST_ENTRY_PAGE_SIZE)
        };
        let remaining = entries.len().saturating_sub(shown);
        let title = rust_i18n::t!("app.trust.trusted_section_title").to_string();

        let mut column = div()
            .id("workspace-trust-entries")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(title.clone())
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("workspace-trust-entries-title")
                    .test_support()
                    .role(gpui_kit::Role::Heading)
                    .aria_label(title.clone())
                    .child(section_label(title, &colors)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(rust_i18n::t!("app.trust.trusted_section_detail").to_string()),
            );

        if entries.is_empty() {
            column = column.child(
                div()
                    .id("workspace-trust-entries-empty")
                    .test_support()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child(rust_i18n::t!("app.trust.empty_entries").to_string()),
            );
        } else {
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .text_xs()
                            .font_semibold()
                            .text_color(colors.muted_foreground)
                            .child(div().w(px(72.)).child(rust_i18n::t!("app.trust.table_host").to_string()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(rust_i18n::t!("app.trust.table_path").to_string()),
                            )
                            .child(rust_i18n::t!("app.trust.table_actions").to_string()),
                    )
                    .children(
                        entries
                            .iter()
                            .take(shown)
                            .map(|entry| self.render_trust_entry(entry, &colors, cx)),
                    ),
            );
        }
        if remaining > 0 {
            column = column.child(
                desktop_ghost_button("workspace-trust-show-more")
                    .label(format!("Show more ({remaining} remaining)"))
                    .small()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.trust_panel.workspace_trust_entries_expanded = true;
                        cx.notify();
                    })),
            );
        }
        column.into_any_element()
    }

    fn render_trust_entry(
        &self,
        entry: &protocol::WorkspaceTrustEntryWire,
        colors: &gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_id = opaque_path_element_id("workspace-trust-row", &entry.workspace);
        let remove_label = rust_i18n::t!("app.trust.revoke_aria", path = entry.workspace.as_str()).to_string();
        let weak = cx.entity().downgrade();
        let workspace_key = entry.workspace.clone();
        div()
            .id(row_id)
            .test_support()
            .flex()
            .items_center()
            .gap_3()
            .rounded_sm()
            .border_1()
            .border_color(themes::soft_edge_color(colors))
            .px_2()
            .py_1()
            .text_sm()
            .child(div().w(px(72.)).child(rust_i18n::t!("app.trust.host_local").to_string()))
            .child(div().flex_1().min_w_0().truncate().child(entry.workspace.clone()))
            .child(
                desktop_ghost_button(opaque_path_element_id("workspace-trust-revoke", &entry.workspace))
                    .label(rust_i18n::t!("app.trust.revoke").to_string())
                    .small()
                    .accessibility_label(remove_label)
                    .on_click(move |_, _, cx| {
                        let _updated = weak.update(cx, |view, cx| {
                            view.request_workspace_trust(Some(workspace_key.clone()), None, cx);
                        });
                    }),
            )
            .into_any_element()
    }

    /// Manage reopens the wizard in place, without closing the active thread.
    /// From another route it first returns to the workspace surface so the
    /// forced panel has somewhere to mount.
    pub(super) fn manage_workspace_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trust_panel.workspace_trust_wizard_forced = true;
        if self.current_route() != Route::Workspace {
            self.go_home(window, cx);
        }
        cx.notify();
    }

    pub(super) fn dismiss_trust_banner(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.permission_workspace_key()
            && self.preferences.dismiss_trust_banner(&key)
        {
            self.preferences.save();
        }
        cx.notify();
    }

    /// Open the first-open trust dialog once the service confirms the active
    /// folder is untrusted. The shared CLI store is the only authority for a
    /// folder's trust state, so the snapshot is the earliest trustworthy point.
    pub(super) fn maybe_open_workspace_trust_consent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.permission_workspace_key() else {
            return;
        };
        if self.workspace.is_none()
            || self.trust_panel.workspace_trust_prompted_for.as_deref() == Some(key.as_str())
            || self.trust_panel.workspace_trust_confirm.is_some()
            || self.trust_panel.workspace_trust_pending
            || self.running
            || self.preferences.trust_ui(&key).wizard_dismissed
            || self
                .configuration
                .as_ref()
                .is_none_or(|config| !config.workspace_trust.is_restricted())
            || self.confirm_dialogs.skills_consent_open
            || self.confirm_dialogs.full_access_confirm.is_some()
            || self.confirm_dialogs.running_confirm.is_some()
            || self.tag_panel.tag_manager_open
            || self.about_panel.about_open
        {
            return;
        }
        self.open_first_trust_prompt(window, cx);
        if self.trust_panel.workspace_trust_confirm.is_some() {
            // Only consume the one-shot slot when the dialog actually opened;
            // a guard inside `begin_trust_consent` must not swallow the prompt.
            self.trust_panel.workspace_trust_prompted_for = Some(key);
        }
    }

    pub(super) fn stay_restricted(&mut self, cx: &mut Context<Self>) {
        self.trust_panel.workspace_trust_wizard_forced = false;
        self.record_stay_restricted(cx);
    }

    /// Remember the per-folder decision locally; trust itself stays in the
    /// shared CLI store.
    fn record_stay_restricted(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.permission_workspace_key()
            && self.preferences.dismiss_trust_wizard(&key)
        {
            self.preferences.save();
        }
        cx.notify();
    }

    /// Open the consent dialog from the wizard or the cross-route trust chip.
    pub(super) fn open_trust_consent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_trust_consent(window, cx, false);
    }

    /// Open the checkbox-gated dialog for a folder that was never trusted.
    pub(super) fn open_first_trust_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_trust_consent(window, cx, true);
    }

    fn begin_trust_consent(&mut self, window: &mut Window, cx: &mut Context<Self>, first_prompt: bool) {
        if self.trust_panel.workspace_trust_pending
            || self.running
            || self.confirm_dialogs.skills_consent_open
            || self.configuration.as_ref().is_some_and(|c| c.workspace_trust.is_full_auto())
        {
            return;
        }
        self.disarm_double_escape();
        self.trust_panel.workspace_trust_confirm = Some(WorkspaceTrustConfirmState {
            workspace: self.workspace.clone(),
            acknowledged: false,
            first_prompt,
        });
        self.trust_panel.workspace_trust_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_trust_consent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A decline is only a decision for the folder the dialog was opened
        // for; a workspace changed underneath it must not be marked declined.
        let first_prompt = self
            .trust_panel
            .workspace_trust_confirm
            .as_ref()
            .is_some_and(|state| state.first_prompt && self.workspace == state.workspace);
        self.disarm_double_escape();
        self.trust_panel.workspace_trust_confirm = None;
        if first_prompt {
            // Escape, backdrop click, and the decline button are all an
            // explicit "Stay restricted" for a first-open prompt.
            self.record_stay_restricted(cx);
        }
        self.focus_workspace(window, cx);
        self.maybe_open_skills_consent(window, cx);
        cx.notify();
    }

    pub(super) fn confirm_trust_consent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.trust_panel.workspace_trust_confirm.take() else {
            return;
        };
        self.disarm_double_escape();
        self.focus_workspace(window, cx);
        if !state.acknowledged
            || self.workspace != state.workspace
            || self
                .configuration
                .as_ref()
                .is_some_and(|config| config.workspace_trust.is_full_auto())
        {
            // The dialog is closed even on a rejected grant, so the deferred
            // skills card must get its turn here as well.
            self.maybe_open_skills_consent(window, cx);
            cx.notify();
            return;
        }
        self.request_workspace_trust(None, Some(protocol::WorkspaceTrustLevelWire::FullAuto), cx);
        self.maybe_open_skills_consent(window, cx);
    }

    pub(super) fn request_workspace_trust(
        &mut self,
        workspace: Option<String>,
        level: Option<protocol::WorkspaceTrustLevelWire>,
        cx: &mut Context<Self>,
    ) {
        if self.trust_panel.workspace_trust_pending || self.running {
            return;
        }
        let params = protocol::WorkspaceTrustUpdateParams { workspace, level, confirmed: true };
        if self.request(protocol::method::WORKSPACE_TRUST_UPDATE, serde_json::json!(params)) {
            self.trust_panel.workspace_trust_pending = true;
        } else {
            self.fail_workspace_trust(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string(), cx);
        }
        cx.notify();
    }

    pub(super) fn apply_workspace_trust_response(&mut self, result: Value, cx: &mut Context<Self>) {
        self.trust_panel.workspace_trust_pending = false;
        self.trust_panel.workspace_trust_wizard_forced = false;
        match serde_json::from_value::<protocol::WorkspaceTrustSnapshot>(result) {
            Ok(snapshot) => {
                let was_restricted = self
                    .configuration
                    .as_ref()
                    .is_some_and(|config| config.workspace_trust.is_restricted());
                if let Some(config) = self.configuration.as_mut() {
                    config.workspace_trust = snapshot;
                }
                if was_restricted && !self.is_workspace_restricted() {
                    if let Some(key) = self.permission_workspace_key() {
                        let _ = self.preferences.reset_trust_ui(&key);
                        self.preferences.save();
                    }
                    // Revoke can put this folder back into Restricted Mode;
                    // allow the first-open prompt again for that new state.
                    self.trust_panel.workspace_trust_prompted_for = None;
                    self.status = rust_i18n::t!("app.trust.notice_granted").to_string();
                }
            }
            Err(error) => self.fail_workspace_trust(error.to_string(), cx),
        }
        cx.notify();
    }

    pub(super) fn fail_workspace_trust(&mut self, error: String, cx: &mut Context<Self>) {
        self.trust_panel.workspace_trust_pending = false;
        if self.trust_panel.workspace_trust_confirm.take().is_some() {
            self.trust_panel.workspace_trust_wizard_forced = true;
        }
        self.error = Some(rust_i18n::t!("app.trust.notice_failed", error = error.as_str()).to_string());
        cx.notify();
    }

    fn is_workspace_restricted(&self) -> bool {
        self.configuration
            .as_ref()
            .is_none_or(|config| config.workspace_trust.is_restricted())
    }
}

/// Pending consent for a full-auto trust grant.
pub(super) struct WorkspaceTrustConfirmState {
    /// Workspace the request was opened from; guards against cross-workspace send.
    workspace: Option<PathBuf>,
    /// Whether the risk checkbox is checked.
    acknowledged: bool,
    /// First-open prompts treat dismissal as "Stay restricted"; wizard prompts
    /// keep the ordinary Cancel behaviour.
    first_prompt: bool,
}

impl DesktopView {
    /// Checkbox-gated consent modal for a full-auto trust grant.
    pub(super) fn render_trust_consent(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let Some(state) = self.trust_panel.workspace_trust_confirm.as_ref() else {
            return div().into_any_element();
        };
        let acknowledged = state.acknowledged;
        let decline_label = if state.first_prompt {
            rust_i18n::t!("app.trust.stay_restricted").to_string()
        } else {
            rust_i18n::t!("app.trust.confirm_cancel").to_string()
        };
        let title = rust_i18n::t!("app.trust.confirm_title").to_string();

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(modal_scrim(&colors))
            .child(
                div()
                    .id("workspace-trust-confirm-dialog")
                    .test_support()
                    .track_focus(&self.trust_panel.workspace_trust_focus)
                    .focus_trap("workspace-trust-confirm-dialog", &self.trust_panel.workspace_trust_focus)
                    .on_mouse_down_out(move |_, window, cx| {
                        let _updated = weak.update(cx, |view, cx| view.cancel_trust_consent(window, cx));
                    })
                    .role(gpui_kit::Role::Dialog)
                    .accessibility_id("workspace-trust-confirm-dialog")
                    .aria_label(title.clone())
                    .w(px(480.))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .rounded_md()
                    .bg(colors.popover)
                    .border_1()
                    .border_color(themes::soft_edge_color(&colors))
                    .shadow_md()
                    .p_5()
                    .child(consent_title_row(title, &colors))
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors.muted_foreground)
                            .child(rust_i18n::t!("app.trust.confirm_body").to_string()),
                    )
                    .child(
                        Checkbox::new("workspace-trust-acknowledge")
                            .label(rust_i18n::t!("app.trust.confirm_risk").to_string())
                            .checked(acknowledged)
                            .cursor_pointer()
                            .on_change(cx.listener(|view, checked: &bool, _, cx| {
                                if let Some(state) = view.trust_panel.workspace_trust_confirm.as_mut() {
                                    state.acknowledged = *checked;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                desktop_secondary_button("workspace-trust-cancel")
                                    .label(decline_label)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.cancel_trust_consent(window, cx);
                                    })),
                            )
                            .child(
                                desktop_danger_button("workspace-trust-confirm")
                                    .label(rust_i18n::t!("app.trust.confirm_action").to_string())
                                    .desktop_disabled(!acknowledged || self.trust_panel.workspace_trust_pending)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.confirm_trust_consent(window, cx);
                                    })),
                            ),
                    ),
            )
            .navigation_fade("workspace-trust-consent-fade", true, false, cx.theme())
            .into_any_element()
    }
}
