use super::*;

impl Session {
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
}
