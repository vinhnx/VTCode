//! Rendering for the Files tab.

use super::*;
use crate::desktop::diff_preferences::apply_diff_appearance;
use gpui_kit::component::diff::Diff;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::tree::Tree;
use gpui_kit::rems;

/// Indent per nesting level. Kit's tree reports depth and leaves the inset to
/// the row.
const TREE_INDENT_REM: f32 = 0.75;

/// Actions on one entry, shared by the tree rows and the open file.
fn entry_menu(menu: PopupMenu, rel_path: &str, is_dir: bool, view: &WeakEntity<DesktopView>) -> PopupMenu {
    type Action = fn(&mut DesktopView, String, &mut Window, &mut Context<DesktopView>);
    let item = |label: String, action: Action| {
        let (view, path) = (view.clone(), rel_path.to_owned());
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _updated = view.update(cx, |view, cx| action(view, path.clone(), window, cx));
        })
    };
    let menu = if is_dir {
        menu
    } else {
        menu.item(item(rust_i18n::t!("app.side_pane.open_file").to_string(), |view, path, window, cx| {
            view.open_file(path, window, cx);
        }))
        .item(item(rust_i18n::t!("app.side_pane.open_in_editor").to_string(), |view, path, _, cx| {
            view.open_file_externally(path, cx);
        }))
        .item(item(rust_i18n::t!("app.side_pane.mention_file").to_string(), |view, path, window, cx| {
            view.mention_file(&path, window, cx);
        }))
    };
    menu.item(item(rust_i18n::t!("app.side_pane.reveal_in_finder").to_string(), |view, path, _, cx| {
        if let Some(path) = view.absolute_file_path(&path) {
            cx.reveal_path(&path);
        }
    }))
    .item(item(rust_i18n::t!("app.side_pane.copy_path").to_string(), |view, path, _, cx| {
        if let Some(path) = view.absolute_file_path(&path) {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path.display().to_string()));
        }
    }))
    .separator()
    .item(item(rust_i18n::t!("app.side_pane.rename_file").to_string(), |view, path, window, cx| {
        view.start_file_rename(path, window, cx);
    }))
    .item(item(rust_i18n::t!("app.side_pane.delete_file").to_string(), |view, path, window, cx| {
        view.confirm_delete_file(path, window, cx);
    }))
}

impl DesktopView {
    pub(in crate::desktop::view::side_pane) fn render_files_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.files_pane.stale && self.files_pane.scan.is_none() {
            self.refresh_files(None, cx);
        }
        let colors = cx.theme().colors;
        let tree_shown = self.files_pane.open_file.is_none() && self.files_pane.tree_has_rows();
        let focus = if tree_shown {
            self.side_pane.content_focus.clone()
        } else {
            self.files_pane.tree.focus_handle(cx)
        };
        div()
            .id("side-pane-files")
            .test_support()
            .track_focus(&focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .map(|pane| match self.files_pane.open_file.as_ref() {
                Some(open) => pane.child(self.render_open_file_header(open, cx)),
                None => pane.child(self.render_files_filter(cx)),
            })
            .when_some(self.files_pane.rename.as_ref(), |pane, rename| pane.child(self.render_file_rename(rename, cx)))
            .when_some(self.files_pane.error.clone(), |pane, error| {
                pane.child(div().px_3().pb_2().child(accessible_error("files-error", error, &colors)))
            })
            .map(|pane| match self.files_pane.open_file.as_ref() {
                Some(open) => pane.child(self.render_open_file(open, cx)),
                None => pane.child(self.render_file_list(cx)),
            })
            .into_any_element()
    }

