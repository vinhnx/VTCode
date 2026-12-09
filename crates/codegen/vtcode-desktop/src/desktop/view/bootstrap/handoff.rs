//! Handoff URL delivery to the window chosen for activation.
//!
//! Delivery resolves the content view through that window's Kit `Root` and
//! updates it directly. A stored view/window pair goes stale when one window
//! closes while another remains, and a window-dispatched action would depend
//! on the current focus being inside the content subtree (Kit overlays live in
//! a sibling `Root` layer). Resolving through `Root::view()` avoids both.

use super::*;

/// Route handoff links to a live window. A handoff with no live window
/// reopens first: dropping the links silently would strand CLI `/desktop`
/// invocations against a windowless app, and reopening also raises a hidden
/// or backgrounded window since the user invoked the app. Only a failed
/// reopen drops the links: there is no surface to report on.
pub(in crate::desktop::view) fn dispatch_handoff_links(cx: &mut App, links: Vec<protocol::handoff_url::HandoffLink>) {
    if links.is_empty() {
        return;
    }
    let window = match open_or_activate_main_window(cx, None, None) {
        Ok(window) => window,
        Err(error) => {
            vtcode_commons::diagnostics::stderr(format_args!("handoff delivery missed its window: {error}"));
            return;
        }
    };
    let Some(view) = desktop_view_for_window(cx, window, "handoff delivery") else {
        return;
    };
    if window
        .update(cx, |_, window, cx| {
            view.update(cx, |view, cx| {
                for link in links {
                    view.handle_handoff_link(link, window, cx);
                }
            });
        })
        .is_err()
    {
        vtcode_commons::diagnostics::stderr(format_args!("handoff delivery missed its window"));
    }
}

/// Route settings links (CLI `/local guide`) to a live window. These carry
/// no session identity: they only select a settings tab. The workspace in
/// the link identifies the sending CLI session's workspace, so delivery
/// prefers the open window already showing that workspace (canonicalized
/// like session handoffs). Tab content is app-global guidance, so when no
/// window matches, any live window may receive the link.
pub(in crate::desktop::view) fn dispatch_settings_links(
    cx: &mut App,
    links: Vec<protocol::handoff_url::DesktopSettingsLink>,
) {
    for link in links {
        let Some(tab) = settings::SettingsTab::from_name(&link.tab) else {
            vtcode_commons::diagnostics::stderr(format_args!("unknown settings tab: {}", link.tab));
            continue;
        };
        let Some((window, view)) = settings_destination(cx, &link.workspace) else {
            continue;
        };
        match window.update(cx, |_, window, cx| {
            view.update(cx, |view, cx| view.open_deeplink(deeplinks::DeepLink::SettingsTab(tab), window, cx))
        }) {
            Ok(true) => {}
            Ok(false) => {
                vtcode_commons::diagnostics::stderr(format_args!("settings link could not open tab: {}", link.tab));
            }
            Err(_) => {
                vtcode_commons::diagnostics::stderr(format_args!("settings link delivery missed its window"));
            }
        }
    }
}

/// Resolve the window a settings link should land in: the live window whose
/// workspace matches the link's (activated best-effort), otherwise the
/// activated main window, creating one when the app is windowless.
fn settings_destination(cx: &mut App, workspace: &Path) -> Option<(gpui_kit::AnyWindowHandle, Entity<DesktopView>)> {
    if let Some(window) = workspace_matching_window(cx, workspace) {
        let view = desktop_view_for_window(cx, window, "settings link delivery")?;
        return Some((window, view));
    }
    let window = match open_or_activate_main_window(cx, None, None) {
        Ok(window) => window,
        Err(error) => {
            vtcode_commons::diagnostics::stderr(format_args!("settings link delivery missed its window: {error}"));
            return None;
        }
    };
    let view = desktop_view_for_window(cx, window, "settings link delivery")?;
    Some((window, view))
}

/// Find the open window already showing `workspace`, canonicalizing the
/// link path exactly like session handoffs so symlinked/relative spellings
/// still match. A vanished window yields `None` and the caller falls back
/// to the activated main window.
fn workspace_matching_window(cx: &mut App, workspace: &Path) -> Option<gpui_kit::AnyWindowHandle> {
    let canonical = files::canonicalize_workspace_folder(workspace)?;
    for window in cx.windows() {
        // Scanning visits auxiliary windows too; only a DesktopView root can
        // match, so skip the others quietly instead of logging each one.
        let Some(view) = read_desktop_view(cx, window).ok().flatten() else {
            continue;
        };
        if view.read(cx).workspace.as_ref() == Some(&canonical) {
            if window.update(cx, |_, window, _| window.activate_window()).is_err() {
                return None;
            }
            cx.activate(true);
            return Some(window);
        }
    }
    None
}

/// The window's root view is Kit's `Root`, not `DesktopView`; the content
/// view is reachable only through `Root::view()`. Resolving it here keeps
/// delivery on the window `open_or_activate_main_window` selected without
/// relying on focus or retaining an app-wide handle. Both reads fail if the
/// window closed in between, so no stale view is ever updated.
fn desktop_view_for_window(
    cx: &mut App,
    window: gpui_kit::AnyWindowHandle,
    context: &str,
) -> Option<Entity<DesktopView>> {
    match read_desktop_view(cx, window) {
        Ok(Some(view)) => Some(view),
        Ok(None) => {
            vtcode_commons::diagnostics::stderr(format_args!("{context}: window root is not a DesktopView"));
            None
        }
        Err(error) => {
            vtcode_commons::diagnostics::stderr(format_args!("{context} could not read its window: {error}"));
            None
        }
    }
}

/// Quiet read of a window's DesktopView: `Ok(None)` when its root holds a
/// different view, `Err` when the window could not be read (e.g. it closed).
fn read_desktop_view(cx: &mut App, window: gpui_kit::AnyWindowHandle) -> anyhow::Result<Option<Entity<DesktopView>>> {
    window
        .read::<gpui_kit::base::Root, _, _>(cx, |root, cx| root.read(cx).view().clone().downcast::<DesktopView>().ok())
}

pub(in crate::desktop::view) fn show_main_window(cx: &mut App) {
    if let Err(error) = open_or_activate_main_window(cx, None, None) {
        vtcode_commons::diagnostics::stderr(format_args!("failed to open VT Code Desktop window: {error}"));
    }
}
