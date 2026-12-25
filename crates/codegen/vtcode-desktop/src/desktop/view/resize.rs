//! Pane resizing: the splitter handles, their drag state, and the size
//! clamping that keeps every pane inside its bounds.

use super::*;

/// Which divider is being dragged.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeEdge {
    Sidebar,
    SidePane,
}

impl ResizeEdge {
    const fn bounds(self) -> (f32, f32) {
        match self {
            Self::Sidebar => (MIN_PANE_WIDTH, MAX_PANE_WIDTH),
            Self::SidePane => (side_pane_state::SIDE_PANE_MIN_WIDTH, side_pane_state::SIDE_PANE_MAX_WIDTH),
        }
    }
}

/// One keyboard or assistive-technology resize step, in pixels.
const RESIZE_STEP: f32 = 10.;

#[derive(Clone, Copy)]
pub(super) struct PaneResize {
    pub(super) edge: ResizeEdge,
    pub(super) start_pointer: Pixels,
    pub(super) start_size: Pixels,
}

/// The splitter has no drag preview; keeping its entity empty lets the handle
/// provide GPUI's drag lifecycle without covering the panels during resizing.
struct ResizeDragPreview;

impl Render for ResizeDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(0.))
    }
}

impl DesktopView {
    /// The draggable divider between panes.
    pub(super) fn render_resize_handle(&self, edge: ResizeEdge, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, placement, label, focus) = match edge {
            ResizeEdge::Sidebar => (
                "resize-sidebar",
                if self.preferences.navigation_on_right() {
                    HandleEdge::Leading
                } else {
                    HandleEdge::Trailing
                },
                rust_i18n::t!("app.navigation.resize_navigation").to_string(),
                &self.pane_layout.sidebar_resize_focus,
            ),
            ResizeEdge::SidePane => (
                "resize-side-pane",
                HandleEdge::Leading,
                rust_i18n::t!("app.side_pane.resize").to_string(),
                &self.side_pane.resize_focus,
            ),
        };
        let size = self.pane_size(edge);
        let (min, max) = edge.bounds();
        let axis = Axis::Horizontal;
        let handle = resize_handle::<ResizeEdge, ResizeDragPreview>(id, axis);
        handle
            .inside(placement)
            .when(edge == ResizeEdge::Sidebar || self.canvas_framed(), |handle| {
                // The canvas draws this edge (see `root_render::canvas`).
                handle.with_appearance(resize_handle_pill_appearance())
            })
            .on_drag(edge, |_, _, _, cx| cx.new(|_| ResizeDragPreview))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ResizeEdge>, _, cx| {
                let edge = *event.drag(cx);
                if this.pane_layout.resizing.is_some_and(|drag| drag.edge == edge) {
                    let pointer = event.event.position.x;
                    let changed = this.resize_from_drag(edge, pointer);
                    cx.stop_propagation();
                    if changed {
                        cx.notify();
                    }
                }
            }))
            .track_focus(focus)
            .role(gpui_kit::Role::Splitter)
            .aria_label(label)
            .aria_description(rust_i18n::t!("app.navigation.resize_hint").to_string())
            .aria_numeric_value(size as f64)
            .aria_min_numeric_value(min as f64)
            .aria_max_numeric_value(max as f64)
            .aria_numeric_value_step(RESIZE_STEP as f64)
            // Screen readers adjust the exposed value through these actions,
            // never through key events. Each action is one deliberate step,
            // so it persists immediately instead of waiting for a key-up.
            .on_a11y_action(gpui_kit::AccessibleAction::Increment, {
                let this = cx.entity().downgrade();
                move |_, _, cx| {
                    let _ = this
                        .update(cx, |view, cx| {
                            if view.step_pane_size(edge, RESIZE_STEP, true) {
                                cx.notify();
                            }
                        })
                        .ok();
                }
            })
            .on_a11y_action(gpui_kit::AccessibleAction::Decrement, {
                let this = cx.entity().downgrade();
                move |_, _, cx| {
                    let _ = this
                        .update(cx, |view, cx| {
                            if view.step_pane_size(edge, -RESIZE_STEP, true) {
                                cx.notify();
                            }
                        })
                        .ok();
                }
            })
            .on_a11y_action(gpui_kit::AccessibleAction::SetValue, {
                let this = cx.entity().downgrade();
                move |data, _, cx| {
                    let Some(gpui_kit::accesskit::ActionData::NumericValue(value)) = data else {
                        return;
                    };
                    if !value.is_finite() {
                        return;
                    }
                    #[allow(
                        clippy::cast_possible_truncation,
                        reason = "finite a11y value; set_pane_size clamps to pane bounds"
                    )]
                    let value = *value as f32;
                    let _ = this
                        .update(cx, |view, cx| {
                            if view.set_pane_size(edge, value, true) {
                                cx.notify();
                            }
                        })
                        .ok();
                }
            })
            .focus_visible(|style| style.bg(cx.theme().colors.ring.opacity(0.2)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let modifiers = event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
                    return;
                }
                let direction = match key::Named::parse(event.keystroke.key.as_str()) {
                    Some(key::Named::Left) => -1.,
                    Some(key::Named::Right) => 1.,
                    _ => return,
                };
                let step = if modifiers.shift { 50. } else { RESIZE_STEP };
                let delta = direction * step * this.growth_direction(edge);
                if this.step_pane_size(edge, delta, false) {
                    // Key repeat delivers many key-downs per physical press.
                    // Defer the fsync-backed write to the matching key-up;
                    // any other save_preferences call also retires it.
                    this.pane_layout.layout_save_pending = true;
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .on_key_up(cx.listener(|this, _: &KeyUpEvent, _, _| {
                if this.pane_layout.layout_save_pending {
                    this.save_preferences();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    match edge {
                        ResizeEdge::Sidebar => &this.pane_layout.sidebar_resize_focus,
                        ResizeEdge::SidePane => &this.side_pane.resize_focus,
                    }
                    .focus(window, cx);
                    let size = this.pane_size(edge);
                    this.pane_layout.resizing = Some(PaneResize {
                        edge,
                        start_pointer: event.position.x,
                        start_size: px(size),
                    });
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, _: &ResizeEdge, _, cx| {
                if this.pane_layout.resizing.take().is_some() {
                    this.save_preferences();
                    cx.notify();
                }
            }))
    }

    fn pane_size(&self, edge: ResizeEdge) -> f32 {
        match edge {
            ResizeEdge::Sidebar => self.pane_layout.sidebar_docked_width.unwrap_or(self.pane_layout.sidebar_width),
            ResizeEdge::SidePane => self.side_pane.docked_width.unwrap_or(self.side_pane.width),
        }
    }

    /// `1.` when moving the divider right grows the pane, `-1.` when it
    /// shrinks it. The side pane always hangs off the main column's right edge.
    fn growth_direction(&self, edge: ResizeEdge) -> f32 {
        match edge {
            ResizeEdge::Sidebar if !self.preferences.navigation_on_right() => 1.,
            ResizeEdge::Sidebar | ResizeEdge::SidePane => -1.,
        }
    }

    fn resize_pane_to(&mut self, edge: ResizeEdge, size: f32) -> bool {
        if !size.is_finite() {
            return false;
        }
        let (min, max) = edge.bounds();
        let size = size.clamp(min, max);
        let (current, docked) = match edge {
            ResizeEdge::Sidebar => (&mut self.pane_layout.sidebar_width, self.pane_layout.sidebar_docked_width),
            ResizeEdge::SidePane => (&mut self.side_pane.width, self.side_pane.docked_width),
        };
        // The window already shows less than the saved width, so growing moves
        // nothing on screen and would only shrink what a wider window restores.
        if docked.is_some_and(|docked| docked < *current && size >= docked) {
            return false;
        }
        if (*current - size).abs() < f32::EPSILON {
            return false;
        }
        *current = size;
        match edge {
            ResizeEdge::Sidebar => self.pane_layout.sidebar_docked_width = None,
            ResizeEdge::SidePane => self.side_pane.docked_width = None,
        }
        true
    }

    /// Step a pane size by a signed delta, clamped inside
    /// [`Self::resize_pane_to`]. Keyboard steps pass `persist: false` and
    /// defer the fsync to key-up; assistive steps persist immediately.
    pub(super) fn step_pane_size(&mut self, edge: ResizeEdge, delta: f32, persist: bool) -> bool {
        self.set_pane_size(edge, self.pane_size(edge) + delta, persist)
    }

    /// Set a pane size, clamped inside [`Self::resize_pane_to`]; assistive
    /// sets persist immediately for the same reason as assistive steps.
    pub(super) fn set_pane_size(&mut self, edge: ResizeEdge, size: f32, persist: bool) -> bool {
        if !self.resize_pane_to(edge, size) {
            return false;
        }
        if persist {
            self.save_preferences();
        }
        true
    }

    fn resize_from_drag(&mut self, edge: ResizeEdge, pointer_window: Pixels) -> bool {
        let Some(drag) = self.pane_layout.resizing.filter(|drag| drag.edge == edge) else {
            return false;
        };
        let pointer_delta_window = pointer_window - drag.start_pointer;
        let size = drag.start_size + pointer_delta_window * self.growth_direction(edge);
        // Preferences keep pane sizes as f32; convert only at that boundary.
        self.resize_pane_to(edge, size.as_f32())
    }
}
