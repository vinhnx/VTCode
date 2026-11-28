//! Tag manager full-screen surface rendering for `DesktopView`.

use super::*;

impl DesktopView {
    /// Full-screen management surface for tags and per-project tag edits.
    pub(in crate::desktop::view) fn render_tag_manager(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let state = &self.preferences.workspace_tags;
        let tags = state.all_tags();
        let projects = self.preferences.recent_workspaces.clone();
        let active = state.active.clone();

        let hairline = || div().h(px(1.)).w_full().bg(themes::hairline(colors.popover, colors.foreground));

        let mut body = div()
            .id("tag-manager-body")
            .flex()
            .flex_col()
            .gap_3()
            .max_h(px(520.))
            .lock_scroll_axis()
            .overflow_y_scroll();

        body = body.child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child("A tag exists while a project carries it. Renaming onto an existing tag merges them."),
        );

        if let Some(error) = &self.tag_panel.tag_error {
            body = body.child(accessible_error("tag-manager-error", error.clone(), &colors));
        }

        // Tag list: rename and delete.
        for (tag, count) in &tags {
            let is_renaming = self.tag_panel.tag_rename_target.as_deref() == Some(tag.as_str());
            let is_deleting = self.tag_panel.tag_delete_target.as_deref() == Some(tag.as_str());
            let selected = active.contains(tag);
            let pinned = self.preferences.pinned.is_tag_pinned(tag);
            let row_weak = weak.clone();
            let row_tag = tag.clone();
            let rename_tag = tag.clone();
            let delete_tag = tag.clone();
            let pin_tag = tag.clone();
            let pin_weak = weak.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(project_tag_chip(tag, selected, &colors))
                            .child(div().flex_1())
                            .child(div().text_xs().text_color(colors.muted_foreground).child(format!("{count}")))
                            .when(selected, |row| row.child(div().text_xs().text_color(colors.primary).child("active")))
                            .when(pinned, |row| row.child(div().text_xs().text_color(colors.primary).child("pinned")))
                            .child({
                                desktop_ghost_button(format!("tag-manager-pin-{tag}"))
                                    .icon(IconName::Pin)
                                    .accessibility_label(format!("{} tag {tag}", if pinned { "Unpin" } else { "Pin" }))
                                    .tooltip(format!("{} {tag}", if pinned { "Unpin" } else { "Pin" }))
                                    .toggled(pinned)
                                    .on_click(move |_, _, cx| {
                                        let _updated =
                                            pin_weak.update(cx, |view, cx| view.toggle_pin_tag(&pin_tag, cx));
                                    })
                            })
                            .child(
                                desktop_ghost_button(format!("tag-manager-rename-{tag}"))
                                    .icon(IconName::Pencil)
                                    .accessibility_label(format!("Rename tag {tag}"))
                                    .tooltip(format!("Rename {tag}"))
                                    .on_click(move |_, window, cx| {
                                        let _updated = row_weak.update(cx, |view, cx| {
                                            view.start_tag_rename(&rename_tag, window, cx);
                                        });
                                    }),
                            )
                            .child({
                                let delete_weak = weak.clone();
                                desktop_ghost_button(format!("tag-manager-delete-{tag}"))
                                    .icon(IconName::Trash)
                                    .accessibility_label(format!("Delete tag {tag}"))
                                    .tooltip(format!("Delete {tag}"))
                                    .on_click(move |_, _, cx| {
                                        let _updated = delete_weak.update(cx, |view, cx| {
                                            view.tag_panel.tag_delete_target = Some(delete_tag.clone());
                                            view.tag_panel.tag_rename_target = None;
                                            view.tag_panel.tag_error = None;
                                            cx.notify();
                                        });
                                    })
                            }),
                    )
                    .when(is_renaming, |column| {
                        column.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(Input::new(&self.tag_panel.tag_rename_input).small().flex_1())
                                .child({
                                    let save_weak = weak.clone();
                                    desktop_primary_button("tag-manager-rename-save")
                                        .label("Rename")
                                        .small()
                                        .on_click(move |_, _, cx| {
                                            let _updated = save_weak.update(cx, |view, cx| view.confirm_tag_rename(cx));
                                        })
                                })
                                .child({
                                    let cancel_weak = weak.clone();
                                    desktop_ghost_button("tag-manager-rename-cancel")
                                        .label("Cancel")
                                        .small()
                                        .on_click(move |_, _, cx| {
                                            let _updated = cancel_weak.update(cx, |view, cx| {
                                                view.tag_panel.tag_rename_target = None;
                                                cx.notify();
                                            });
                                        })
                                }),
                        )
                    })
                    .when(is_deleting, |column| {
                        column.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .text_sm()
                                        .child(format!("Delete \"{row_tag}\" from {count} projects?")),
                                )
                                .child({
                                    let confirm_weak = weak.clone();
                                    desktop_danger_button("tag-manager-delete-confirm")
                                        .label("Delete")
                                        .small()
                                        .on_click(move |_, _, cx| {
                                            let _updated =
                                                confirm_weak.update(cx, |view, cx| view.confirm_tag_delete(cx));
                                        })
                                })
                                .child({
                                    let cancel_weak = weak.clone();
                                    desktop_ghost_button("tag-manager-delete-cancel")
                                        .label("Cancel")
                                        .small()
                                        .on_click(move |_, _, cx| {
                                            let _updated = cancel_weak.update(cx, |view, cx| {
                                                view.tag_panel.tag_delete_target = None;
                                                cx.notify();
                                            });
                                        })
                                }),
                        )
                    }),
            );
        }
        body = body
            .child(hairline())
            .child(div().text_xs().text_color(colors.muted_foreground).child("Projects"));

        for path in projects {
            let tags = state.workspaces.get(&path).cloned().unwrap_or_default();
            let expanded = self.tag_panel.tag_project_editor.as_deref() == Some(path.as_str());
            let editor_weak = weak.clone();
            let editor_path = path.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(IconName::Folder).small().text_color(colors.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .truncate()
                                    .child(workspace_short_name(&path).to_string()),
                            )
                            .child({
                                let mut chips = div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .overflow_hidden()
                                    .max_w(gpui_kit::rems(17.5));
                                for tag in tags.iter().take(3) {
                                    chips = chips.child(project_tag_chip(tag, active.contains(tag), &colors));
                                }
                                if tags.len() > 3 {
                                    chips = chips.child(
                                        Tag::custom(
                                            colors.secondary,
                                            colors.muted_foreground,
                                            themes::soft_edge_color(&colors),
                                        )
                                        .small()
                                        .rounded_full()
                                        .text_xs()
                                        .child(format!("+{}", tags.len() - 3)),
                                    );
                                }
                                chips
                            })
                            .child(
                                desktop_ghost_button(opaque_path_element_id("tag-manager-edit", &path))
                                    .icon(IconName::Pencil)
                                    .accessibility_label(format!("Edit tags for {path}"))
                                    .tooltip("Edit tags")
                                    .on_click(move |_, window, cx| {
                                        let _updated = editor_weak.update(cx, |view, cx| {
                                            view.tag_panel.tag_project_editor = Some(editor_path.clone());
                                            view.tag_panel
                                                .tag_project_input
                                                .update(cx, |input, cx| input.set_value("", window, cx));
                                            view.tag_panel.tag_delete_target = None;
                                            view.tag_panel.tag_rename_target = None;
                                            view.tag_panel.tag_error = None;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .when(expanded, |_column| {
                        let mut editor = div().flex().flex_col().gap_2();
                        for tag in &tags {
                            let remove_weak = weak.clone();
                            let remove_path = path.clone();
                            let remove_tag = tag.clone();
                            let remove_id = format!("{}-{tag}", opaque_path_element_id("tag-manager-remove", &path));
                            editor = editor.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(project_tag_chip(tag, active.contains(tag), &colors))
                                    .child(div().flex_1())
                                    .child(
                                        desktop_ghost_button(remove_id)
                                            .icon(IconName::X)
                                            .accessibility_label(format!("Remove tag {tag}"))
                                            .on_click(move |_, _, cx| {
                                                let _updated = remove_weak.update(cx, |view, cx| {
                                                    view.remove_project_tag(&remove_path, &remove_tag, cx);
                                                });
                                            }),
                                    ),
                            );
                        }
                        let add_weak = weak.clone();
                        let add_path = path.clone();
                        let at_cap = tags.len() >= MAX_TAGS_PER_WORKSPACE;
                        editor
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(Input::new(&self.tag_panel.tag_project_input).small().flex_1())
                                    .child(
                                        desktop_secondary_button("tag-manager-add")
                                            .label("Add tag")
                                            .small()
                                            .desktop_disabled(at_cap)
                                            .on_click(move |_, window, cx| {
                                                let _updated = add_weak.update(cx, |view, cx| {
                                                    view.add_project_tag(&add_path, window, cx);
                                                });
                                            }),
                                    ),
                            )
                            .when(at_cap, |editor| {
                                editor.child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(format!("At the {MAX_TAGS_PER_WORKSPACE}-tag limit")),
                                )
                            })
                    }),
            );
        }

        let close_weak = weak.clone();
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
                    .id("tag-manager-dialog")
                    .test_support()
                    .track_focus(&self.tag_panel.tag_manager_focus)
                    .focus_trap("tag-manager-dialog", &self.tag_panel.tag_manager_focus)
                    .on_mouse_down_out(move |_, window, cx| {
                        let _updated = close_weak.update(cx, |view, cx| view.close_tag_manager(window, cx));
                    })
                    .role(gpui_kit::Role::Dialog)
                    .accessibility_id("tag-manager-dialog")
                    .aria_label("Manage tags")
                    .w(px(560.))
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_base().font_semibold().child("Manage tags"))
                            .child({
                                let close_weak = weak.clone();
                                desktop_dismiss_button("tag-manager-dismiss", "Close tags").on_click(
                                    move |_, window, cx| {
                                        let _updated =
                                            close_weak.update(cx, |view, cx| view.close_tag_manager(window, cx));
                                    },
                                )
                            }),
                    )
                    .child(body),
            )
            .into_any_element()
    }
}
