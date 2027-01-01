//! Route-page width container shared by settings and the thread browser.

use super::*;

/// Width behavior for a route page. `Centered` caps and centers the page (the
/// thread browser); `FullWidth` lets it fill the slot (settings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop::view) enum RoutePageLayout {
    Centered,
    FullWidth,
}

/// Route container. The page shares the canvas fill and meets the slot's edges,
/// so nothing around it looks like a place to press: the X, Escape, and Back
/// close it.
pub(in crate::desktop::view) fn route_page(panel: impl IntoElement, layout: RoutePageLayout) -> impl IntoElement {
    let page = div().id("route-page").test_support().flex_1().min_w_0().h_full().flex();
    match layout {
        RoutePageLayout::Centered => page
            .justify_center()
            .child(div().w_full().h_full().max_w(px(1500.)).child(panel)),
        RoutePageLayout::FullWidth => page.child(div().w_full().h_full().child(panel)),
    }
}
