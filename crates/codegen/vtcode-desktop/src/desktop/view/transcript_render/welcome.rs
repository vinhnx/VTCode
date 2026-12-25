//! Empty-conversation prelude shared by the workspace and Zen views.

use super::*;

impl DesktopView {
    /// The workspace chip is the only welcome-surface trigger that mounts
    /// across route/thread transitions. Shared with the picker-state guard so
    /// a stale open flag cannot reopen a picker whose chip is gone.
    pub(in crate::desktop::view) fn welcome_workspace_chip_visible(&self) -> bool {
        self.workspace.is_some() && !self.connecting() && !self.pending_blank_transition() && self.empty_conversation()
    }

    pub(super) fn render_welcome(&self, connecting: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let (group_id, group_label, title_id) = if self.pane_layout.zen_mode {
            ("zen-welcome", rust_i18n::t!("app.transcript.zen_start_label"), "zen-welcome-prompt")
        } else {
            ("welcome", rust_i18n::t!("app.transcript.welcome_label"), "welcome-prompt")
        };
        // One constant line, not a greeting or a name: the heading must keep
        // identical bounds across validating, connecting, and ready states.
        // The h_7 context row below absorbs those changes.
        let title = rust_i18n::t!("app.transcript.start_heading").to_string();
        let workspace_context = if connecting {
            let label = rust_i18n::t!("app.workspace.starting_service").to_string();
            Some(
                div()
                    .id("workspace-connecting")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(label.clone())
                    .min_w_0()
                    .truncate()
                    .child(shimmer_label("workspace-connecting-title", label, colors.foreground, cx))
                    .into_any_element(),
            )
        } else if let Some(path) = self.workspace.as_deref() {
            // A filesystem root has no final component. Show the path itself in that case.
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
            let chip = self.render_welcome_workspace(
                name,
                colors.muted_foreground,
                self.conversation_column_width(window),
                cx,
            );
            Some(chip)
        } else if self.workspace_selection.workspace_selection_pending || self.pane_layout.zen_mode {
            // Zen already offers the folder choice in the row above the input.
            None
        } else {
            Some(self.render_welcome_choose_folder(cx))
        };

        // The brand V stands over the question on the composer's leading edge,
        // sized with it, so the start screen opens on the mark.
        let mark_size = gpui_kit::rems(themes::layout::conversation::START_MARK_REMS)
            .to_pixels(window.rem_size())
            .as_f32();
        let signature = div()
            .id("welcome-signature")
            .test_support()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .gap_4()
            .child(div().id("welcome-brand-mark").test_support().flex_shrink_0().child(brand_mark(
                "welcome-brand-glyph",
                mark_size,
                colors.primary,
            )))
            .child(
                div()
                    .id(title_id)
                    .test_support()
                    .role(gpui_kit::Role::Heading)
                    .aria_label(title.clone())
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_3xl()
                    .font_semibold()
                    .text_color(colors.foreground)
                    .child(title),
            );
        let prelude = div().flex().flex_col().items_start().gap_2().pb_3().child(signature).when(
            workspace_context.is_some() || self.workspace_selection.workspace_selection_pending,
            |prelude| {
                // Keep the heading steady as folder validation gives way to
                // initialization and then the workspace name.
                prelude.child(
                    div()
                        .w_full()
                        .h_7()
                        .flex()
                        .items_center()
                        .text_sm()
                        .text_color(colors.muted_foreground)
                        .children(workspace_context),
                )
            },
        );
        // First-workspace onboarding sits below the steady heading row so it
        // never shifts the wordmark or brand mark.
        // Restricted Mode takes the welcome slot until the workspace is
        // trusted or the user dismisses it; the setup panel follows after.
        let prelude = prelude
            .when(self.should_show_onboarding(), |prelude| prelude.child(self.render_onboarding_panel(cx)))
            .when(self.should_show_trust_wizard() && !self.trust_panel.workspace_trust_wizard_forced, |prelude| {
                prelude.child(self.render_trust_wizard(false, cx))
            });

        div()
            .id(group_id)
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(group_label.to_string())
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(div().flex_1())
            .child(self.conversation_content_column(prelude).flex_shrink_0())
    }

    /// Nothing works before a folder is open, so the start screen says so
    /// itself: the sidebar's picker may be hidden.
    fn render_welcome_choose_folder(&self, cx: &Context<Self>) -> AnyElement {
        desktop_secondary_button("welcome-choose-folder")
            .icon(IconName::Folder)
            .label(rust_i18n::t!("app.workspace.choose_folder").to_string())
            .small()
            .desktop_disabled(
                !self.workspace_switch_idle()
                    || self.workspace_selection.workspace_picker_open
                    || self.submissions.retained_submission.is_some(),
            )
            .tooltip_with_action(
                rust_i18n::t!("app.workspace.choose_folder").to_string(),
                &ChooseWorkspace,
                Some(key_context::DESKTOP),
            )
            .on_click(cx.listener(|view, _, window, cx| view.choose_workspace(window, cx)))
            .into_any_element()
    }

    fn render_welcome_workspace(
        &self,
        name: String,
        color: gpui_kit::Hsla,
        max_width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = rust_i18n::t!("app.transcript.change_workspace", name = name.as_str()).to_string();
        let disabled = !self.workspace_switch_idle()
            || self.workspace_selection.workspace_picker_open
            || self.submissions.retained_submission.is_some();
        // Same picker as the sidebar and composer: the chip opens a popover
        // with a folder action and the tag-filtered recent projects, so the
        // heading stays compact without hiding the resume path.
        let trigger = desktop_ghost_button("welcome-workspace")
            .text_sm()
            .text_color(color)
            .h_full()
            // The ghost hover fill paints the button bounds; keep the label and
            // chevron inset from both edges so the pill reads as a chip instead
            // of a highlight clipped to the text.
            .py_0()
            .px_3()
            .min_w_0()
            // A Popover container has no definite width, so percentage
            // `max_w_full` cannot clamp a long label here; the column cap
            // is resolved from the window footprint instead.
            .max_w(px(max_width))
            .accessibility_label(label.clone())
            .tooltip_with_action(label, &ChooseWorkspace, Some(key_context::DESKTOP))
            .desktop_disabled(disabled)
            .child(
                div()
                    .id("welcome-workspace-label")
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .child(name),
            )
            .child(
                div()
                    .id("welcome-workspace-chevron")
                    .test_support()
                    .flex_shrink_0()
                    .child(Icon::new(IconName::ChevronDown).size_3()),
            );
        workspace_picker_popover(
            "welcome-workspace-popover",
            WorkspacePickerSurface::Welcome,
            self.workspace_selection.workspace_picker_popover == Some(WorkspacePickerSurface::Welcome),
            trigger,
            cx.entity().downgrade(),
            self.visible_recent_workspaces(),
            self.workspace.as_ref().map(|path| path.display().to_string()),
            disabled,
        )
        .into_any_element()
    }
}
