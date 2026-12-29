//! Lends the terminal to another program, such as an external editor, and takes
//! it back.

use std::io::{self, Write};

use ratatui::Terminal;
use ratatui::backend::{Backend, ClearType};
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste, EnableFocusChange,
    EnableMouseCapture,
};
use ratatui::crossterm::queue;

use crate::tui::core_tui::panic_hook;

/// Turn input reports off, so that the other program does not read mouse and
/// focus reports as typed text.
pub(super) fn lend_terminal(output: &mut impl Write, mouse_capture: bool) -> io::Result<()> {
    let _terminal_lock = panic_hook::lock_terminal_operations();
    if panic_hook::is_restore_claimed() {
        return Ok(());
    }
    if mouse_capture {
        queue!(output, DisableMouseCapture)?;
    }
    queue!(output, DisableBracketedPaste, DisableFocusChange)?;
    #[cfg(unix)]
    {
        use vtcode_commons::ansi_codes::{COLOR_SCHEME_REPORTS_DISABLE, VISIBILITY_REPORTS_DISABLE};
        write!(output, "{COLOR_SCHEME_REPORTS_DISABLE}{VISIBILITY_REPORTS_DISABLE}")?;
    }
    output.flush()
}

/// Turn input reports on again and repaint everything. Editors switch mouse
/// reports off when they exit, which would leave every click dead, and the next
/// frame would otherwise send only what changed since the last one.
pub(super) fn reclaim_terminal<B: Backend>(
    terminal: &mut Terminal<B>,
    output: &mut impl Write,
    mouse_capture: bool,
) -> io::Result<()> {
    let _terminal_lock = panic_hook::lock_terminal_operations();
    if panic_hook::is_restore_claimed() {
        return Ok(());
    }
    queue!(output, EnableBracketedPaste, EnableFocusChange)?;
    if mouse_capture {
        queue!(output, EnableMouseCapture)?;
    }
    #[cfg(unix)]
    {
        use vtcode_commons::ansi_codes::{COLOR_SCHEME_REPORTS_ENABLE, VISIBILITY_REPORTS_ENABLE};
        write!(output, "{COLOR_SCHEME_REPORTS_ENABLE}{VISIBILITY_REPORTS_ENABLE}")?;
    }
    output.flush()?;
    // `Terminal::clear` would ask the terminal for the cursor position, and the
    // event stream that reads the reply is stopped here.
    terminal
        .backend_mut()
        .clear_region(ClearType::All)
        .map_err(|error| io::Error::other(error.to_string()))?;
    // Blanks the buffer that the next frame is compared with.
    terminal.swap_buffers();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, widgets::Paragraph};

    #[test]
    fn mouse_reports_follow_the_configuration_both_ways() {
        for (mouse_capture, expected) in [(true, 1), (false, 0)] {
            let mut lent = Vec::new();
            lend_terminal(&mut lent, mouse_capture).expect("lend");
            let lent = String::from_utf8(lent).expect("utf-8");
            assert_eq!(lent.matches("\x1b[?1003l").count(), expected);
            assert!(lent.contains("\x1b[?2004l") && lent.contains("\x1b[?1004l"));

            let mut terminal = Terminal::new(TestBackend::new(4, 1)).expect("terminal");
            let mut reclaimed = Vec::new();
            reclaim_terminal(&mut terminal, &mut reclaimed, mouse_capture).expect("reclaim");
            let reclaimed = String::from_utf8(reclaimed).expect("utf-8");
            assert_eq!(reclaimed.matches("\x1b[?1003h").count(), expected);
            assert!(reclaimed.contains("\x1b[?2004h") && reclaimed.contains("\x1b[?1004h"));
        }
    }

    #[test]
    fn an_unchanged_frame_is_painted_in_full_afterwards() {
        let mut terminal = Terminal::new(TestBackend::new(5, 1)).expect("terminal");
        let draw = |terminal: &mut Terminal<TestBackend>| {
            let _ = terminal
                .draw(|frame| frame.render_widget(Paragraph::new("hello"), frame.area()))
                .expect("draw");
        };
        draw(&mut terminal);
        // The other program leaves its own text behind.
        let mut other = ratatui::buffer::Cell::default();
        let _ = other.set_symbol("~");
        terminal
            .backend_mut()
            .draw([(1, 0, &other)].into_iter())
            .expect("other program");

        reclaim_terminal(&mut terminal, &mut io::sink(), false).expect("reclaim");
        draw(&mut terminal);
        terminal.backend().assert_buffer_lines(["hello"]);
    }
}
