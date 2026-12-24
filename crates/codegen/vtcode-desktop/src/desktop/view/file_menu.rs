//! Menu entries for one workspace file, shared by every place that names one:
//! the tree, a file tab, a diff header, and a changes card.

use super::*;
use crate::desktop::files::file_name;
use crate::desktop::notifications;
use gpui_kit::ClipboardItem;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

pub(super) type FileAction = fn(&mut DesktopView, String, &mut Window, &mut Context<DesktopView>);

pub(super) fn file_menu_item(
    label: impl Into<gpui_kit::SharedString>,
    path: &str,
    view: &WeakEntity<DesktopView>,
    action: FileAction,
) -> PopupMenuItem {
    let (view, path) = (view.clone(), path.to_owned());
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _updated = view.update(cx, |view, cx| action(view, path.clone(), window, cx));
    })
}

/// Ways to look at an existing file, here or in another app.
pub(super) fn file_open_items(
    menu: PopupMenu,
    path: &str,
    view: &WeakEntity<DesktopView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let item = |label: String, action: FileAction| file_menu_item(label, path, view, action);
    menu.item(item(rust_i18n::t!("app.side_pane.open_file").to_string(), |view, path, window, cx| {
        view.open_file(path, window, cx);
    }))
    .item(item(rust_i18n::t!("app.side_pane.open_in_editor").to_string(), |view, path, _, cx| {
        view.open_file_externally(path, cx);
    }))
    .when_some(view.upgrade(), |menu, view| {
        let destinations = view.read(cx).file_destinations();
        let (view, path) = (view.downgrade(), path.to_owned());
        menu.submenu("Open in", window, cx, move |menu, _, _| {
            destinations.iter().fold(menu, |menu, destination| {
                let (view, path, app) = (view.clone(), path.clone(), destination.external_editor());
                menu.item(PopupMenuItem::new(destination.label()).on_click(move |_, _, cx| {
                    let _updated = view.update(cx, |view, cx| view.open_file_in(path.clone(), app, cx));
                }))
            })
        })
    })
    .item(item(rust_i18n::t!("app.side_pane.mention_file").to_string(), |view, path, window, cx| {
        view.mention_file(&path, window, cx);
    }))
}

pub(super) fn file_reveal_item(path: &str, view: &WeakEntity<DesktopView>) -> PopupMenuItem {
    file_menu_item(rust_i18n::t!("app.side_pane.reveal_in_finder").to_string(), path, view, |view, path, _, cx| {
        if let Some(path) = view.absolute_file_path(&path) {
            cx.reveal_path(&path);
        }
    })
}

/// The names of a file, which outlive the file itself.
pub(super) fn file_copy_items(menu: PopupMenu, path: &str, view: &WeakEntity<DesktopView>) -> PopupMenu {
    let item = |label: String, action: FileAction| file_menu_item(label, path, view, action);
    menu.item(item(rust_i18n::t!("app.side_pane.copy_path").to_string(), |view, path, _, cx| {
        if let Some(path) = view.absolute_file_path(&path) {
            cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
        }
    }))
    .item(item("Copy relative path".to_owned(), |_, path, window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(path));
        notifications::copied_to_clipboard(window, cx);
    }))
    .item(item("Copy file name".to_owned(), |_, path, window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(file_name(&path).to_owned()));
        notifications::copied_to_clipboard(window, cx);
    }))
}
