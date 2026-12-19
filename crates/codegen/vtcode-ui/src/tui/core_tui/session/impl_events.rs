use super::transcript_links::TranscriptLinkClickAction;
use super::*;
use std::time::Instant;

impl Session {
    fn input_area_contains(&self, column: u16, row: u16) -> bool {
        self.input_area().is_some_and(|area| {
            row >= area.y
                && row < area.y.saturating_add(area.height)
                && column >= area.x
                && column < area.x.saturating_add(area.width)
        })
    }

    fn handle_modal_list_result(
        &mut self,
        result: modal::ModalListKeyResult,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<&(dyn Fn(&InlineEvent) + Send + Sync + 'static)>,
    ) -> bool {
        match result {
            modal::ModalListKeyResult::NotHandled => false,
            modal::ModalListKeyResult::HandledNoRedraw => true,
            modal::ModalListKeyResult::Redraw => {
                self.mark_dirty();
                true
            }
            modal::ModalListKeyResult::Emit(event) => {
                self.mark_dirty();
                self.emit_inline_event(&event, events, callback);
                true
            }
            modal::ModalListKeyResult::Submit(event) | modal::ModalListKeyResult::Cancel(event) => {
                self.close_overlay();
                self.mark_dirty();
                self.emit_inline_event(&event, events, callback);
                true
            }
        }
    }

    fn handle_link_click_action(
        &mut self,
        action: TranscriptLinkClickAction,
        clear_drag_target: bool,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<&(dyn Fn(&InlineEvent) + Send + Sync + 'static)>,
    ) -> bool {
        match action {
            TranscriptLinkClickAction::Open(outbound) => {
                if clear_drag_target {
                    self.mouse_drag_target = MouseDragTarget::None;
                }
                self.mark_dirty();
                self.emit_inline_event(&outbound, events, callback);
                self.mouse_selection.clear_click_history();
                true
            }
            TranscriptLinkClickAction::Consume => {
                if clear_drag_target {
                    self.mouse_drag_target = MouseDragTarget::None;
                }
                self.mouse_selection.clear_click_history();
                true
            }
            TranscriptLinkClickAction::Ignore => false,
        }
    }

    fn modal_visible_index_at(&self, row: u16) -> Option<usize> {
        let area = self.modal_list_area()?;
        let styles = render::modal_render_styles(self);
        if let Some(wizard) = self.wizard_overlay() {
            let step = wizard.steps.get(wizard.current_step)?;
            // Render passes the inline custom-note editor, which appends one row
            // to its item; the shared helper measures the same heights.
            let inline_editor = modal::inline_editor_for_step(step);
            return modal::visible_index_at_row(
                &step.list,
                None,
                inline_editor.as_ref(),
                &styles,
                area,
                row,
                wizard.numbered_shortcuts(),
                false,
            );
        }

        let modal = self.modal_state()?;
        let list = modal.list.as_ref()?;
        // Plain modals never render an inline editor (render passes `None`).
        modal::visible_index_at_row(
            list,
            modal.footer_hint.as_deref(),
            None,
            &styles,
            area,
            row,
            modal.search.is_none(),
            modal.status.is_some(),
        )
    }

    fn mouse_in_modal_area(&self, column: u16, row: u16) -> bool {
        self.modal_list_area().is_some_and(|area| {
            row >= area.y
                && row < area.y.saturating_add(area.height)
                && column >= area.x
                && column < area.x.saturating_add(area.width)
        })
    }

    fn modal_text_area_contains(&self, column: u16, row: u16) -> bool {
        self.modal_text_areas().iter().any(|area| {
            row >= area.y
                && row < area.y.saturating_add(area.height)
                && column >= area.x
                && column < area.x.saturating_add(area.width)
        })
    }

    fn handle_active_overlay_click(
        &mut self,
        mouse_event: MouseEvent,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<&(dyn Fn(&InlineEvent) + Send + Sync + 'static)>,
    ) -> bool {
        if !self.mouse_in_modal_area(mouse_event.column, mouse_event.row) {
            return false;
        }

        let Some(visible_index) = self.modal_visible_index_at(mouse_event.row) else {
            return true;
        };

        if let Some(wizard) = self.wizard_overlay_mut() {
            let result = wizard.handle_mouse_click(visible_index);
            return self.handle_modal_list_result(result, events, callback);
        }

        if let Some(modal) = self.modal_state_mut() {
            let result = modal.handle_list_mouse_click(visible_index);
            return self.handle_modal_list_result(result, events, callback);
        }

        true
    }

    fn handle_active_overlay_scroll(
        &mut self,
        mouse_event: MouseEvent,
        down: bool,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<&(dyn Fn(&InlineEvent) + Send + Sync + 'static)>,
    ) -> bool {
        if !self.has_active_overlay() {
            return false;
        }

        if !self.mouse_in_modal_area(mouse_event.column, mouse_event.row) {
            return false;
        }

        if let Some(wizard) = self.wizard_overlay_mut() {
            let result = wizard.handle_mouse_scroll(down);
            return self.handle_modal_list_result(result, events, callback);
        }

        if let Some(modal) = self.modal_state_mut() {
            let result = modal.handle_list_mouse_scroll(down);
            return self.handle_modal_list_result(result, events, callback);
        }

        true
    }

    fn handle_bottom_panel_scroll(&mut self, down: bool) -> bool {
        let _ = down;
        false
    }

    fn handle_bottom_panel_click(&mut self, mouse_event: MouseEvent) -> bool {
        let _ = mouse_event;
        false
    }

    pub(crate) fn handle_event(
        &mut self,
        event: CrosstermEvent,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<&(dyn Fn(&InlineEvent) + Send + Sync + 'static)>,
    ) {
        match event {
            CrosstermEvent::Key(key) => {
                self.update_held_key_modifiers(&key);
                // Only process Press events to avoid duplicate character insertion
                // Repeat events can cause characters to be inserted multiple times
                if matches!(key.kind, KeyEventKind::Press)
                    && let Some(outbound) = events::process_key(self, key)
                {
                    self.emit_inline_event(&outbound, events, callback);
                }
            }
            CrosstermEvent::Mouse(mouse_event) => match mouse_event.kind {
                MouseEventKind::Moved
                    if self.update_transcript_file_link_hover(mouse_event.column, mouse_event.row) =>
                {
                    self.mark_visual_dirty();
                }
                MouseEventKind::ScrollDown => {
                    self.clear_pending_link_click();
                    self.mouse_selection.clear_click_history();
                    if !self.handle_active_overlay_scroll(mouse_event, true, events, callback)
                        && !self.handle_bottom_panel_scroll(true)
                    {
                        self.scroll_line_down();
                        self.mark_visual_dirty();
                    }
                }
                MouseEventKind::ScrollUp => {
                    self.clear_pending_link_click();
                    self.mouse_selection.clear_click_history();
                    if !self.handle_active_overlay_scroll(mouse_event, false, events, callback)
                        && !self.handle_bottom_panel_scroll(false)
                    {
                        self.scroll_line_up();
                        self.mark_visual_dirty();
                    }
                }
                MouseEventKind::Down(crossterm::event::MouseButton::Left) => {
                    self.clear_pending_link_click();
                    if self.handle_sticky_prompt_click(mouse_event) {
                        return;
                    }
                    if self.queue_link_click_action(self.transcript_file_link_click_action(
                        mouse_event.column,
                        mouse_event.row,
                        mouse_event.modifiers,
                    )) {
                        self.clear_mouse_selection();
                        return;
                    }

                    if self.has_active_overlay() {
                        let in_modal_list = self.mouse_in_modal_area(mouse_event.column, mouse_event.row);
                        if self.queue_link_click_action(self.modal_link_click_action(
                            mouse_event.column,
                            mouse_event.row,
                            mouse_event.modifiers,
                        )) {
                            self.clear_mouse_selection();
                            return;
                        }

                        if self.modal_text_area_contains(mouse_event.column, mouse_event.row) && !in_modal_list {
                            let is_double_click = self.mouse_selection.register_click(
                                mouse_event.column,
                                mouse_event.row,
                                Instant::now(),
                            );
                            if is_double_click {
                                let modal_double_click_action = self.throttle_link_click_action(
                                    self.modal_link_double_click_action(mouse_event.column, mouse_event.row),
                                );
                                if !matches!(modal_double_click_action, TranscriptLinkClickAction::Ignore) {
                                    self.clear_pending_link_click();
                                }
                                if self.handle_link_click_action(modal_double_click_action, true, events, callback) {
                                    return;
                                }
                            }

                            self.mouse_drag_target = MouseDragTarget::ModalText;
                            self.mouse_selection
                                .start_overlay_selection(mouse_event.column, mouse_event.row);
                            self.mark_dirty();
                            return;
                        }
                    }

                    if self.has_active_overlay() && self.handle_active_overlay_click(mouse_event, events, callback) {
                        self.clear_mouse_selection();
                        return;
                    }

                    if self.handle_bottom_panel_click(mouse_event) {
                        self.clear_mouse_selection();
                        return;
                    }

                    if self.handle_input_click(mouse_event) {
                        self.mouse_drag_target = MouseDragTarget::Input;
                        self.mouse_selection.clear();
                        return;
                    }

                    let is_double_click =
                        self.mouse_selection
                            .register_click(mouse_event.column, mouse_event.row, Instant::now());
                    if is_double_click {
                        let transcript_double_click_action = self.throttle_link_click_action(
                            self.transcript_file_link_double_click_action(mouse_event.column, mouse_event.row),
                        );
                        if !matches!(transcript_double_click_action, TranscriptLinkClickAction::Ignore) {
                            self.clear_pending_link_click();
                        }
                        if self.handle_link_click_action(transcript_double_click_action, true, events, callback) {
                            return;
                        }

                        self.mouse_drag_target = MouseDragTarget::None;
                        let _ = self.handle_transcript_click(mouse_event);
                        if self.select_transcript_word_at(mouse_event.column, mouse_event.row) {
                            self.mark_dirty();
                        } else {
                            self.mouse_selection.clear();
                        }
                        self.mouse_selection.clear_click_history();
                        return;
                    }

                    self.mouse_drag_target = MouseDragTarget::Transcript;
                    self.cancel_drag_auto_scroll();
                    self.mouse_selection.start_selection(mouse_event.column, mouse_event.row);
                    self.mark_dirty();
                    self.handle_transcript_click(mouse_event);
                }
                MouseEventKind::Drag(crossterm::event::MouseButton::Left) => {
                    self.clear_pending_link_click();
                    match self.mouse_drag_target {
                        MouseDragTarget::Input => {
                            if let Some(cursor) = self.cursor_index_for_input_point(mouse_event.column, mouse_event.row)
                                && self.input_manager.cursor() != cursor
                            {
                                self.input_manager.set_cursor_with_selection(cursor);
                                self.mark_visual_dirty();
                            }
                        }
                        MouseDragTarget::Transcript => {
                            self.mouse_selection.update_selection(mouse_event.column, mouse_event.row);
                            self.update_drag_auto_scroll(mouse_event.column, mouse_event.row);
                            self.mark_visual_dirty();
                        }
                        MouseDragTarget::ModalText => {
                            self.mouse_selection.update_selection(mouse_event.column, mouse_event.row);
                            self.mark_visual_dirty();
                        }
                        MouseDragTarget::None => {}
                    }
                }
                MouseEventKind::Up(crossterm::event::MouseButton::Left) => {
                    let transcript_link_action =
                        self.pending_link_click_action(self.transcript_file_link_click_action(
                            mouse_event.column,
                            mouse_event.row,
                            mouse_event.modifiers,
                        ));
                    let modal_link_action = self.pending_link_click_action(self.modal_link_click_action(
                        mouse_event.column,
                        mouse_event.row,
                        mouse_event.modifiers,
                    ));
                    match self.mouse_drag_target {
                        MouseDragTarget::Input => {
                            if let Some(cursor) = self.cursor_index_for_input_point(mouse_event.column, mouse_event.row)
                                && self.input_manager.cursor() != cursor
                            {
                                self.input_manager.set_cursor_with_selection(cursor);
                                self.mark_dirty();
                            }
                        }
                        MouseDragTarget::Transcript => {
                            self.mouse_selection.finish_selection(mouse_event.column, mouse_event.row);
                            self.cancel_drag_auto_scroll();
                            self.mark_dirty();
                        }
                        MouseDragTarget::ModalText => {
                            self.mouse_selection.finish_selection(mouse_event.column, mouse_event.row);
                            self.cancel_drag_auto_scroll();
                            self.mark_dirty();
                        }
                        MouseDragTarget::None => {}
                    }
                    self.mouse_drag_target = MouseDragTarget::None;
                    self.clear_pending_link_click();
                    if self.handle_link_click_action(transcript_link_action, false, events, callback) {
                        return;
                    }
                    if self.handle_link_click_action(modal_link_action, false, events, callback) {}
                }
                _ => {}
            },
            CrosstermEvent::Paste(content) => {
                events::handle_paste(self, &content);
            }
            CrosstermEvent::Resize(_, rows) => {
                self.apply_view_rows(rows);
                self.mark_dirty();
            }
            CrosstermEvent::FocusGained => {
                // No-op: focus tracking is host/application concern.
            }
            CrosstermEvent::FocusLost => {
                self.clear_held_key_modifiers();
            }
            #[cfg(vendored_crossterm)]
            CrosstermEvent::ColorSchemeReport { dark } => {
                self.apply_terminal_color_scheme_report(dark);
            }
            #[cfg(vendored_crossterm)]
            CrosstermEvent::VisibilityReport { visible } => {
                self.apply_terminal_visibility_report(visible);
            }
            // OSC 5522 clipboard responses are intentionally dropped: no
            // code path sends the request anymore.
            #[cfg(vendored_crossterm)]
            CrosstermEvent::Clipboard5522Response(_packet) => {}
        }
    }

    pub(crate) fn handle_transcript_click(&mut self, mouse_event: MouseEvent) -> bool {
        if !matches!(mouse_event.kind, MouseEventKind::Down(crossterm::event::MouseButton::Left)) {
            return false;
        }

        let Some(area) = self.transcript_area() else {
            return false;
        };

        if mouse_event.row < area.y
            || mouse_event.row >= area.y.saturating_add(area.height)
            || mouse_event.column < area.x
            || mouse_event.column >= area.x.saturating_add(area.width)
        {
            return false;
        }

        if self.transcript_width == 0 || self.transcript_rows == 0 {
            return false;
        }

        let row_in_view = (mouse_event.row - area.y) as usize;
        if row_in_view >= self.transcript_rows as usize {
            return false;
        }

        let viewport_rows = self.transcript_rows.max(1) as usize;
        let effective_padding = ui::effective_transcript_bottom_padding(viewport_rows);
        let total_rows = self.total_transcript_rows(self.transcript_width) + effective_padding;
        let (top_offset, _clamped_total_rows) = self.prepare_transcript_scroll(total_rows, viewport_rows);
        let view_top = top_offset.min(self.scroll_manager.max_offset());
        self.transcript_view_top = view_top;

        let clicked_row = view_top.saturating_add(row_in_view);
        if self.toggle_diagnostic_at_row(self.transcript_width, clicked_row) {
            return true;
        }
        let expanded = self.expand_collapsed_paste_at_row(self.transcript_width, clicked_row);
        if expanded {
            self.mark_dirty();
            return expanded;
        }
        let toggled = self.toggle_thinking_block_at_row(self.transcript_width, clicked_row);
        if toggled {
            self.mark_dirty();
        }
        toggled
    }

    fn transcript_word_selection_range(&mut self, column: u16, row: u16) -> Option<((u16, u16), (u16, u16))> {
        let area = self.transcript_area()?;
        if row < area.y
            || row >= area.y.saturating_add(area.height)
            || column < area.x
            || column >= area.x.saturating_add(area.width)
        {
            return None;
        }

        if self.transcript_width == 0 || self.transcript_rows == 0 {
            return None;
        }

        let row_in_view = usize::from(row.saturating_sub(area.y));
        if row_in_view >= self.transcript_rows as usize {
            return None;
        }

        let viewport_rows = self.transcript_rows.max(1) as usize;
        let visible_lines =
            self.collect_transcript_window_cached(self.transcript_width, self.transcript_view_top, viewport_rows);
        let line = visible_lines.get(row_in_view)?;

        let text = transcript_links::transcript_line_text(&line.line);
        let local_column = column.saturating_sub(area.x);
        let (start_col, end_col) = mouse_selection::word_selection_range(&text, local_column)?;

        let start = (area.x.saturating_add(start_col), row);
        let end = (area.x.saturating_add(end_col), row);
        (start != end).then_some((start, end))
    }

    pub(crate) fn select_transcript_word_at(&mut self, column: u16, row: u16) -> bool {
        let Some((start, end)) = self.transcript_word_selection_range(column, row) else {
            return false;
        };

        self.mouse_selection.set_selection(start, end);
        true
    }

    fn handle_input_click(&mut self, mouse_event: MouseEvent) -> bool {
        if !matches!(mouse_event.kind, MouseEventKind::Down(crossterm::event::MouseButton::Left)) {
            return false;
        }

        if !self.input_area_contains(mouse_event.column, mouse_event.row) {
            return false;
        }

        let cursor_at_end = self.input_manager.cursor() == self.input_manager.content().len();
        if self.input_compact_mode && cursor_at_end && self.input_compact_placeholder().is_some() {
            self.input_compact_mode = false;
            self.mark_dirty();
            return true;
        }

        if let Some(cursor) = self.cursor_index_for_input_point(mouse_event.column, mouse_event.row) {
            if self.input_manager.cursor() != cursor {
                self.input_manager.set_cursor(cursor);
                self.mark_dirty();
            }
            return true;
        }

        false
    }
}
