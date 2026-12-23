//! Pointer selection and wheel scrolling over the grid.

use super::*;
use rio_vt::{crosswords::pos::Side, selection::SelectionType};

impl DesktopView {
    fn terminal_cell_at(&self, pointer_in_window: gpui_kit::Point<Pixels>) -> Option<(usize, usize)> {
        let grid = self.terminal_pane.grid.get()?;
        let size = self.terminal_pane.tab.as_ref()?.grid_size();
        terminal_cell_for_point(
            pointer_in_window,
            grid.bounds.origin,
            grid.row_height,
            grid.char_width,
            usize::from(size.rows),
            usize::from(size.cols),
        )
    }

    pub(super) fn handle_terminal_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal_pane.focus.focus(window, cx);
        let (Some(cell), Some(tab)) = (self.terminal_cell_at(event.position), self.terminal_pane.tab.as_mut()) else {
            return;
        };
        cx.notify();
        if event.modifiers.shift && event.click_count == 1 && tab.extend_selection(cell.0, cell.1) {
            self.terminal_pane.drag = Some(cell);
            return;
        }
        // A second or third click selects a word or line and starts no drag.
        let (kind, dragging) = match event.click_count {
            2 => (SelectionType::Semantic, false),
            3.. => (SelectionType::Lines, false),
            _ => (SelectionType::Simple, true),
        };
        // A plain click leaves an empty selection: nothing is highlighted, and
        // a later Shift-click extends from here.
        tab.start_selection(cell.0, cell.1, Side::Left, kind);
        self.terminal_pane.drag = dragging.then_some(cell);
    }

    pub(super) fn handle_terminal_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.terminal_pane.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // Released outside the grid, where no mouse-up arrives.
            self.terminal_pane.drag = None;
            return;
        }
        if let (Some(cell), Some(tab)) = (self.terminal_cell_at(event.position), self.terminal_pane.tab.as_mut())
            && cell != last
            && tab.extend_selection(cell.0, cell.1)
        {
            self.terminal_pane.drag = Some(cell);
            cx.notify();
        }
    }

    pub(super) fn handle_terminal_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.terminal_pane.drag = None;
    }

    pub(super) fn handle_terminal_scroll(
        &mut self,
        event: &gpui_kit::ScrollEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(grid) = self.terminal_pane.grid.get() else {
            return;
        };
        let (lines, remainder) = wheel_line_delta(&event.delta, grid.row_height, self.terminal_pane.wheel_remainder);
        self.terminal_pane.wheel_remainder = remainder;
        cx.stop_propagation();
        let Some(tab) = self.terminal_pane.tab.as_mut().filter(|_| lines != 0) else {
            return;
        };
        // One event never moves more than a screen; Rio clamps the rest.
        let rows = i32::from(tab.grid_size().rows.max(1));
        let lines = lines.clamp(-rows, rows);
        if tab.in_alternate_screen() {
            // Full-screen programs own the view and expect arrow keys.
            let step = cursor_bytes(tab.app_cursor(), if lines > 0 { b'A' } else { b'B' });
            let _sent = tab.input(step.repeat(lines.unsigned_abs() as usize));
        } else {
            tab.scroll_to(Scroll::Delta(lines));
            cx.notify();
        }
    }
}
