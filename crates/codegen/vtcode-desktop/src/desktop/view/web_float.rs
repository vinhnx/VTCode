//! The browser page as a small window over the conversation, and the marks that
//! show the agent at work.
//!
//! There is one page. Where it shows is worked out on every render: in the side
//! pane when that shows the Browser tab, else here, else nowhere.

use std::cell::Cell;

use super::web_control::{AgentPointer, CURSOR_TRAVEL};
use super::*;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::{Div, relative};

/// Size the page is laid out for while it is small. The agent sees this size
/// too, so a small window does not turn sites into their phone version.
const SMALL_LAYOUT: (f64, f64) = (1280., 800.);
const ASPECT: f32 = 1.6;
const MAX_WIDTH: f32 = 360.;
const MIN_WIDTH: f32 = 240.;
/// Most of the conversation's width that it may cover.
const WIDTH_SHARE: f32 = 0.45;
const MARGIN: f32 = 16.;
const CURSOR_SIZE: f32 = 20.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FloatCorner {
    #[default]
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

impl FloatCorner {
    const ALL: [Self; 4] = [Self::TopRight, Self::TopLeft, Self::BottomRight, Self::BottomLeft];

    /// Persisted in preferences.
    const fn id(self) -> &'static str {
        match self {
            Self::TopRight => "top-right",
            Self::TopLeft => "top-left",
            Self::BottomRight => "bottom-right",
            Self::BottomLeft => "bottom-left",
        }
    }

    pub(super) fn from_saved(id: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|corner| Some(corner.id()) == id).unwrap_or_default()
    }

    fn label(self) -> String {
        match self {
            Self::TopRight => rust_i18n::t!("app.web_pane.top_right"),
            Self::TopLeft => rust_i18n::t!("app.web_pane.top_left"),
            Self::BottomRight => rust_i18n::t!("app.web_pane.bottom_right"),
            Self::BottomLeft => rust_i18n::t!("app.web_pane.bottom_left"),
        }
        .to_string()
    }

    /// The corner nearest to a position, given as shares of width and height.
    fn nearest(x: f32, y: f32) -> Self {
        match (x < 0.5, y < 0.5) {
            (false, true) => Self::TopRight,
            (true, true) => Self::TopLeft,
            (false, false) => Self::BottomRight,
            (true, false) => Self::BottomLeft,
        }
    }

    const fn is_top(self) -> bool {
        matches!(self, Self::TopRight | Self::TopLeft)
    }

    const fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }
}

/// Measured while drawing, for the next frame.
#[derive(Default)]
pub(super) struct FloatBounds {
    layer_bottom: Cell<Pixels>,
    composer_top: Cell<Option<Pixels>>,
}

/// Dragging the header. The window itself jumps from corner to corner.
#[derive(Clone, Copy)]
struct FloatDrag;

struct FloatDragPreview;

impl Render for FloatDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(0.))
    }
}

impl DesktopView {
    /// Whether the small window is on screen. It stays above every route while
    /// the agent has the page, so the page and Stop are always in reach.
    pub(super) fn web_float_visible(&self) -> bool {
        !self.side_pane_shows(&SidePaneTab::Browser)
            && (self.agent_has_page() || (self.web_pane.small && self.current_route() == Route::Workspace))
    }

