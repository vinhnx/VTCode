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
        // Constant wordmark, not a day-period greeting: the signature row
        // must keep identical bounds across validating, connecting, and
        // ready states (the h_7 context row below absorbs those changes),
        // and the workspace identity already shows there. A name heading
        // would shift width at each transition and duplicate the chip.
        let title = "VT Code".to_string();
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
        } else {
            self.workspace.as_deref().map(|path| {
                // A filesystem root has no final component. Show the path itself in that case.
                let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
                self.render_welcome_workspace(name, colors.muted_foreground, self.conversation_column_width(window), cx)
            })
        };

        // Compact signature: the brand V, a quiet hairline, and the wordmark
        // share one row on the composer's leading spine. The mark owns the
        // measured id so the row still starts exactly where the draft below
        // starts in both normal and Zen modes; the workspace context keeps its
        // own row underneath so validation cannot shift the heading.
        let mark_size = gpui_kit::rems(1.25).to_pixels(window.rem_size()).as_f32();
        let signature = div()
            .id("welcome-signature")
            .test_support()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .child(div().id("welcome-brand-mark").test_support().flex_shrink_0().child(brand_mark(
                "welcome-brand-glyph",
                mark_size,
                colors.primary,
            )))
            .child(
                div()
                    .id("welcome-signature-divider")
                    .test_support()
                    .w(px(1.))
                    .h(px(mark_size))
                    .flex_shrink_0()
                    .bg(themes::soft_edge_color(&colors)),
            )
            .child(
                div()
                    .id(title_id)
                    .test_support()
                    .role(gpui_kit::Role::Heading)
                    .aria_label(title.clone())
                    .min_w_0()
                    .truncate()
                    .text_xl()
                    .font_semibold()
                    .text_color(colors.foreground)
                    .child(title),
            );
        let prelude = div().flex().flex_col().items_start().gap_3().pb_6().child(signature).when(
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
            .px_2()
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
