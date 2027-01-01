//! Shared workspace/project picker body.
//!
//! The sidebar, the welcome surface, and the Zen composer pillar all offer
//! the same choice: open a folder or resume a recent project. One builder owns
//! the rows so their identity, accessibility labels, disabled gate, and click
//! path cannot drift between surfaces. The behavior owner stays `DesktopView`;
//! this module only renders the presentation.

use super::*;
use gpui_kit::component::popover::PopoverState;

/// Which trigger currently owns the workspace picker. Kept in the view so only
/// one popover can be open at a time and so close state is headless-testable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkspacePickerSurface {
    Sidebar,
    /// The "more projects" control under the capped inline project list.
    SidebarProjects,
    Welcome,
    Composer,
}

/// Projects listed inline in the sidebar. The rest stay one click away in the
/// picker, so the thread list below keeps its room.
pub(super) const MAX_INLINE_PROJECT_ROWS: usize = 3;

/// The projects shown inline: the head of `recent`, with the open project
/// taking the last slot when it ranks lower, so the current one never hides.
pub(super) fn inline_projects(recent: &[String], current: Option<&str>) -> Vec<String> {
    let mut inline = recent.iter().take(MAX_INLINE_PROJECT_ROWS).cloned().collect::<Vec<_>>();
    if let Some(hidden) = recent
        .iter()
        .skip(MAX_INLINE_PROJECT_ROWS)
        .find(|path| current == Some(path.as_str()))
        && let Some(last) = inline.last_mut()
    {
        last.clone_from(hidden);
    }
    inline
}

/// Element namespace of the Pinned section's project rows.
pub(super) const PINNED_NAMESPACE: &str = "pinned-workspace";

/// Click behavior for one recent-project row. The owner supplies it because
/// an inline row can mutate its own `DesktopView` listener state directly,
/// while a popover row must reach it through a weak handle — calling `update`
/// from the inline listener would be re-entrant.
pub(super) type WorkspaceRowClick<S> = Rc<dyn Fn(&mut S, PathBuf, &mut Window, &mut Context<S>) + 'static>;

/// Pin toggle for one recent-project row, supplied by the owner for the same
/// reason as [`WorkspaceRowClick`]: inline rows mutate their own `DesktopView`,
/// popover rows go through a weak handle.
pub(super) type WorkspaceRowPin<S> = Rc<dyn Fn(&mut S, String, &mut Window, &mut Context<S>) + 'static>;

/// Recent-project rows shared by the inline sidebar list, the Pinned section,
/// and every picker popover. `namespace` keeps element ids unique per surface
/// while the path remains the stable domain identity.
pub(super) fn recent_workspace_list<S: 'static>(
    click: &WorkspaceRowClick<S>,
    pin: &WorkspaceRowPin<S>,
    is_pinned: &dyn Fn(&str) -> bool,
    namespace: &'static str,
    recent: &[String],
    current: Option<&str>,
    disabled: bool,
    cx: &Context<S>,
) -> AnyElement {
    let colors = cx.theme().colors;
    let mut list = div().w_full().flex().flex_col().gap_1();
    for path in recent {
        let label = workspace_short_name(path).to_string();
        let selected = current == Some(path.as_str());
        let pinned = is_pinned(path);
        let click = click.clone();
        let entry_path = path.clone();
        let pin = pin.clone();
        let pin_path = path.clone();
        let pin_label = label.clone();
        let row_group = format!("row-{}", opaque_path_element_id(namespace, path));
        list = list.child(
            div()
                .group(row_group.clone())
                .w_full()
                .flex()
                .items_center()
                .child(
                    desktop_ghost_button(opaque_path_element_id(namespace, path))
                        .accessibility_label(if selected {
                            rust_i18n::t!(i18n::WORKSPACE_CURRENT_LABEL, workspace = label).to_string()
                        } else {
                            label.clone()
                        })
                        .child(navigation_label(label, IconName::Folder, selected, colors.primary))
                        .toggled(selected)
                        .flex_1()
                        .desktop_disabled(disabled)
                        .when(selected, |button| button.bg(colors.secondary).text_color(colors.foreground))
                        .on_click(cx.listener(move |state, _, window, cx| {
                            click(state, PathBuf::from(entry_path.clone()), window, cx);
                        })),
                )
                .child(RevealedRowAction::new(
                    row_group,
                    desktop_ghost_button(format!("pin-{}", opaque_path_element_id(namespace, path)))
                        .icon(IconName::Pin)
                        // `desktop_selected` paints the pinned state; bare
                        // `toggled` is accessibility metadata only, so the
                        // pin icon looked identical pinned or not.
                        .desktop_selected(pinned, &colors)
                        .desktop_disabled(disabled)
                        .accessibility_label(format!("{} project {pin_label}", if pinned { "Unpin" } else { "Pin" }))
                        .tooltip(format!("{} {pin_label}", if pinned { "Unpin" } else { "Pin" }))
                        .on_click(cx.listener(move |state, _, window, cx| {
                            pin(state, pin_path.clone(), window, cx);
                        })),
                    // Inside the Pinned section the state is already said.
                    pinned && namespace != PINNED_NAMESPACE,
                )),
        );
    }
    list.into_any_element()
}

