//! Route-page width container shared by settings, browser, and review.

use super::*;

/// Width behavior for a route page. `Centered` caps and centers the panel
/// (browser and review); `FullWidth` lets it fill the slot (settings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop::view) enum RoutePageLayout {
    Centered,
    FullWidth,
}

/// Route container shared by the settings, browser, and review pages. The
/// panel keeps the canvas gap on all four sides in every window mode, and that
/// gap is the pointer-dismiss area.
pub(in crate::desktop::view) fn route_page_with_layout(
    panel: impl IntoElement,
    layout: RoutePageLayout,
) -> impl IntoElement {
    let page = div().flex_1().min_w_0().h_full().p(themes::layout::canvas::GAP).flex();
    match layout {
        RoutePageLayout::Centered => page
            .justify_center()
            .child(div().w_full().h_full().max_w(px(1500.)).child(panel)),
        RoutePageLayout::FullWidth => page.child(div().w_full().h_full().child(panel)),
    }
}
