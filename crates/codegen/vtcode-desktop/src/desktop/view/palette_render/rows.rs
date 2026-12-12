//! Palette entry rows: one command group per label, one item per entry.

use super::*;

impl DesktopView {
    pub(super) fn add_palette_groups(
        &self,
        mut command: Command,
        confirm_groups: &PaletteGroups,
        palette_query: gpui_kit::SharedString,
        colors: gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> Command {
        for (label, entries) in confirm_groups {
            let mut group = CommandGroup::new().label(label.clone());
            for entry in entries {
                let label = entry.label.clone();
                let description = entry.description.clone();
                let query = palette_query.clone();
                let selected = self.is_current_palette_action(&entry.action);
                let enabled = self.palette_action_available(&entry.action, cx);
                let id = palette_entry_element_id(&entry.action);
                let shortcut = self.palette_action_keystroke(&entry.action);
                // Derived once at ingestion; clone the shared handle instead of
                // formatting this row again on every frame.
                let accessible_label = entry.accessible_label.clone();
                let permission_icon = permission_palette_mode(self.palette_panel.palette_kind, &entry.action)
                    .map(|mode| composer_controls::permission_indicator(Some(mode), colors));
                // Commands rows always reserve the leading slot (even when a
                // future action maps to no icon) so labels share one spine.
                // Hoisted: the row closure below is `'static` and cannot borrow `self`.
                let is_commands = self.palette_panel.palette_kind == PaletteKind::Commands;
                let commands_icon = if is_commands {
                    palette_action_icon(&entry.action)
                } else {
                    None
                };
                group = group.item(
                    CommandItem::new()
                        .disabled(!enabled)
                        .label(label.clone())
                        .checked(selected)
                        .keywords(entry.keywords.iter())
                        .keywords(entry.shared_keywords.iter())
                        .child(move |_, _| {
                            div()
                                .id(id.clone())
                                .test_support()
                                .flex_1()
                                .min_w_0()
                                .when(enabled, |row| row.cursor_pointer())
                                .flex()
                                .items_center()
                                .gap_3()
                                .py_1()
                                .role(gpui_kit::Role::Label)
                                .aria_label(accessible_label.clone())
                                .when(is_commands, |row| {
                                    row.child(
                                        transcript_icon_slot(match commands_icon {
                                            Some(icon) => Icon::new(icon)
                                                .small()
                                                .text_color(colors.muted_foreground)
                                                .into_any_element(),
                                            None => div().into_any_element(),
                                        })
                                        .id(format!("{id}-icon"))
                                        .test_support(),
                                    )
                                })
                                .when_some(permission_icon, |row, (icon, color)| {
                                    row.child(Icon::new(icon).small().text_color(color))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            gpui_kit::component::label::Label::new(label.clone())
                                                .highlights(query.clone())
                                                .font_medium()
                                                .truncate(),
                                        )
                                        .when_some(description.clone(), |row, details| {
                                            row.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(colors.muted_foreground)
                                                    .truncate()
                                                    .child(details),
                                            )
                                        }),
                                )
                                .when_some(shortcut.clone(), |row, keystroke| {
                                    row.child(
                                        div()
                                            .id(format!("{id}-shortcut"))
                                            .test_support()
                                            .flex_none()
                                            .role(gpui_kit::Role::Label)
                                            .aria_label(
                                                rust_i18n::t!(
                                                    "app.shortcuts.badge_aria",
                                                    label = label.clone(),
                                                    value = Kbd::format(&keystroke)
                                                )
                                                .to_string(),
                                            )
                                            .child(Kbd::new(keystroke).outline()),
                                    )
                                })
                        }),
                );
            }
            command = command.group(group);
        }
        command
    }
}
