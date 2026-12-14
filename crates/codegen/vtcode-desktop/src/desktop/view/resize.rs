//! Pane resizing: the splitter handles, their drag state, and the size
//! clamping that keeps every pane inside its bounds.

use super::*;

/// Which divider is being dragged.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeEdge {
    Sidebar,
    Inspector,
    Terminal,
    TerminalLeft,
    TerminalRight,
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
        let (id, placement, label, size) = match edge {
            ResizeEdge::Sidebar => (
                "resize-sidebar",
                if self.preferences.navigation_on_right() {
                    HandleEdge::Leading
                } else {
                    HandleEdge::Trailing
                },
                rust_i18n::t!("app.navigation.resize_navigation").to_string(),
                self.pane_layout.sidebar_width,
            ),
            ResizeEdge::Inspector => (
                "resize-inspector",
                HandleEdge::Leading,
                rust_i18n::t!("app.navigation.resize_inspector").to_string(),
                self.pane_layout.inspector_width,
            ),
            // a11y-only label, exempt from localization per the design guides.
            ResizeEdge::Terminal => (
                "terminal-resize",
                HandleEdge::Leading,
                "Resize terminal".to_string(),
                self.terminal_panel.terminal_panel_height,
            ),
            ResizeEdge::TerminalLeft => (
                "terminal-resize-left",
                HandleEdge::Trailing,
                "Resize terminal".to_string(),
                self.terminal_panel.terminal_panel_width,
            ),
            ResizeEdge::TerminalRight => (
                "terminal-resize-right",
                HandleEdge::Leading,
                "Resize terminal".to_string(),
                self.terminal_panel.terminal_panel_width,
            ),
        };
        let (min, max) = match edge {
            ResizeEdge::Terminal => (MIN_TERMINAL_PANEL_HEIGHT, MAX_TERMINAL_PANEL_HEIGHT),
            ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => {
                (MIN_TERMINAL_PANEL_WIDTH, MAX_TERMINAL_PANEL_WIDTH)
            }
            ResizeEdge::Sidebar | ResizeEdge::Inspector => (MIN_PANE_WIDTH, MAX_PANE_WIDTH),
        };
        let focus = match edge {
            ResizeEdge::Sidebar => &self.pane_layout.sidebar_resize_focus,
            ResizeEdge::Inspector => &self.inspector.inspector_resize_focus,
            ResizeEdge::Terminal | ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => {
                &self.terminal_panel.terminal_resize_focus
            }
        };
        let axis = match edge {
            ResizeEdge::Terminal => Axis::Vertical,
            ResizeEdge::Sidebar | ResizeEdge::Inspector | ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => {
                Axis::Horizontal
            }
        };
        let handle = resize_handle::<ResizeEdge, ResizeDragPreview>(id, axis);
        // The inspector is a separated card, not a docked pane: its edge
        // paints no resting hairline (see inspector_resize_appearance).
        let handle = if edge == ResizeEdge::Inspector {
            handle.with_appearance(inspector_resize_appearance())
        } else {
            handle
        };
        handle
            .inside(placement)
            .on_drag(edge, |_, _, _, cx| cx.new(|_| ResizeDragPreview))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ResizeEdge>, _, cx| {
                let edge = *event.drag(cx);
                if this.pane_layout.resizing.is_some_and(|drag| drag.edge == edge) {
                    let pointer = match edge {
                        ResizeEdge::Terminal => event.event.position.y,
                        ResizeEdge::Sidebar
                        | ResizeEdge::Inspector
                        | ResizeEdge::TerminalLeft
                        | ResizeEdge::TerminalRight => event.event.position.x,
                    };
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
            // The shared hint names arrow keys; terminal needs its own translations.
            .when(edge != ResizeEdge::Terminal, |handle| {
                handle.aria_description(rust_i18n::t!("app.navigation.resize_hint").to_string())
            })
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
                let vertical = edge == ResizeEdge::Terminal;
                let direction = match (vertical, key::Named::parse(event.keystroke.key.as_str())) {
                    (false, Some(key::Named::Left)) => -1.,
                    (false, Some(key::Named::Right)) => 1.,
                    (true, Some(key::Named::Up)) => 1.,
                    (true, Some(key::Named::Down)) => -1.,
                    _ => return,
                };
                let step = if modifiers.shift { 50. } else { RESIZE_STEP };
                let delta = match edge {
                    ResizeEdge::Sidebar if this.preferences.navigation_on_right() => -direction * step,
                    ResizeEdge::Sidebar | ResizeEdge::Terminal | ResizeEdge::TerminalLeft => direction * step,
                    ResizeEdge::Inspector | ResizeEdge::TerminalRight => -direction * step,
                };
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
                        ResizeEdge::Sidebar => this.pane_layout.sidebar_resize_focus.focus(window, cx),
                        ResizeEdge::Inspector => this.inspector.inspector_resize_focus.focus(window, cx),
                        ResizeEdge::Terminal | ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => {
                            this.terminal_panel.terminal_resize_focus.focus(window, cx);
                        }
                    }
                    let (pointer, size) = match edge {
                        ResizeEdge::Terminal => (event.position.y, this.terminal_panel.terminal_panel_height),
                        ResizeEdge::Sidebar => (event.position.x, this.pane_layout.sidebar_width),
                        ResizeEdge::Inspector => (event.position.x, this.pane_layout.inspector_width),
                        ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => {
                            (event.position.x, this.terminal_panel.terminal_panel_width)
                        }
                    };
                    this.pane_layout.resizing = Some(PaneResize { edge, start_pointer: pointer, start_size: px(size) });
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

    fn resize_pane_to(&mut self, edge: ResizeEdge, size: f32) -> bool {
        if !size.is_finite() {
            return false;
        }
        let size = match edge {
            ResizeEdge::Terminal => size.clamp(MIN_TERMINAL_PANEL_HEIGHT, MAX_TERMINAL_PANEL_HEIGHT),
            ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => {
                size.clamp(MIN_TERMINAL_PANEL_WIDTH, MAX_TERMINAL_PANEL_WIDTH)
            }
            ResizeEdge::Sidebar | ResizeEdge::Inspector => size.clamp(MIN_PANE_WIDTH, MAX_PANE_WIDTH),
        };
        let current = match edge {
            ResizeEdge::Sidebar => &mut self.pane_layout.sidebar_width,
            ResizeEdge::Inspector => &mut self.pane_layout.inspector_width,
            ResizeEdge::Terminal => &mut self.terminal_panel.terminal_panel_height,
            ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => &mut self.terminal_panel.terminal_panel_width,
        };
        if (*current - size).abs() < f32::EPSILON {
            return false;
        }
        *current = size;
        true
    }

    /// Step a pane size by a signed delta, clamped inside
    /// [`Self::resize_pane_to`]. Keyboard steps pass `persist: false` and
    /// defer the fsync to key-up; assistive steps persist immediately.
    pub(super) fn step_pane_size(&mut self, edge: ResizeEdge, delta: f32, persist: bool) -> bool {
        let current = match edge {
            ResizeEdge::Sidebar => self.pane_layout.sidebar_width,
            ResizeEdge::Inspector => self.pane_layout.inspector_width,
            ResizeEdge::Terminal => self.terminal_panel.terminal_panel_height,
            ResizeEdge::TerminalLeft | ResizeEdge::TerminalRight => self.terminal_panel.terminal_panel_width,
        };
        self.set_pane_size(edge, current + delta, persist)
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
        let size = match edge {
            ResizeEdge::Sidebar if self.preferences.navigation_on_right() => drag.start_size - pointer_delta_window,
            ResizeEdge::Sidebar | ResizeEdge::TerminalLeft => drag.start_size + pointer_delta_window,
            ResizeEdge::Inspector | ResizeEdge::Terminal | ResizeEdge::TerminalRight => {
                drag.start_size - pointer_delta_window
            }
        };
        // Preferences keep pane sizes as f32; convert only at that boundary.
        self.resize_pane_to(edge, size.as_f32())
    }
}
