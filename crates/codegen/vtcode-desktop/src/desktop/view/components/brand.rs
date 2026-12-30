//! The VT Code mark as window decoration.

use super::*;

/// The VT Code mark as a small seal: the V on accent light that falls from the
/// top corner, in a soft edge. Pointing at it lights it up. Decoration only, so
/// it carries no role and takes no focus.
pub(in crate::desktop::view) fn brand_seal(
    id: &'static str,
    size: f32,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> impl IntoElement + use<> {
    let sheen = |peak: f32| {
        gpui_kit::linear_gradient(
            160.,
            gpui_kit::linear_color_stop(colors.primary.opacity(peak), 0.),
            gpui_kit::linear_color_stop(colors.primary.opacity(0.02), 1.),
        )
    };
    let (rest, lit) = (sheen(0.18), sheen(0.42));
    div()
        .id(id)
        .test_support()
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(themes::soft_edge_color(colors))
        .bg(rest)
        .hover(move |seal| seal.bg(lit))
        .child(brand_mark(format!("{id}-glyph"), (size * 0.54).round(), themes::muted_text(colors)))
}
