//! Rendering for the Files tab.

use super::*;
use crate::desktop::view::file_menu::{file_copy_items, file_menu_item, file_open_items, file_reveal_item};
use crate::desktop::view::file_tree::file_icon;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::tree::Tree;
use gpui_kit::rems;

/// Indent per nesting level. Kit's tree reports depth and leaves the inset to
/// the row.
const TREE_INDENT_REM: f32 = 0.75;
/// Row padding the indent guides cross, so they read as one line.
const GUIDE_BLEED: Pixels = px(4.);
/// Characters that stay visible at the end of a name too long for its row.
const NAME_TAIL_CHARS: usize = 10;

/// A name that gives way in the middle: its end holds the extension, and often
/// what tells two files apart.
fn middle_truncated(name: &str) -> gpui_kit::Div {
    let tail_start = name.char_indices().rev().nth(NAME_TAIL_CHARS - 1).map_or(0, |(index, _)| index);
    let (head, tail) = name.split_at(tail_start);
    div()
        .min_w_0()
        .flex()
        .when(!head.is_empty(), |row| row.child(div().min_w_0().truncate().child(head.to_owned())))
        .child(div().flex_shrink_0().child(tail.to_owned()))
}

/// Actions on one entry, shared by the tree rows and the open file.
pub(super) fn entry_menu(
    menu: PopupMenu,
    rel_path: &str,
    is_dir: bool,
    view: &WeakEntity<DesktopView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let menu = if is_dir {
        menu
    } else {
        file_open_items(menu, rel_path, view, window, cx)
    };
    file_copy_items(menu.item(file_reveal_item(rel_path, view)), rel_path, view)
        .separator()
        .item(file_menu_item(
            rust_i18n::t!("app.side_pane.rename_file").to_string(),
            rel_path,
            view,
            |view, path, window, cx| view.start_file_rename(path, window, cx),
        ))
        .item(file_menu_item(
            rust_i18n::t!("app.side_pane.delete_file").to_string(),
            rel_path,
            view,
            |view, path, window, cx| view.confirm_delete_file(path, window, cx),
        ))
}

impl DesktopView {
    pub(in crate::desktop::view::side_pane) fn render_files_pane(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.discover_launch_destinations(window, cx);
        if self.files_pane.stale && self.files_pane.scan.is_none() {
            self.refresh_files(None, cx);
        }
        let tree_shown = self.files_pane.tree_has_rows();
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
            .child(self.render_files_filter(cx))
            .children(self.render_file_notices(cx))
            .child(self.render_file_list(cx))
            .into_any_element()
    }

    /// A rename in progress and the last failure, above the tree or a file.
    pub(super) fn render_file_notices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = cx.theme().colors;
        let rename = self
            .files_pane
            .rename
            .as_ref()
            .map(|rename| self.render_file_rename(rename, cx));
        let error = self.files_pane.error.clone().map(|error| {
            div()
                .px_3()
                .pb_2()
                .child(accessible_error("files-error", error, &colors))
                .into_any_element()
        });
        rename.into_iter().chain(error).collect()
    }

    pub(super) fn render_files_filter(&self, cx: &mut Context<Self>) -> AnyElement {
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
            .child(self.render_tree_options(cx))
            .into_any_element()
    }

    fn render_tree_options(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = "File tree options";
        let (view, show_hidden) = (cx.entity().downgrade(), self.files_pane.show_hidden);
        let any_open = !self.files_pane.expanded.is_empty();
        desktop_ghost_button("files-options")
            .icon(IconName::Ellipsis)
            .small()
            .accessibility_label(label)
            .tooltip(label)
            .dropdown_menu(move |menu, _, _| {
                let (collapse, hidden) = (view.clone(), view.clone());
                menu.item(
                    PopupMenuItem::new("Collapse all folders")
                        .disabled(!any_open)
                        .on_click(move |_, _, cx| {
                            let _updated = collapse.update(cx, |view, cx| {
                                view.files_pane.expanded.clear();
                                view.files_pane.rebuild_tree(None, cx);
                                cx.notify();
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new("Show hidden files")
                        .checked(show_hidden)
                        .on_click(move |_, _, cx| {
                            let _updated = hidden.update(cx, |view, cx| {
                                view.files_pane.show_hidden = !show_hidden;
                                view.refresh_files(None, cx);
                            });
                        }),
                )
            })
            .anchor(Anchor::TopRight)
            .into_any_element()
    }

    pub(super) fn render_file_list(&self, cx: &mut Context<Self>) -> AnyElement {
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
                    let guide = themes::soft_edge_color(&cx.theme().colors);
                    // Hits from different folders can share a name.
                    let parent = path.rsplit_once('/').filter(|_| searching).map(|(parent, _)| parent.to_owned());
                    let icon = match (is_dir, entry.is_expanded()) {
                        (true, true) => IconName::FolderOpen,
                        (true, false) => IconName::FolderClosed,
                        (false, _) => file_icon(&path),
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
                                .relative()
                                .pl(rems(entry.depth() as f32 * TREE_INDENT_REM))
                                .children((0..entry.depth()).map(|level| {
                                    // One line per open folder above, through the icons' centers.
                                    div()
                                        .absolute()
                                        .top(-GUIDE_BLEED)
                                        .bottom(-GUIDE_BLEED)
                                        .left(rems((level as f32 + 0.6) * TREE_INDENT_REM))
                                        .w(px(1.))
                                        .bg(guide)
                                }))
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .child(Icon::new(icon).small().text_color(muted))
                                .child(middle_truncated(file_name(&path)))
                                .children(parent.map(|parent| {
                                    div().min_w_0().truncate().text_xs().text_color(muted).child(parent)
                                })),
                        )
                        .on_click(move |event, window, cx| {
                            let keep = event.click_count() > 1;
                            if !is_dir {
                                let _updated = view.update(cx, |view, cx| {
                                    view.files_pane.tree.update(cx, |tree, cx| tree.focus(window, cx));
                                    view.open_file(open_path.clone(), window, cx);
                                    if keep {
                                        view.keep_file_open(&open_path, cx);
                                    }
                                });
                            }
                        })
                })
                .context_menu(move |_, entry, menu, window, cx| {
                    let path = &entry.item().id;
                    entry_menu(menu, path, menu_directories.contains(path.as_ref()), &menu_view, window, cx)
                }),
            )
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
