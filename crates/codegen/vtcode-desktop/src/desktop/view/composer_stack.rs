//! The rows stacked on the composer: the goal and the queued prompts. They share
//! one frame, one first line, and one place for their actions, on the right.

use super::*;

/// Height of a row's first line, shared by its text and its buttons.
pub(super) const STACK_LINE: gpui_kit::Rems = gpui_kit::rems(1.5);

/// The surface of one row, announced as `summary`.
pub(super) fn stack_frame(
    id: &'static str,
    summary: String,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> impl ParentElement + Styled + IntoElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(summary)
        .w_full()
        .rounded_md()
        .border_1()
        .border_color(themes::hairline(colors.popover, colors.foreground))
        .bg(colors.popover)
        .px_3()
        .py_2()
}

/// Holds one element on a row's first line.
pub(super) fn stack_lane() -> gpui_kit::Div {
    div().flex_none().h(STACK_LINE).flex().items_center()
}

/// What the row is about, before its muted detail.
pub(super) fn stack_label(
    id: &'static str,
    label: String,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    stack_lane()
        .id(id)
        .test_support()
        .whitespace_nowrap()
        .text_sm()
        .text_color(colors.foreground)
        .child(label)
        .into_any_element()
}