    /// Show the page full size in the side pane, because the user asked.
    pub(super) fn expand_web_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.web_pane.kept_small_in = None;
        self.open_side_pane_tab(SidePaneTab::Browser, window, cx);
    }

    /// Show the page full size because the agent asked. It must not cover the
    /// conversation, take the keyboard, or undo what the user chose.
    pub(super) fn expand_web_page_for_agent(&mut self, window: &Window, cx: &mut Context<Self>) {
        let kept_small =
            self.web_pane.kept_small_in.is_some() && self.web_pane.kept_small_in == self.turn_lifecycle.active_turn_id;
        let fits = matches!(
            self.side_pane
                .placement(true, self.main_column_width(window), compact_viewport(window)),
            SidePanePlacement::Beside(_)
        );
        if kept_small
            || !fits
            || self.pane_layout.zen_mode
            || self.modal_open()
            || self.current_route() != Route::Workspace
            || self.side_pane_contains_focus(window, cx)
        {
            return;
        }
        self.side_pane.reveal();
        self.side_pane.select(SidePaneTab::Browser);
        self.save_preferences();
        cx.notify();
    }

    /// Make the page small and give the side pane back.
    pub(super) fn minimize_web_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.web_pane.small = true;
        self.web_pane.kept_small_in = self.turn_lifecycle.active_turn_id.clone();
        let _was_open = self.side_pane.close(&SidePaneTab::Browser);
        if self.side_pane.tabs.is_empty() {
            self.side_pane.hide();
        }
        self.focus_composer(window, cx);
        self.save_preferences();
        cx.notify();
    }

    /// Close the page for good, and with it the agent's control.
    fn close_web_float(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _was_open = self.side_pane.close(&SidePaneTab::Browser);
        self.take_web_page_back();
        self.web_pane.close();
        self.focus_composer(window, cx);
        self.save_preferences();
        cx.notify();
    }

    /// Stop the agent. Control ends now, not when the service hears of it.
    pub(super) fn stop_web_agent(&mut self, cx: &mut Context<Self>) {
        self.end_web_control();
        self.cancel_turn(cx);
        cx.notify();
    }

    fn set_float_corner(&mut self, corner: FloatCorner, cx: &mut Context<Self>) {
        if self.web_pane.corner != corner {
            self.web_pane.corner = corner;
            self.preferences.browser_corner = Some(corner.id().to_owned());
            self.save_preferences();
            cx.notify();
        }
    }

    fn float_width(&self, window: &Window) -> f32 {
        let room = self.conversation_width(window);
        (room * WIDTH_SHARE).clamp(MIN_WIDTH, MAX_WIDTH).min(room - 2. * MARGIN)
    }

    /// Marks where the composer starts, so the small window stays above it and
    /// above the approval cards it holds.
    pub(super) fn render_composer_mark(&self, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        div()
            .flex_shrink_0()
            .h_0()
            .w_full()
            .on_prepaint(move |bounds, _, cx| {
                let _updated =
                    view.update(cx, |view, _| view.web_pane.float_bounds.composer_top.set(Some(bounds.origin.y)));
            })
            .into_any_element()
    }

    /// The layer over the main column that holds the small window.
    pub(super) fn render_web_float(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.web_float_visible() {
            return None;
        }
        self.close_page_of_other_store();
        if !self.web_float_visible() {
            return None;
        }
        let corner = self.web_pane.corner;
        let top = if self.pane_layout.zen_mode {
            2. * MARGIN + TOOLBAR_HEIGHT
        } else {
            MARGIN + TOOLBAR_HEIGHT
        };
        let bounds = &self.web_pane.float_bounds;
        let covered = bounds
            .composer_top
            .get()
            .filter(|_| self.current_route() == Route::Workspace)
            .map_or(0., |composer| (bounds.layer_bottom.get() - composer).as_f32().max(0.));
        let view = cx.entity().downgrade();
        let float = div()
            .id("web-float")
            .test_support()
            .absolute()
            .map(|float| {
                if corner.is_top() {
                    float.top(px(top))
                } else {
                    float.bottom(px(covered + MARGIN))
                }
            })
            .map(|float| {
                if corner.is_left() {
                    float.left(px(MARGIN))
                } else {
                    float.right(px(MARGIN))
                }
            })
            .child(self.render_web_float_card(self.float_width(window), cx));
        Some(
            div()
                .id("web-float-layer")
                .absolute()
                .inset_0()
                .on_drag_move(cx.listener(|view, event: &DragMoveEvent<FloatDrag>, _, cx| {
                    let at = event.event.position - event.bounds.origin;
                    let size = event.bounds.size;
                    view.set_float_corner(FloatCorner::nearest(at.x / size.width, at.y / size.height), cx);
                }))
                .on_prepaint(move |bounds, _, cx| {
                    let _updated =
                        view.update(cx, |view, _| view.web_pane.float_bounds.layer_bottom.set(bounds.bottom()));
                })
                .child(float)
                .into_any_element(),
        )
    }

    fn render_web_float_card(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        div()
            .id("web-float-card")
            .role(gpui_kit::Role::Region)
            .aria_label(rust_i18n::t!("app.web_pane.small_view").to_string())
            .occlude()
            .w(px(width))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(themes::soft_edge_color(&colors))
            .bg(colors.popover)
            .shadow_md()
            .child(self.render_web_float_header(cx))
            .child(self.render_web_float_page(width, cx))
            .children(self.render_agent_strip("web-float-stop", cx))
            .into_any_element()
    }

    fn render_web_float_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let url = self.web_pane.status.url.as_ref().or(self.web_pane.requested.as_ref());
        let site = url.map_or_else(|| rust_i18n::t!("app.web_pane.tab").to_string(), |url| url.origin().to_string());
        let button = |id: &'static str, icon: IconName, label: String| {
            desktop_ghost_button(id)
                .icon(icon)
                .xsmall()
                .accessibility_label(label.clone())
                .tooltip(label)
        };
        let corner = self.web_pane.corner;
        let view = cx.entity().downgrade();
        div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .child(
                div()
                    .id("web-float-handle")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .truncate()
                    .text_xs()
                    .text_color(themes::muted_text(&cx.theme().colors))
                    .cursor(CursorStyle::OpenHand)
                    .on_drag(FloatDrag, |_, _, _, cx| cx.new(|_| FloatDragPreview))
                    .child(site),
            )
            .child(
                button("web-float-move", IconName::Ellipsis, rust_i18n::t!("app.web_pane.position").to_string())
                    .dropdown_menu(move |menu, _, _| {
                        FloatCorner::ALL.into_iter().fold(menu, |menu, choice| {
                            let view = view.clone();
                            menu.item(PopupMenuItem::new(choice.label()).checked(choice == corner).on_click(
                                move |_, _, cx| {
                                    let _updated = view.update(cx, |view, cx| view.set_float_corner(choice, cx));
                                },
                            ))
                        })
                    })
                    .anchor(Anchor::TopRight),
            )
            .child(
                button("web-float-expand", IconName::Maximize2, rust_i18n::t!("app.web_pane.expand").to_string())
                    .on_click(cx.listener(|view, _, window, cx| view.expand_web_page(window, cx))),
            )
            .child(
                button("web-float-close", IconName::X, rust_i18n::t!("app.web_pane.close_page").to_string())
                    .on_click(cx.listener(|view, _, window, cx| view.close_web_float(window, cx))),
            )
            .into_any_element()
    }

    fn render_web_float_page(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.web_pane.live.as_ref().filter(|_| self.web_pane.status.url.is_some());
        if let Some(live) = shown {
            live.page.set_layout(Some(SMALL_LAYOUT));
        }
        let message = shown.is_none().then(|| match self.web_pane.notice {
            Some(notice) => notice.message(),
            None => rust_i18n::t!("app.web_pane.loading").to_string(),
        });
        div()
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(width / ASPECT))
            .bg(cx.theme().colors.muted)
            .children(shown.map(|live| live.native.clone()))
            .children(message.map(|message| {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .text_sm()
                    .text_color(themes::muted_text(&cx.theme().colors))
                    .child(message)
            }))
            .children(self.render_agent_cursor(cx))
            // Watching is safe: a click on a page this small could press
            // anything, so it only makes the page large. The header button does
            // the same for the keyboard.
            .child(
                div()
                    .id("web-float-cover")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor_pointer()
                    .on_click(cx.listener(|view, _, window, cx| view.expand_web_page(window, cx))),
            )
            .into_any_element()
    }

    /// Says that the agent has the page, with the way to take it back.
    pub(super) fn render_agent_strip(&self, stop: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.agent_has_page().then(|| {
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .child(Icon::new(IconName::MousePointer2).small().text_color(cx.theme().colors.primary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(rust_i18n::t!("app.web_pane.agent_has_page").to_string()),
                )
                .child(
                    desktop_secondary_button(stop)
                        .label(rust_i18n::t!("app.web_pane.stop_agent").to_string())
                        .xsmall()
                        .on_click(cx.listener(|view, _, _, cx| view.stop_web_agent(cx))),
                )
                .into_any_element()
        })
    }

    /// The agent's pointer, drawn over the page at the place that input goes
    /// to. It lets the mouse through and is not in screenshots.
    pub(super) fn render_agent_cursor(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let control = self.web_pane.control.as_ref().filter(|control| control.is_active())?;
        let pointer = control.pointer?;
        let (width, height) = self.web_pane.live.as_ref()?.page.size();
        let share = move |AgentPointer { at, from, .. }: AgentPointer, progress: f32| {
            let along = |from: f64, to: f64| from + (to - from) * f64::from(progress);
            #[expect(clippy::cast_possible_truncation, reason = "a share of the page")]
            let share = ((along(from.x, at.x) / width) as f32, (along(from.y, at.y) / height) as f32);
            share
        };
        let colors = cx.theme().colors;
        let place = move |cursor: Div, progress: f32| {
            let (x, y) = share(pointer, progress);
            cursor.left(relative(x)).top(relative(y))
        };
        let icon = |color| Icon::new(IconName::MousePointer2).size(px(CURSOR_SIZE)).text_color(color);
        let cursor = div()
            .absolute()
            .child(div().absolute().top(px(1.)).left(px(1.)).child(icon(colors.background)))
            .child(div().absolute().child(icon(colors.primary)));
        let ring = (pointer.clicks > 0 && !cx.reduce_motion()).then(|| {
            place(div().absolute(), 1.).child(
                div()
                    .absolute()
                    .rounded_full()
                    .border_2()
                    .border_color(colors.primary)
                    .with_animation(
                        ("agent-click", pointer.clicks),
                        Animation::new(2 * CURSOR_TRAVEL),
                        |ring, spread| {
                            let size = CURSOR_SIZE * (0.5 + spread);
                            ring.size(px(size))
                                .top(px(-size / 2.))
                                .left(px(-size / 2.))
                                .opacity(1. - spread)
                        },
                    ),
            )
        });
        let cursor = if cx.reduce_motion() {
            place(cursor, 1.).into_any_element()
        } else {
            cursor
                .with_animation(("agent-cursor", pointer.moves), Animation::new(CURSOR_TRAVEL), place)
                .into_any_element()
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .children(ring)
                .child(cursor)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_belongs_to_the_nearest_corner() {
        for (x, y, corner) in [
            (0.9, 0.1, FloatCorner::TopRight),
            (0.2, 0.4, FloatCorner::TopLeft),
            (0.6, 0.9, FloatCorner::BottomRight),
            (0.4, 0.6, FloatCorner::BottomLeft),
            // Outside the window the nearest corner still counts.
            (-3., 7., FloatCorner::BottomLeft),
        ] {
            assert_eq!(FloatCorner::nearest(x, y), corner, "{x} {y}");
        }
    }

    #[test]
    fn a_saved_corner_comes_back_and_an_unknown_one_is_the_default() {
        for corner in FloatCorner::ALL {
            assert_eq!(FloatCorner::from_saved(Some(corner.id())), corner);
        }
        assert_eq!(FloatCorner::from_saved(Some("middle")), FloatCorner::TopRight);
        assert_eq!(FloatCorner::from_saved(None), FloatCorner::TopRight);
    }
}
