//! New-section dialog: a small saved view over the existing thread filters.
//!
//! Structured after `file_rename.rs`: transient Option state, return-focus
//! restore, Escape through `dismiss_overlay`. A section stores only one of the
//! three existing filter predicates, so renaming or deleting a tag can never
//! leave a stale section behind, and no new filter engine is introduced.

use super::*;
use gpui_kit::Action;

#[derive(Action, Clone, PartialEq, Debug)]
#[action(namespace = desktop, no_json)]
pub(super) struct SidebarRemoveSection {
    pub(super) section_id: gpui_kit::SharedString,
}

pub(super) struct CustomSectionDraft {
    pub(super) name_input: Entity<InputState>,
    pub(super) filter: CustomSectionFilter,
    /// Enter-to-commit subscription; dropped with the dialog.
    _input_subscription: Subscription,
}

const MAX_CUSTOM_SECTION_LABEL_BYTES: usize = 48;

/// Keep user text single-line, bounded, and UTF-8 safe before it reaches a
/// compact virtualized section header.
fn normalize_section_name(raw: &str) -> Option<String> {
    let without_controls: String = raw
        .chars()
        .map(|character| if character.is_control() { ' ' } else { character })
        .collect();
    let collapsed = vtcode_commons::formatting::collapse_whitespace(&without_controls);
    let bounded = vtcode_commons::formatting::truncate_byte_budget(&collapsed, MAX_CUSTOM_SECTION_LABEL_BYTES, "…");
    (!bounded.trim().is_empty()).then_some(bounded)
}