    fn render_files_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let refresh = rust_i18n::t!("app.files.refresh_tooltip").to_string();
        div()
            .flex()
            .items_center()
            .gap_1()
            .p_2()
            .child(
                Input::new(&self.files_pane.filter)
                    .id("files-filter")
                    .flex_1()
                    .min_w_0()
                    .small()
                    .aria_label(rust_i18n::t!("app.side_pane.filter_files").to_string())
                    .prefix(Icon::new(IconName::Search).small())
                    .cleanable(true),
            )
            .child(
                desktop_ghost_button("files-refresh")
                    .icon(IconName::RefreshCw)
                    .small()
                    .accessibility_label(refresh.clone())
                    .tooltip_with_action(refresh, &RefreshWorkspace, Some(key_context::DESKTOP))
                    .desktop_disabled(self.workspace.is_none() || self.files_pane.scan.is_some())
                    .on_click(cx.listener(|view, _, _, cx| view.refresh_files(None, cx))),
            )
            .into_any_element()
    }

    fn render_file_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = themes::muted_text(&cx.theme().colors);
        let message = |id: &'static str, title: String, description: String| {
            centered_empty_state(title, description, SidePaneTab::Files.icon())
                .id(id)
                .test_support()
                .into_any_element()
        };
        if self.workspace.is_none() {
            return message(
                "files-no-workspace",
                rust_i18n::t!("app.files.no_workspace_title").to_string(),
                rust_i18n::t!("app.files.no_workspace_description").to_string(),
            );
        }
        if !self.files_pane.scanned {
            return div()
                .id("files-loading")
                .test_support()
                .p_3()
                .child(loading_marker_row(
                    "files-loading-label",
                    rust_i18n::t!("app.files.scanning").to_string(),
                    muted,
                    cx,
                ))
                .into_any_element();
        }
        if self.files_pane.entries.is_empty() {
            return message(
                "files-empty",
                rust_i18n::t!("app.files.empty_title").to_string(),
                rust_i18n::t!("app.files.empty_description").to_string(),
            );
        }
        if self.files_pane.hits == Some(0) {
            let note = rust_i18n::t!("app.side_pane.no_matching_files").to_string();
            return div()
                .id("files-no-match")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(note.clone())
                .p_3()
                .text_sm()
                .text_color(muted)
                .child(note)
                .into_any_element();
        }
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(self.render_file_tree(cx))
            .when(self.files_pane.truncated, |list| {
                list.child(
                    div()
                        .id("files-capped")
                        .test_support()
                        .px_3()
                        .py_2()
                        .text_xs()
                        .text_color(muted)
                        .child(
                            rust_i18n::t!(
                                "app.side_pane.files_capped",
                                count = files::SNAPSHOT_MAX_ENTRIES,
                                depth = files::SNAPSHOT_MAX_DEPTH
                            )
                            .to_string(),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_file_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let searching = self.files_pane.hits.is_some();
        let view = cx.entity().downgrade();
        let menu_view = view.clone();
        let directories = self.files_pane.directories.clone();
        let menu_directories = directories.clone();
        div()
            .id("files-tree")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .px_1()
            .on_action(cx.listener(|view, _: &OpenSelectedFile, window, cx| view.open_selected_file(window, cx)))
            .on_action(cx.listener(|view, _: &SelectFirstFile, _, cx| view.files_pane.select_edge(true, cx)))
            .on_action(cx.listener(|view, _: &SelectLastFile, _, cx| view.files_pane.select_edge(false, cx)))
            .on_action(cx.listener(|view, _: &RenameSelectedFile, window, cx| {
                if let Some(path) = view.files_pane.selected_path(cx) {
                    view.start_file_rename(path, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &DeleteSelectedFile, window, cx| {
                if let Some(path) = view.files_pane.selected_path(cx) {
                    view.confirm_delete_file(path, window, cx);
                }
            }))
            .child(
                Tree::new(&self.files_pane.tree, move |_, entry, selected, _, cx| {
                    let path = entry.item().id.clone();
                    let is_dir = directories.contains(path.as_ref());
                    let muted = themes::muted_text(&cx.theme().colors);
                    // Hits from different folders can share a name.
                    let parent = path.rsplit_once('/').filter(|_| searching).map(|(parent, _)| parent.to_owned());
                    let icon = match (is_dir, entry.is_expanded()) {
                        (true, true) => IconName::FolderOpen,
                        (true, false) => IconName::FolderClosed,
                        (false, _) => IconName::FileText,
                    };
                    let label = if is_dir {
                        rust_i18n::t!("app.files.folder_accessibility", path = path.as_ref())
                    } else {
                        rust_i18n::t!("app.files.file_accessibility", path = path.as_ref())
                    };
                    let view = view.clone();
                    let open_path = path.to_string();
                    ListItem::new(format!("file-row-{path}"))
                        .selected(selected)
                        .accessibility_label(label.to_string())
                        .child(
                            div()
                                .pl(rems(entry.depth() as f32 * TREE_INDENT_REM))
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .child(Icon::new(icon).small().text_color(muted))
                                .child(div().flex_shrink_0().child(file_name(&path).to_owned()))
                                .children(parent.map(|parent| {
                                    div().min_w_0().truncate().text_xs().text_color(muted).child(parent)
                                })),
                        )
                        .on_click(move |_, window, cx| {
                            if !is_dir {
                                let _updated = view.update(cx, |view, cx| {
                                    view.files_pane.tree.update(cx, |tree, cx| tree.focus(window, cx));
                                    view.open_file(open_path.clone(), window, cx);
                                });
                            }
                        })
                })
                .context_menu(move |_, entry, menu, _, _| {
                    let path = &entry.item().id;
                    entry_menu(menu, path, menu_directories.contains(path.as_ref()), &menu_view)
                }),
            )
            .into_any_element()
    }

    fn render_open_file_header(&self, open: &OpenFile, cx: &mut Context<Self>) -> AnyElement {
        let back = rust_i18n::t!("app.side_pane.back_to_files").to_string();
        let actions = rust_i18n::t!("app.side_pane.file_actions").to_string();
        let (view, path) = (cx.entity().downgrade(), open.rel_path.clone());
        div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .child(
                desktop_ghost_button("close-file")
                    .icon(IconName::ArrowLeft)
                    .small()
                    .accessibility_label(back.clone())
                    .tooltip(back)
                    .on_click(cx.listener(|view, _, window, cx| view.close_file(window, cx))),
            )
            .child(
                div()
                    .id("open-file-path")
                    .test_support()
                    .aria_label(open.rel_path.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(open.rel_path.clone()),
            )
            .child(
                desktop_ghost_button("open-file-actions")
                    .icon(IconName::Ellipsis)
                    .small()
                    .accessibility_label(actions.clone())
                    .tooltip(actions)
                    .dropdown_menu(move |menu, _, _| entry_menu(menu, &path, false, &view))
                    .anchor(Anchor::TopRight),
            )
            .into_any_element()
    }

    fn render_open_file(&self, open: &OpenFile, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let muted = themes::muted_text(&colors);
        let unavailable =
            || rust_i18n::t!("app.files.preview_unavailable", path = file_name(&open.rel_path)).to_string();
        let body = div()
            .id("open-file")
            .test_support()
            .track_focus(&self.files_pane.preview_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col();
        match &open.content {
            OpenFileContent::Loading => body.child(div().p_3().child(loading_marker_row(
                "open-file-loading",
                rust_i18n::t!("app.configuration.loading_value").to_string(),
                muted,
                cx,
            ))),
            OpenFileContent::Unavailable => {
                let message = unavailable();
                body.child(
                    div()
                        .id("open-file-unavailable")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(message.clone())
                        .p_3()
                        .text_sm()
                        .text_color(muted)
                        .child(message),
                )
            }
            OpenFileContent::Text { viewer, truncated } => body
                .when(*truncated, |body| {
                    body.child(
                        div()
                            .id("open-file-capped")
                            .test_support()
                            .px_3()
                            .pb_2()
                            .text_xs()
                            .text_color(muted)
                            .child(rust_i18n::t!("app.side_pane.preview_capped").to_string()),
                    )
                })
                .child(
                    div().id("open-file-text").test_support().flex_1().min_h_0().w_full().child(
                        // The tab's own header already names the file.
                        apply_diff_appearance(
                            Diff::new(viewer),
                            &self.preferences.diff,
                            self.preferences.diff.soft_wrap(),
                        )
                        .header_visible(false)
                        .border_0(),
                    ),
                ),
            OpenFileContent::Image(image) => {
                let message = unavailable();
                body.items_center().justify_center().p_3().overflow_hidden().child(
                    // The id keeps animated images advancing past frame 0.
                    img(image.clone())
                        .id("open-file-image")
                        .max_w_full()
                        .max_h_full()
                        .object_fit(gpui_kit::ObjectFit::Contain)
                        .with_fallback(move || div().text_sm().child(message.clone()).into_any_element())
                        .test_support(),
                )
            }
        }
        .into_any_element()
    }

    fn render_file_rename(&self, rename: &FileRename, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let title = rust_i18n::t!("app.side_pane.rename_title", name = file_name(&rename.rel_path)).to_string();
        let blank = rename.input.read(cx).value().trim().is_empty();
        div()
            .id("file-rename")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(title.clone())
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .pb_3()
            .child(div().text_sm().font_medium().truncate().child(title.clone()))
            .child(
                Input::new(&rename.input)
                    .id("file-rename-input")
                    .small()
                    .aria_label(title)
                    .disabled(rename.pending),
            )
            .when_some(rename.error.clone(), |form, error| {
                form.child(accessible_error("file-rename-error", error, &colors))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        desktop_secondary_button("file-rename-cancel")
                            .label(rust_i18n::t!("app.side_pane.rename_cancel").to_string())
                            .small()
                            .desktop_disabled(rename.pending)
                            .on_click(cx.listener(|view, _, window, cx| view.cancel_file_rename(window, cx))),
                    )
                    .child(
                        desktop_primary_button("file-rename-commit")
                            .label(rust_i18n::t!("app.side_pane.rename_action").to_string())
                            .small()
                            .desktop_disabled(blank || rename.pending)
                            .on_click(cx.listener(|view, _, window, cx| view.commit_file_rename(window, cx))),
                    ),
            )
            .into_any_element()
    }
}
