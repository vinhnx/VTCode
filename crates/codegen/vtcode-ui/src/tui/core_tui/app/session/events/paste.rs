//! Clipboard paste handling: text and raw-text shortcuts.

use super::*;
use std::{
    env, fs,
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use thiserror::Error;

pub(crate) fn handle_paste(session: &mut Session, content: &str) -> Option<InlineEvent> {
    // Secure prompt modal: auto-submit pasted content directly without requiring Enter.
    // The request owner validates the submitted value.
    if let Some(modal) = session.modal_state_mut()
        && modal.secure_prompt.is_some()
        && modal.list.is_none()
    {
        let submitted = content.trim().to_string();
        if submitted.is_empty() {
            return None;
        }
        // Close the modal immediately so the UI does not show a stale overlay
        // while the event is in-flight to the interaction loop.
        session.close_overlay();
        session.mark_dirty();
        return Some(InlineEvent::Submit(submitted.into()));
    }

    // The viewer is read-only, and the composer beneath it is not in use.
    if session.background_viewer_visible() {
        return None;
    }

    if let Some(viewer) = session.tool_output_viewer_state_mut()
        && viewer.search_active()
    {
        viewer.insert_search_text(content);
        session.mark_dirty();
    } else if session.history_picker_visible() {
        let history = input_history_entries(session);
        session.history_picker_state.search_query.push_str(content);
        session.history_picker_state.update_search(&history);
        session.mark_dirty();
    } else if let Some(modal) = session.modal_state_mut()
        && let (Some(list), Some(search)) = (modal.list.as_mut(), modal.search.as_mut())
    {
        search.insert(content);
        list.apply_search(&search.query, search.fuzzy);
        session.mark_dirty();
    } else if let Some(wizard) = session.wizard_overlay_mut()
        && let Some(search) = wizard.search.as_mut()
    {
        search.insert(content);
        if let Some(step) = wizard.steps.get_mut(wizard.current_step) {
            step.list.apply_search(&search.query, search.fuzzy);
        }
        session.mark_dirty();
    } else if let Some(wizard) = session.wizard_overlay_mut() {
        if wizard.paste_notes(content) {
            session.mark_dirty();
        }
    } else if session.core.input_enabled()
        && !session.visible_transient_surface().is_some_and(|surface| {
            matches!(surface.focus_policy(), TransientFocusPolicy::Modal | TransientFocusPolicy::CapturedInput)
        })
    {
        session.insert_paste_text(content);
        session.update_input_triggers();
        session.mark_dirty();
    }
    None
}

pub(crate) fn copy_selected_input_if_requested(session: &mut Session, key: &KeyEvent, has_command: bool) -> bool {
    // Composer selection must not pre-empt modal/picker Ctrl+C handling.
    // While the history picker (or any modal surface) owns input, the
    // composer selection is stale — let the overlay dismiss path run so
    // Ctrl+C closes the popup instead of being swallowed as a copy.
    // Mirrors the `!input_enabled()` gate in core `session/events.rs`.
    if !session.core.input_enabled() {
        return false;
    }
    if has_command && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')) {
        if session.core.copy_input_selection_to_clipboard() {
            session.mark_dirty();
        }
        return true;
    }

    let is_copy_shortcut = match key.code {
        KeyCode::Char('c') | KeyCode::Char('C') => key.modifiers.contains(KeyModifiers::CONTROL),
        KeyCode::Char('\u{3}') => true,
        _ => false,
    };

    if !is_copy_shortcut {
        return false;
    }

    if session.core.copy_input_selection_to_clipboard() {
        session.mark_dirty();
        return true;
    }

    false
}

pub(crate) fn push_warning_line(session: &mut Session, text: &'static str) {
    session.push_line(
        InlineMessageKind::Warning,
        vec![InlineSegment {
            text: text.to_string(),
            style: Arc::new(InlineTextStyle::default()),
        }],
    );
    session.core.request_transcript_clear();
    session.mark_dirty();
}

pub(crate) fn raw_text_paste_warning(error: ClipboardTextError) -> &'static str {
    match error {
        ClipboardTextError::NoText => "No text found in clipboard.",
        ClipboardTextError::ClipboardUnavailable => {
            "Clipboard text paste is unavailable in this terminal or desktop session."
        }
        ClipboardTextError::WslFallbackFailure => "Could not read clipboard text from Windows via PowerShell.",
    }
}

/// Shift+Ctrl+V (or Shift+Alt+V) pastes clipboard text verbatim: full raw
/// content with no collapse marker, even for large pastes.
pub(crate) fn is_raw_text_paste_shortcut(
    key: &KeyEvent,
    has_control: bool,
    has_alt: bool,
    has_command: bool,
    has_shift: bool,
) -> bool {
    matches!(key.code, KeyCode::Char('v') | KeyCode::Char('V'))
        && has_shift
        && !has_command
        && ((has_control && !has_alt) || (has_alt && !has_control))
}

