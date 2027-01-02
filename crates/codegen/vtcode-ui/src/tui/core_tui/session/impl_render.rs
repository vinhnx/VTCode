use super::*;

impl Session {
    #[cfg(test)]
    pub(crate) fn render_message_spans(&self, index: usize) -> Vec<Span<'static>> {
        let Some(line) = self.lines.get(index) else {
            return vec![Span::raw(String::new())];
        };
        self.render_message_spans_for_line(line)
    }

    pub(crate) fn render_message_spans_for_line(&self, line: &MessageLine) -> Vec<Span<'static>> {
        message_renderer::render_message_spans(
            line,
            &self.theme,
            &self.labels,
            |kind| self.prefix_text(kind),
            |line| self.prefix_style(line),
            |kind| self.text_fallback(kind),
        )
    }
}
