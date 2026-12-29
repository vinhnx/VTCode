//! Sends each frame to the terminal in one write.
//!
//! Stderr is unbuffered, so every cursor move and style change of a frame used
//! to be its own system call, and a terminal could paint a half-drawn frame. A
//! frame is now collected first and sent between synchronized-update marks
//! (DEC private mode 2026). Terminals without that mode ignore the marks.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ratatui::crossterm::queue;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};

/// Clones share one output: the backend writes to one, and the draw loop marks
/// where a frame starts and ends on another. Ratatui exposes a backend's writer
/// only behind an unstable feature.
pub(super) struct FrameWriter<W>(Arc<Mutex<Output<W>>>);

struct Output<W> {
    inner: W,
    /// Output of the open frame. `None` between frames, where writes and
    /// flushes pass straight through.
    frame: Option<Vec<u8>>,
    /// The last frame sent, while nothing else was written after it.
    last: Vec<u8>,
    /// Kept between frames to reuse its allocation.
    spare: Vec<u8>,
}

impl<W> Clone for FrameWriter<W> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<W: Write> FrameWriter<W> {
    pub(super) fn new(inner: W) -> Self {
        Self(Arc::new(Mutex::new(Output {
            inner,
            frame: None,
            last: Vec::new(),
            spare: Vec::new(),
        })))
    }

    fn output(&self) -> MutexGuard<'_, Output<W>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hold output back until [`Self::end_frame`].
    pub(super) fn begin_frame(&self) -> io::Result<()> {
        // The legacy Windows console is driven by API calls that act at once,
        // so text held back would land in the wrong place.
        #[cfg(windows)]
        if !ratatui::crossterm::ansi_support::supports_ansi() {
            return Ok(());
        }
        let mut output = self.output();
        if output.frame.is_none() {
            let mut frame = std::mem::take(&mut output.spare);
            queue!(frame, BeginSynchronizedUpdate)?;
            output.frame = Some(frame);
        }
        Ok(())
    }

    /// Send what was written since [`Self::begin_frame`]. Ticks redraw while
    /// nothing changes, and such a frame repeats the one before it: it only sets
    /// the cursor to where it already is.
    pub(super) fn end_frame(&self) -> io::Result<()> {
        let mut output = self.output();
        let Some(mut frame) = output.frame.take() else {
            return Ok(());
        };
        queue!(frame, EndSynchronizedUpdate)?;
        let sent = if frame == output.last {
            Ok(())
        } else {
            output.inner.write_all(&frame).and_then(|()| output.inner.flush())
        };
        if sent.is_err() {
            // Part of it may have arrived, so the next frame is new either way.
            frame.clear();
        }
        output.spare = std::mem::replace(&mut output.last, frame);
        output.spare.clear();
        sent
    }
}

impl<W: Write> Write for FrameWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut output = self.output();
        match output.frame.as_mut() {
            Some(frame) => frame.write(bytes),
            None => {
                output.last.clear();
                output.inner.write(bytes)
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut output = self.output();
        // Ratatui flushes several times while it draws one frame.
        if output.frame.is_some() {
            Ok(())
        } else {
            output.inner.flush()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, TerminalOptions, Viewport, backend::CrosstermBackend, layout::Rect, widgets::Paragraph};

    /// Records each write that would be a system call.
    #[derive(Default)]
    struct Calls(Vec<Vec<u8>>);

    impl Write for Calls {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn take_calls(writer: &FrameWriter<Calls>) -> Vec<Vec<u8>> {
        std::mem::take(&mut writer.output().inner.0)
    }

    #[test]
    fn a_frame_is_one_synchronized_write() {
        let writer = FrameWriter::new(Calls::default());
        let viewport = Viewport::Fixed(Rect::new(0, 0, 20, 3));
        let mut terminal = Terminal::with_options(CrosstermBackend::new(writer.clone()), TerminalOptions { viewport })
            .expect("terminal");
        for text in ["one\ntwo", "one\nother"] {
            writer.begin_frame().expect("begin");
            terminal
                .draw(|frame| {
                    frame.render_widget(Paragraph::new(text), frame.area());
                    frame.set_cursor_position((4, 1));
                })
                .expect("draw");
            writer.end_frame().expect("send");
            let calls = take_calls(&writer);
            assert_eq!(calls.len(), 1, "{text}");
            let sent = String::from_utf8_lossy(&calls[0]).into_owned();
            assert!(sent.starts_with("\x1b[?2026h") && sent.ends_with("\x1b[?2026l"), "{sent:?}");
            assert!(sent.contains(&text[4..5]), "{sent:?}");
            // Showing the cursor flushes on its own, and must stay inside.
            assert!(sent.contains("\x1b[?25h"), "{sent:?}");
        }
    }

    #[test]
    fn output_between_frames_passes_through() {
        let mut writer = FrameWriter::new(Calls::default());
        writer.end_frame().expect("no frame is open");
        writer.write_all(b"mode").expect("write");
        assert_eq!(take_calls(&writer), [b"mode"]);
    }

    #[test]
    fn a_repeated_frame_is_sent_only_after_other_output() {
        let mut writer = FrameWriter::new(Calls::default());
        let frame = |writer: &mut FrameWriter<Calls>, text: &[u8]| {
            writer.begin_frame().expect("begin");
            writer.write_all(text).expect("write");
            writer.end_frame().expect("send");
            take_calls(writer).len()
        };
        assert_eq!(frame(&mut writer, b"a"), 1);
        assert_eq!(frame(&mut writer, b"a"), 0);
        assert_eq!(frame(&mut writer, b"b"), 1);
        assert_eq!(frame(&mut writer, b"a"), 1);
        writer.write_all(b"clear").expect("write");
        assert_eq!(take_calls(&writer).len(), 1);
        assert_eq!(frame(&mut writer, b"a"), 1);
    }

    /// A panic mid-frame restores the terminal through its own handle. Text of
    /// the unfinished frame would land in the user's shell.
    #[test]
    fn an_unfinished_frame_is_never_sent() {
        let mut writer = FrameWriter::new(Calls::default());
        writer.begin_frame().expect("begin");
        writer.write_all(b"half").expect("write");
        writer.flush().expect("flush");
        assert!(take_calls(&writer).is_empty());
    }
}
