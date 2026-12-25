//! Shared Workspace shell and thread-section builders.

use super::*;

/// Shared shell geometry for Workspace surfaces. Radius, width, and flex
/// direction stay with the caller: sidebar, browser, and conversation card
/// keep their own tiers while sharing one inset, spine, and fill contract.
pub(in crate::desktop::view) fn workspace_surface(
    id: &'static str,
    background: gpui_kit::Hsla,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .h_full()
        .w_full()
        .min_w_0()
        .min_h_0()
        .flex()
        .gap_3()
        .p_4()
        .bg(background)
}

/// One section header for virtualized thread lists. Shared by the sidebar's
/// Pinned/Project/All sections and the browser's workspace groups so both
/// surfaces keep the same label spine, height, and count lane.
pub(in crate::desktop::view) fn thread_section_header(
    id: gpui_kit::ElementId,
    label: impl Into<gpui_kit::SharedString>,
    count: usize,
    height: Pixels,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    let label = label.into();
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Group)
        .aria_label(label.clone())
        .h(height)
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .child(eyebrow_label(label, colors))
        .child(div().text_xs().text_color(colors.muted_foreground).child(count.to_string()))
        .into_any_element()
}

/// Static sidebar section header. Projects and Recent threads share one
/// silhouette and label tier; the trailing lane owns the tag filter or the
/// per-section sliders menu without moving the section's leading edge.
pub(in crate::desktop::view) fn sidebar_section_header(
    id: &'static str,
    label: impl Into<gpui_kit::SharedString>,
    trailing: Option<AnyElement>,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    let label = label.into();
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Group)
        .aria_label(label.clone())
        .w_full()
        .min_h_7()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(eyebrow_label(label, colors))
        .when_some(trailing, |header, trailing| header.child(trailing))
        .into_any_element()
}

/// A row's secondary button that stays out of sight until the row is hovered
/// or the button takes keyboard focus. It always keeps its space, so nothing in
/// the row moves. `shown` keeps it visible when it carries state, such as a pin.
#[derive(IntoElement)]
pub(in crate::desktop::view) struct RevealedRowAction {
    id: gpui_kit::SharedString,
    group: gpui_kit::SharedString,
    button: Button,
    shown: bool,
}

impl RevealedRowAction {
    /// `group` names the hover group set on the row itself.
    pub(in crate::desktop::view) fn new(group: impl Into<gpui_kit::SharedString>, button: Button, shown: bool) -> Self {
        let group = group.into();
        Self {
            id: format!("{group}-action").into(),
            group,
            button,
            shown,
        }
    }
}

impl RenderOnce for RevealedRowAction {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window.use_keyed_state(self.id, cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let shown = self.shown || focus.is_focused(window);
        div()
            .flex_shrink_0()
            .when(!shown, |lane| lane.opacity(0.).group_hover(self.group, |lane| lane.opacity(1.)))
            .child(self.button.track_focus(&focus))
    }
}