pub(crate) fn handle_raw_text_paste_shortcut_with(
    session: &mut Session,
    mut text_reader: impl FnMut() -> Result<String, ClipboardTextError>,
) {
    match text_reader() {
        Ok(text) => {
            session.core.insert_raw_paste_text(&text);
            session.update_input_triggers();
            session.mark_dirty();
        }
        Err(error) => push_warning_line(session, raw_text_paste_warning(error)),
    }
}

// --- Clipboard text reading (moved from the removed image-paste module) ---

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ClipboardTextError {
    #[error("no text in clipboard")]
    NoText,
    #[error("clipboard text paste unavailable")]
    ClipboardUnavailable,
    #[error("WSL PowerShell clipboard fallback failed")]
    WslFallbackFailure,
}

const WSL_FALLBACK_TIMEOUT: Duration = Duration::from_secs(3);

trait ClipboardTextSource {
    fn text(&mut self) -> Result<String, ClipboardTextError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommandRunOutput {
    status_code: Option<i32>,
    stdout: Vec<u8>,
    timed_out: bool,
}

trait ClipboardCommandRunner {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> std::io::Result<CommandRunOutput>;
}

pub(crate) fn read_clipboard_text() -> Result<String, ClipboardTextError> {
    let wsl = is_wsl();

    #[cfg(not(target_os = "android"))]
    {
        let mut source = match ArboardClipboardSource::new_text() {
            Ok(source) => source,
            Err(_) if wsl => return read_wsl_fallback_text(&SystemCommandRunner),
            Err(error) => return Err(error),
        };
        read_clipboard_text_with(&mut source, &SystemCommandRunner, wsl)
    }

    #[cfg(target_os = "android")]
    {
        if wsl {
            read_wsl_fallback_text(&SystemCommandRunner)
        } else {
            Err(ClipboardTextError::ClipboardUnavailable)
        }
    }
}

fn read_clipboard_text_with(
    source: &mut impl ClipboardTextSource,
    command_runner: &impl ClipboardCommandRunner,
    wsl: bool,
) -> Result<String, ClipboardTextError> {
    match source.text() {
        Ok(text) if text.is_empty() => Err(ClipboardTextError::NoText),
        Ok(text) => Ok(text),
        Err(ClipboardTextError::NoText | ClipboardTextError::ClipboardUnavailable) if wsl => {
            read_wsl_fallback_text(command_runner)
        }
        Err(error) => Err(error),
    }
}

fn read_wsl_fallback_text(command_runner: &impl ClipboardCommandRunner) -> Result<String, ClipboardTextError> {
    const SCRIPT: &str = "Get-Clipboard -Raw";
    let attempts: [(&str, &[&str]); 2] = [
        ("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", SCRIPT]),
        ("pwsh.exe", &["-NoProfile", "-NonInteractive", "-Command", SCRIPT]),
    ];

    for (program, args) in attempts {
        let output = match command_runner.run(program, args, WSL_FALLBACK_TIMEOUT) {
            Ok(output) => output,
            Err(_) => continue,
        };
        if output.timed_out {
            continue;
        }
        if output.status_code == Some(0) {
            let stdout = String::from_utf8(output.stdout).map_err(|_| ClipboardTextError::WslFallbackFailure)?;
            // PowerShell appends CRLF; strip trailing line breaks only so
            // indentation and interior spacing paste verbatim.
            let text = stdout.trim_end_matches(['\r', '\n']).to_string();
            if text.is_empty() {
                return Err(ClipboardTextError::NoText);
            }
            return Ok(text);
        }
    }

    Err(ClipboardTextError::WslFallbackFailure)
}

fn is_wsl() -> bool {
    if env::var_os("WSL_DISTRO_NAME").is_some() {
        return true;
    }
    fs::read_to_string("/proc/version")
        .map(|version| version.to_ascii_lowercase().contains("microsoft"))
        .unwrap_or(false)
}

#[cfg(not(target_os = "android"))]
struct ArboardClipboardSource {
    clipboard: arboard::Clipboard,
}

#[cfg(not(target_os = "android"))]
impl ArboardClipboardSource {
    fn new_text() -> Result<Self, ClipboardTextError> {
        arboard::Clipboard::new()
            .map(|clipboard| Self { clipboard })
            .map_err(map_arboard_text_error)
    }
}

#[cfg(not(target_os = "android"))]
impl ClipboardTextSource for ArboardClipboardSource {
    fn text(&mut self) -> Result<String, ClipboardTextError> {
        self.clipboard.get_text().map_err(map_arboard_text_error)
    }
}

#[cfg(not(target_os = "android"))]
fn map_arboard_text_error(error: arboard::Error) -> ClipboardTextError {
    match error {
        arboard::Error::ContentNotAvailable | arboard::Error::ConversionFailure => ClipboardTextError::NoText,
        arboard::Error::ClipboardNotSupported | arboard::Error::ClipboardOccupied | arboard::Error::Unknown { .. } => {
            ClipboardTextError::ClipboardUnavailable
        }
        _ => ClipboardTextError::ClipboardUnavailable,
    }
}

struct SystemCommandRunner;

