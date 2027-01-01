//! One file in its own tab: where it is, what can be done with it, and its
//! text, rendered Markdown, or image.

use super::render::entry_menu;
use super::*;
use crate::desktop::diff_preferences::apply_diff_appearance;
use crate::desktop::markdown::render_markdown_view;
use gpui_kit::ClipboardItem;
use gpui_kit::component::diff::Diff;

/// Pane width from which the tree fits beside a readable file.
const DOCKED_TREE_MIN_PANE_WIDTH: f32 = 640.;
const DOCKED_TREE_WIDTH_REMS: f32 = 15.;
/// Siblings offered by one breadcrumb folder; the tree has the rest.
const MAX_SIBLINGS: usize = 40;

fn has_preview(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown"))
}

impl DesktopView {
    pub(in crate::desktop::view::side_pane) fn render_file_pane(
        &mut self,
        path: &Rc<str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.discover_launch_destinations(window, cx);
        if self.files_pane.stale && self.files_pane.scan.is_none() {
            self.refresh_files(None, cx);
        }
        self.load_file(path, cx);
        let pane_width = match self.side_pane_placement(window) {
            SidePanePlacement::Beside(width) => width,
            _ => self.main_column_width(window),
        };
        let has_room = pane_width >= DOCKED_TREE_MIN_PANE_WIDTH;
        let divider = pane_divider("open-file-tree-divider", true, &cx.theme().colors);
        div()
            .id("side-pane-file")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.render_open_file_header(path, has_room, cx))
                    .children(self.render_file_notices(cx))
                    .children(
                        self.files_pane
                            .open_files
                            .get(path)
                            .map(|open| self.render_open_file(path, open, cx)),
                    ),
            )
            .when(has_room && self.files_pane.tree_docked, |pane| {
                pane.child(divider).child(
                    div()
                        .id("open-file-tree")
                        .test_support()
                        .flex_shrink_0()
                        .w(gpui_kit::rems(DOCKED_TREE_WIDTH_REMS))
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(self.render_files_filter(cx))
                        .child(self.render_file_list(cx)),
                )
            })
            .into_any_element()
    }

    fn render_open_file_header(&self, path: &Rc<str>, has_room: bool, cx: &mut Context<Self>) -> AnyElement {
        let actions = rust_i18n::t!("app.side_pane.file_actions").to_string();
        let (view, menu_path) = (cx.entity().downgrade(), path.clone());
        let soft_wrap = self.preferences.diff.soft_wrap();
        let open = self.files_pane.open_files.get(path);
        // A copy of a cut-off file would look complete.
        let copy = open.and_then(|open| match &open.content {
            OpenFileContent::Text { text, truncated: false, .. } => Some(text.clone()),
            _ => None,
        });
        let copy_label = "Copy file contents";
        div()
            .flex()
            .items_center()
            .gap_1()
            .p_2()
            .child(self.render_breadcrumb(path, cx))
            .when(has_preview(path), |header| {
                let source = open.is_some_and(|open| open.view_source);
                let label = if source { "Show preview" } else { "Show source" };
                let path = path.clone();
                header.child(
                    desktop_ghost_button("open-file-source")
                        .icon(if source { IconName::Eye } else { IconName::FileCode })
                        .small()
                        .accessibility_label(label)
                        .tooltip(label)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(open) = view.files_pane.open_files.get_mut(&path) {
                                open.view_source = !open.view_source;
                                cx.notify();
                            }
                        })),
                )
            })
            .child(
                desktop_ghost_button("open-file-copy")
                    .icon(IconName::Copy)
                    .small()
                    .accessibility_label(copy_label)
                    .tooltip(copy_label)
                    .desktop_disabled(copy.is_none())
                    .on_click(move |_, window, cx| {
                        if let Some(text) = &copy {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                            notifications::copied_to_clipboard(window, cx);
                        }
                    }),
            )
            .child(self.render_tree_toggle(path, has_room, cx))
            .child(
                desktop_ghost_button("open-file-actions")
                    .icon(IconName::Ellipsis)
                    .small()
                    .accessibility_label(actions.clone())
                    .tooltip(actions)
                    .dropdown_menu(move |menu, window, cx| {
                        let wrap_view = view.clone();
                        let menu = menu
                            .item(PopupMenuItem::new("Word wrap").checked(soft_wrap).on_click(move |_, _, cx| {
                                let _updated = wrap_view.update(cx, |view, cx| view.set_diff_soft_wrap(!soft_wrap, cx));
                            }))
                            .separator();
                        entry_menu(menu, &menu_path, false, &view, window, cx)
                    })
                    .anchor(Anchor::TopRight),
            )
            .into_any_element()
    }

    /// Dock the tree beside the file, or go to it when both do not fit.
    fn render_tree_toggle(&self, path: &Rc<str>, has_room: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = if has_room { "File tree" } else { "Show in file tree" };
        let path = path.clone();
        desktop_ghost_button("open-file-tree-toggle")
            .icon(IconName::ListTree)
            .small()
            .accessibility_label(label)
            .tooltip(label)
            .when(has_room, |button| button.toggled(self.files_pane.tree_docked))
            .on_click(cx.listener(move |view, _, window, cx| {
                if has_room {
                    view.files_pane.tree_docked = !view.files_pane.tree_docked;
                    cx.notify();
                } else {
                    view.show_in_file_tree(&path, window, cx);
                }
            }))
            .into_any_element()
    }

    /// The path, where each folder lists the files beside the next segment.
    fn render_breadcrumb(&self, path: &Rc<str>, cx: &mut Context<Self>) -> AnyElement {
        let muted = themes::muted_text(&cx.theme().colors);
        let folders = path.match_indices('/').filter_map(|(end, _)| path.get(..end));
        div()
            .id("open-file-path")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(path.to_string())
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .text_sm()
            .children(folders.map(|folder| {
                let siblings: Vec<String> = self
                    .files_pane
                    .entries
                    .iter()
                    .filter(|entry| {
                        !entry.is_dir && entry.rel_path.rsplit_once('/').is_some_and(|(parent, _)| parent == folder)
                    })
                    .map(|entry| entry.rel_path.clone())
                    .take(MAX_SIBLINGS)
                    .collect();
                let view = cx.entity().downgrade();
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .text_color(muted)
                    .child(
                        desktop_ghost_button(format!("open-file-folder-{folder}"))
                            .label(file_name(folder).to_owned())
                            .xsmall()
                            .accessibility_label(format!("Files in {folder}"))
                            .desktop_disabled(siblings.is_empty())
                            .dropdown_menu(move |menu, _, _| {
                                siblings.iter().fold(menu, |menu, sibling| {
                                    let (view, sibling) = (view.clone(), sibling.clone());
                                    menu.item(PopupMenuItem::new(file_name(&sibling).to_owned()).on_click(
                                        move |_, window, cx| {
                                            let _updated =
                                                view.update(cx, |view, cx| view.open_file(sibling.clone(), window, cx));
                                        },
                                    ))
                                })
                            }),
                    )
                    .child("/")
            }))
            .child(div().px_1().min_w_0().truncate().child(file_name(path).to_owned()))
            .into_any_element()
    }

    fn render_open_file(&self, path: &Rc<str>, open: &OpenFile, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let muted = themes::muted_text(&colors);
        let unavailable = || rust_i18n::t!("app.files.preview_unavailable", path = file_name(path)).to_string();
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
            OpenFileContent::Text { viewer, text, truncated } => body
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
                .map(|body| {
                    if has_preview(path) && !open.view_source {
                        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
                        return body.child(
                            div()
                                .id("open-file-preview")
                                .test_support()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .px_4()
                                .child(render_markdown_view(format!("file-{path}"), text.clone(), folder, cx)),
                        );
                    }
                    body.child(
                        div().id("open-file-text").test_support().flex_1().min_h_0().w_full().child(
                            // The tab's own header already names the file.
                            apply_diff_appearance(
                                Diff::new(viewer),
                                &self.preferences.diff,
                                self.preferences.diff.soft_wrap(),
                                cx,
                            )
                            .header_visible(false)
                            .border_0(),
                        ),
                    )
                }),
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
}
