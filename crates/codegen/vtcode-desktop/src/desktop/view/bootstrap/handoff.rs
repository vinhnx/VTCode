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
/// the link identifies the sending CLI session's workspace; the tab content
/// is app-global guidance, so any live window may receive it (the workspace
/// is retained in the link for future workspace-scoped routing).
pub(in crate::desktop::view) fn dispatch_settings_links(
    cx: &mut App,
    links: Vec<protocol::handoff_url::DesktopSettingsLink>,
) {
    if links.is_empty() {
        return;
    }
    let window = match open_or_activate_main_window(cx, None, None) {
        Ok(window) => window,
        Err(error) => {
            vtcode_commons::diagnostics::stderr(format_args!("settings link delivery missed its window: {error}"));
            return;
        }
    };
    let Some(view) = desktop_view_for_window(cx, window, "settings link delivery") else {
        return;
    };
    if window
        .update(cx, |_, window, cx| {
            view.update(cx, |view, cx| {
                for link in links {
                    let Some(tab) = settings::SettingsTab::from_name(&link.tab) else {
                        vtcode_commons::diagnostics::stderr(format_args!("unknown settings tab: {}", link.tab));
                        continue;
                    };
                    if !view.open_deeplink(deeplinks::DeepLink::SettingsTab(tab), window, cx) {
                        vtcode_commons::diagnostics::stderr(format_args!(
                            "settings link could not open tab: {}",
                            link.tab
                        ));
                    }
                }
            });
        })
        .is_err()
    {
        vtcode_commons::diagnostics::stderr(format_args!("settings link delivery missed its window"));
    }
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
    match window
        .read::<gpui_kit::base::Root, _, _>(cx, |root, cx| root.read(cx).view().clone().downcast::<DesktopView>().ok())
    {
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

pub(in crate::desktop::view) fn show_main_window(cx: &mut App) {
    if let Err(error) = open_or_activate_main_window(cx, None, None) {
        vtcode_commons::diagnostics::stderr(format_args!("failed to open VT Code Desktop window: {error}"));
    }
}