impl ClipboardCommandRunner for SystemCommandRunner {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> std::io::Result<CommandRunOutput> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("missing stdout pipe"))?;
        let (stdout_tx, stdout_rx) = mpsc::channel();
        thread::spawn(move || {
            let mut stdout_bytes = Vec::new();
            let result = stdout.read_to_end(&mut stdout_bytes).map(|_| stdout_bytes);
            let _ = stdout_tx.send(result);
        });

        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                let stdout = stdout_rx.recv().unwrap_or_else(|_| Ok(Vec::new())).unwrap_or_default();
                return Ok(CommandRunOutput {
                    status_code: status.code(),
                    stdout,
                    timed_out: false,
                });
            }

            if start.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                let stdout = stdout_rx.recv().unwrap_or_else(|_| Ok(Vec::new())).unwrap_or_default();
                return Ok(CommandRunOutput { status_code: None, stdout, timed_out: true });
            }

            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    #[derive(Default)]
    struct MockCommandRunner {
        outputs: std::sync::Mutex<VecDeque<std::io::Result<CommandRunOutput>>>,
        calls: std::sync::Mutex<Vec<String>>,
    }

    impl MockCommandRunner {
        fn with_outputs(outputs: Vec<std::io::Result<CommandRunOutput>>) -> Self {
            Self {
                outputs: std::sync::Mutex::new(outputs.into()),
                calls: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn called_programs(&self) -> Vec<String> {
            self.calls.lock().expect("mock command calls should not be poisoned").clone()
        }
    }

    impl ClipboardCommandRunner for MockCommandRunner {
        fn run(&self, program: &str, _args: &[&str], _timeout: Duration) -> std::io::Result<CommandRunOutput> {
            self.calls
                .lock()
                .expect("mock command calls should not be poisoned")
                .push(program.to_owned());
            self.outputs
                .lock()
                .expect("mock command outputs should not be poisoned")
                .pop_front()
                .unwrap_or_else(|| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing mock command")))
        }
    }

    struct MockClipboardTextSource {
        text_result: Option<Result<String, ClipboardTextError>>,
    }

    impl ClipboardTextSource for MockClipboardTextSource {
        fn text(&mut self) -> Result<String, ClipboardTextError> {
            self.text_result.take().unwrap_or(Err(ClipboardTextError::NoText))
        }
    }

    #[test]
    fn clipboard_text_pastes_verbatim_with_indentation() {
        let mut source = MockClipboardTextSource {
            text_result: Some(Ok("  indented\nsecond line".to_string())),
        };
        let runner = MockCommandRunner::default();

        let text = read_clipboard_text_with(&mut source, &runner, false).expect("clipboard text should be read");

        assert_eq!(text, "  indented\nsecond line");
        assert!(runner.called_programs().is_empty());
    }

    #[test]
    fn empty_clipboard_text_maps_to_no_text() {
        let mut source = MockClipboardTextSource { text_result: Some(Ok(String::new())) };
        let runner = MockCommandRunner::default();

        let error =
            read_clipboard_text_with(&mut source, &runner, false).expect_err("empty clipboard should map to no text");

        assert_eq!(error, ClipboardTextError::NoText);
        assert!(runner.called_programs().is_empty());
    }

    #[test]
    fn unavailable_clipboard_text_without_wsl_stays_unavailable() {
        let mut source = MockClipboardTextSource {
            text_result: Some(Err(ClipboardTextError::ClipboardUnavailable)),
        };
        let runner = MockCommandRunner::default();

        let error = read_clipboard_text_with(&mut source, &runner, false)
            .expect_err("unavailable clipboard should map distinctly");

        assert_eq!(error, ClipboardTextError::ClipboardUnavailable);
        assert!(runner.called_programs().is_empty());
    }

    #[test]
    fn wsl_text_fallback_trims_powershell_line_endings() {
        let runner = MockCommandRunner::with_outputs(vec![Ok(CommandRunOutput {
            status_code: Some(0),
            stdout: b"pasted line\r\n".to_vec(),
            timed_out: false,
        })]);
        let mut source = MockClipboardTextSource {
            text_result: Some(Err(ClipboardTextError::ClipboardUnavailable)),
        };

        let text = read_clipboard_text_with(&mut source, &runner, true).expect("WSL fallback should provide text");

        assert_eq!(text, "pasted line");
        assert_eq!(runner.called_programs(), vec!["powershell.exe"]);
    }

    #[test]
    fn wsl_text_fallback_failures_map_to_failure() {
        let runner = MockCommandRunner::with_outputs(vec![
            Ok(CommandRunOutput {
                status_code: Some(1),
                stdout: Vec::new(),
                timed_out: false,
            }),
            Ok(CommandRunOutput {
                status_code: None,
                stdout: Vec::new(),
                timed_out: true,
            }),
        ]);
        let mut source = MockClipboardTextSource { text_result: Some(Err(ClipboardTextError::NoText)) };

        let error = read_clipboard_text_with(&mut source, &runner, true).expect_err("failed WSL fallback should fail");

        assert_eq!(error, ClipboardTextError::WslFallbackFailure);
        assert_eq!(runner.called_programs(), vec!["powershell.exe", "pwsh.exe"]);
    }
}