/// Body of every workspace picker: the folder action plus the tag-filtered
/// recent projects. Rendered inside a `PopoverState` content closure.
fn workspace_picker_body(
    view: &WeakEntity<DesktopView>,
    recent: &[String],
    current: Option<&str>,
    disabled: bool,
    cx: &Context<PopoverState>,
) -> AnyElement {
    let colors = cx.theme().colors;
    // A popover row is not rendered under `DesktopView`: reach the view
    // through the weak handle captured by the content closure.
    let click: WorkspaceRowClick<PopoverState> = Rc::new({
        let view = view.clone();
        move |_, path, window, cx| {
            let _updated = view.update(cx, |view, cx| view.select_workspace_from_ui(path, window, cx));
        }
    });
    let pin: WorkspaceRowPin<PopoverState> = Rc::new({
        let view = view.clone();
        move |_, path, _window, cx| {
            let _updated = view.update(cx, |view, cx| view.toggle_pin_workspace(&path, cx));
        }
    });
    let pinned = view
        .read_with(cx, |view, _| view.preferences.pinned.workspaces.clone())
        .ok()
        .unwrap_or_default();
    let is_pinned = |path: &str| pinned.iter().any(|candidate| candidate.as_str() == path);
    let mut content = div()
        .id("workspace-picker-list")
        .w(px(300.))
        .min_h_0()
        .max_h(px(340.))
        .lock_scroll_axis()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .px_2()
                .py_1()
                .child(eyebrow_label(&rust_i18n::t!(i18n::WORKSPACE_SECTION), &colors)),
        );
    let choose_view = view.clone();
    content = content.child(
        desktop_ghost_button("open-workspace-folder")
            .accessibility_label(rust_i18n::t!("app.workspace.choose_folder").to_string())
            .child(navigation_label(
                rust_i18n::t!("app.workspace.choose_folder").to_string(),
                IconName::Folder,
                false,
                colors.primary,
            ))
            .w_full()
            .desktop_disabled(disabled)
            .on_click(cx.listener(move |_, _, window, cx| {
                let _updated = choose_view.update(cx, |view, cx| view.choose_workspace(window, cx));
            })),
    );
    content = content.child(if recent.is_empty() {
        div()
            .px_2()
            .py_2()
            .text_sm()
            .text_color(colors.muted_foreground)
            .child(rust_i18n::t!("app.workspace.no_recent_workspaces").to_string())
            .into_any_element()
    } else {
        recent_workspace_list(&click, &pin, &is_pinned, "recent-workspace-popover", recent, current, disabled, cx)
    });
    content.test_support().into_any_element()
}

/// One controlled popover wrapping a trigger and the shared picker body.
/// Kit's trigger clicks, Escape, and outside clicks write the view's picker
/// state through `on_open_change`; the workspace actions clear it explicitly
/// before a native dialog or service switch can stack another overlay.
pub(super) fn workspace_picker_popover(
    id: &'static str,
    surface: WorkspacePickerSurface,
    open: bool,
    trigger: Button,
    view: WeakEntity<DesktopView>,
    recent: Vec<String>,
    current: Option<String>,
    disabled: bool,
) -> Popover {
    let open_view = view.clone();
    let body_view = view.clone();
    // The composer pill sits at the window bottom and opens upward; the
    // sidebar header and welcome chip sit high enough to open downward.
    // `BottomLeft` would clamp a 360px surface to the window top and cover
    // those triggers instead.
    let anchor = match surface {
        WorkspacePickerSurface::Composer => Anchor::BottomLeft,
        WorkspacePickerSurface::Sidebar | WorkspacePickerSurface::SidebarProjects | WorkspacePickerSurface::Welcome => {
            Anchor::TopLeft
        }
    };
    Popover::new(id)
        .anchor(anchor)
        .offset(px(8.))
        .open(open)
        .on_open_change(move |is_open, _, cx| {
            let _updated = open_view.update(cx, |view, cx| {
                view.workspace_selection.workspace_picker_popover = if *is_open { Some(surface) } else { None };
                cx.notify();
            });
        })
        .trigger(trigger)
        .content(move |_, _, cx| workspace_picker_body(&body_view, &recent, current.as_deref(), disabled, cx))
}
