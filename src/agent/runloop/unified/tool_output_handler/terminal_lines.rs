//! One reading of terminal output as text lines, shared by the readable
//! viewer, the completed `+M lines` count, and the live count. It takes output
//! in chunks: a chunk may end inside an escape sequence or between `\r` and
//! `\n`.

/// What the parser does with the text it finds.
pub(super) trait LineSink {
    fn push_char(&mut self, ch: char);
    fn pop_char(&mut self);
    fn clear_line(&mut self);
    fn end_line(&mut self);
    /// A cleared screen discards the earlier, stale terminal frame.
    fn clear_all(&mut self);
}

#[derive(Default)]
enum State {
    #[default]
    Text,
    CarriageReturn,
    Escape,
    /// Holds the first parameter character once seen.
    Csi(Option<char>),
    /// OSC title or hyperlink, skipped through BEL or ST.
    Osc,
    OscEscape,
}

#[derive(Default)]
pub(super) struct TerminalLineParser {
    state: State,
}

impl TerminalLineParser {
    pub(super) fn feed(&mut self, chunk: &str, sink: &mut impl LineSink) {
        for ch in chunk.chars() {
            self.state = match std::mem::take(&mut self.state) {
                State::Text => Self::text(ch, sink),
                State::CarriageReturn if ch == '\n' => {
                    sink.end_line();
                    State::Text
                }
                State::CarriageReturn => {
                    sink.clear_line();
                    Self::text(ch, sink)
                }
                State::Escape => match ch {
                    '[' => State::Csi(None),
                    ']' => State::Osc,
                    _ => State::Text,
                },
                State::Csi(first) if ('@'..='~').contains(&ch) => {
                    match ch {
                        'J' if matches!(first, Some('2' | '3')) => sink.clear_all(),
                        // Erase the current line for the common progress-bar
                        // rewrite. Styling and cursor movement are omitted.
                        'K' if first == Some('2') => sink.clear_line(),
                        _ => {}
                    }
                    State::Text
                }
                State::Csi(first) => State::Csi(first.or(Some(ch))),
                State::Osc | State::OscEscape if ch == '\x07' => State::Text,
                State::OscEscape if ch == '\\' => State::Text,
                State::Osc | State::OscEscape if ch == '\x1b' => State::OscEscape,
                State::Osc | State::OscEscape => State::Osc,
            };
        }
    }

    fn text(ch: char, sink: &mut impl LineSink) -> State {
        match ch {
            '\x1b' => return State::Escape,
            '\r' => return State::CarriageReturn,
            '\n' => sink.end_line(),
            '\u{8}' => sink.pop_char(),
            _ => sink.push_char(ch),
        }
        State::Text
    }

    /// Whether the current line still waits for its rewrite: a trailing bare
    /// `\r` leaves nothing on it.
    pub(super) fn line_is_rewritten(&self) -> bool {
        matches!(self.state, State::CarriageReturn)
    }
}

#[derive(Default)]
struct CollectedLines {
    lines: Vec<String>,
    current: String,
}

impl LineSink for CollectedLines {
    fn push_char(&mut self, ch: char) {
        self.current.push(ch);
    }

    fn pop_char(&mut self) {
        let _ = self.current.pop();
    }

    fn clear_line(&mut self) {
        self.current.clear();
    }

    fn end_line(&mut self) {
        self.lines.push(std::mem::take(&mut self.current));
    }

    fn clear_all(&mut self) {
        self.lines.clear();
        self.current.clear();
    }
}

pub(super) fn normalize_terminal_output_lines(capture: &str) -> Vec<String> {
    let mut parser = TerminalLineParser::default();
    let mut sink = CollectedLines::default();
    parser.feed(capture, &mut sink);
    if !parser.line_is_rewritten() && !sink.current.is_empty() {
        sink.lines.push(sink.current);
    }
    sink.lines
}

#[derive(Default)]
struct CountedLines {
    finished: usize,
    current_chars: usize,
}

impl LineSink for CountedLines {
    fn push_char(&mut self, _ch: char) {
        self.current_chars = self.current_chars.saturating_add(1);
    }

    fn pop_char(&mut self) {
        self.current_chars = self.current_chars.saturating_sub(1);
    }

    fn clear_line(&mut self) {
        self.current_chars = 0;
    }

    fn end_line(&mut self) {
        self.finished = self.finished.saturating_add(1);
        self.current_chars = 0;
    }

    fn clear_all(&mut self) {
        *self = Self::default();
    }
}

/// Counts the lines of a running command without keeping its output.
#[derive(Default)]
pub(crate) struct LiveLineCounter {
    parser: TerminalLineParser,
    counted: CountedLines,
}

impl LiveLineCounter {
    /// Add a chunk and return the lines output so far.
    pub(crate) fn feed(&mut self, chunk: &str) -> usize {
        self.parser.feed(chunk, &mut self.counted);
        let partial = self.counted.current_chars > 0 && !self.parser.line_is_rewritten();
        self.counted.finished + usize::from(partial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_count_matches_the_final_count_at_every_chunk_boundary() {
        let captures = [
            ("plain\nno newline at end", 2),
            ("a\r\nb\r\n", 2),
            ("10%\r50%\r100%\ndone\n", 2),
            ("progress\r", 0),
            ("stale\nframe\n\x1b[2J\x1b[Hmenu\n", 1),
            ("gone\x1b[2K", 0),
            ("\x1b[31mred\x1b[0m\n\n", 2),
            ("\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x07\n", 1),
            ("x\x08", 0),
            ("caf\u{e9} \u{1f980}\nend", 2),
        ];
        for (capture, expected) in captures {
            assert_eq!(normalize_terminal_output_lines(capture).len(), expected, "{capture:?}");
            for split in capture.char_indices().map(|(index, _)| index) {
                let mut counter = LiveLineCounter::default();
                counter.feed(&capture[..split]);
                assert_eq!(counter.feed(&capture[split..]), expected, "{capture:?} split at {split}");
            }
        }
    }
}