impl DesktopView {
    pub(super) fn open_custom_section_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences.sidebar_organization.custom_sections.len() >= MAX_CUSTOM_SECTIONS {
            return;
        }
        // Deferred popovers paint above modal scrims; the thread menus must close.
        self.close_attachment_picker(window, cx);
        self.disarm_double_escape();
        if self.confirm_dialogs.custom_section_dialog.is_none() {
            self.confirm_dialogs.custom_section_return_focus = window.focused(cx);
        }
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder(rust_i18n::t!("app.workspace.section_name").to_string()));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.commit_custom_section(window, cx);
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.confirm_dialogs.custom_section_dialog = Some(CustomSectionDraft {
            name_input: input,
            filter: CustomSectionFilter::Pinned,
            _input_subscription: subscription,
        });
        cx.notify();
    }

    pub(super) fn cancel_custom_section_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_dialogs.custom_section_dialog.take().is_none() {
            return;
        }
        self.disarm_double_escape();
        let return_focus = self.confirm_dialogs.custom_section_return_focus.take();
        self.restore_overlay_focus(return_focus, window, cx);
        cx.notify();
    }

    pub(super) fn commit_custom_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.confirm_dialogs.custom_section_dialog.as_ref() else {
            return;
        };
        let Some(name) = normalize_section_name(&draft.name_input.read(cx).value()) else {
            return;
        };
        let filter = draft.filter;
        if self.preferences.sidebar_organization.custom_sections.len() >= MAX_CUSTOM_SECTIONS {
            return;
        }
        self.preferences.sidebar_organization.custom_sections.push(CustomSection {
            id: uuid_like_id(),
            label: name,
            filter,
        });
        self.preferences.save();
        self.cancel_custom_section_dialog(window, cx);
    }

    pub(super) fn remove_custom_section(&mut self, id: gpui_kit::SharedString, cx: &mut Context<Self>) {
        let sections = &mut self.preferences.sidebar_organization.custom_sections;
        let before = sections.len();
        sections.retain(|section| section.id.as_str() != id.as_ref());
        if sections.len() == before {
            return;
        }
        self.preferences.save();
        cx.notify();
    }

    fn select_section_filter(&mut self, filter: CustomSectionFilter, cx: &mut Context<Self>) {
        if let Some(draft) = self.confirm_dialogs.custom_section_dialog.as_mut()
            && draft.filter != filter
        {
            draft.filter = filter;
            cx.notify();
        }
    }

    /// Compact card on the shared modal scrim: one name field, four existing
    /// filter predicates as visible choices, and result-labeled actions.
    pub(super) fn render_custom_section_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let Some(draft) = self.confirm_dialogs.custom_section_dialog.as_ref() else {
            return div().into_any_element();
        };
        let title = rust_i18n::t!("app.workspace.new_section").to_string();
        let blank = draft.name_input.read(cx).value().trim().is_empty();
        let filter_options = [
            (CustomSectionFilter::Pinned, "app.workspace.section_pinned"),
            (CustomSectionFilter::CurrentWorkspace, "app.workspace.section_current"),
            (CustomSectionFilter::ActiveTags, "app.workspace.section_tags"),
            (CustomSectionFilter::NeedsAttention, "app.workspace.section_attention"),
        ];
        let mut choices = div().flex().flex_col().gap_1();
        for (filter, key) in filter_options {
            let selected = draft.filter == filter;
            let disabled = match filter {
                CustomSectionFilter::Pinned => false,
                CustomSectionFilter::CurrentWorkspace => self.workspace.is_none(),
                CustomSectionFilter::ActiveTags => self.preferences.workspace_tags.effective_active().is_empty(),
                CustomSectionFilter::NeedsAttention => false,
            };
            let id: &'static str = match filter {
                CustomSectionFilter::Pinned => "custom-section-filter-pinned",
                CustomSectionFilter::CurrentWorkspace => "custom-section-filter-current",
                CustomSectionFilter::ActiveTags => "custom-section-filter-tags",
                CustomSectionFilter::NeedsAttention => "custom-section-filter-attention",
            };
            let label = rust_i18n::t!(key).to_string();
            choices = choices.child(
                desktop_ghost_button(id)
                    .small()
                    .label(label.clone())
                    .accessibility_label(label)
                    .desktop_selected(selected, &colors)
                    .desktop_disabled(disabled)
                    .on_click(cx.listener(move |view, _, _, cx| view.select_section_filter(filter, cx))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(modal_scrim(&colors))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.cancel_custom_section_dialog(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id("custom-section-dialog")
                    .test_support()
                    .track_focus(&self.confirm_dialogs.custom_section_focus)
                    .focus_trap("custom-section-dialog", &self.confirm_dialogs.custom_section_focus)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .role(gpui_kit::Role::Dialog)
                    .accessibility_id("custom-section-dialog")
                    .aria_label(title.clone())
                    .w(px(420.))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_md()
                    .bg(colors.popover)
                    .border_1()
                    .border_color(themes::soft_edge_color(&colors))
                    .shadow_md()
                    .p_5()
                    .child(panel_title(title, &colors))
                    .child(
                        Input::new(&draft.name_input)
                            .id("custom-section-name")
                            .accessibility_id("custom-section-name")
                            .aria_label(rust_i18n::t!("app.workspace.section_name").to_string())
                            .cursor_text()
                            .w_full(),
                    )
                    .child(eyebrow_label(&rust_i18n::t!("app.workspace.show_threads"), &colors))
                    .child(choices)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                desktop_secondary_button("custom-section-cancel")
                                    .label(rust_i18n::t!("app.workspace.cancel").to_string())
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.cancel_custom_section_dialog(window, cx);
                                    })),
                            )
                            .child(
                                desktop_primary_button("custom-section-create")
                                    .desktop_disabled(blank)
                                    .label(rust_i18n::t!("app.workspace.create_section").to_string())
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.commit_custom_section(window, cx);
                                    })),
                            ),
                    ),
            )
            .navigation_fade("custom-section-fade", true, false, cx.theme())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_names_collapse_controls_and_truncate_on_a_char_boundary() {
        assert_eq!(normalize_section_name("  Review\n\tqueue  ").as_deref(), Some("Review queue"));
        assert_eq!(normalize_section_name(" \n\t "), None);
        let bounded = normalize_section_name(&"é".repeat(MAX_CUSTOM_SECTION_LABEL_BYTES)).expect("bounded name");
        assert!(bounded.ends_with('…'));
        assert!(bounded.len() <= MAX_CUSTOM_SECTION_LABEL_BYTES + "…".len());
        assert!(bounded.chars().all(|character| character == 'é' || character == '…'));
    }
}
