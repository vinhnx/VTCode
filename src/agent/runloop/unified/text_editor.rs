//! Hands text to the user's editor or the terminal's own scrollback.

use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tokio::process::Command;
use vtcode_commons::sanitizer::sanitize_terminal_block;
use vtcode_core::config::EditorToolConfig;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_tui_runtime::terminal_setup::terminal_app::{EditorLaunchConfig, TerminalAppLauncher};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use super::external_editor::run_blocking_with_event_loop_suspended;

const TOOL_OUTPUT_SCROLLBACK_EXIT_HINT: &str = "[Native tool-output view. Press Esc or q to return to fullscreen.]";

/// The editor settings, or `None` and a warning when the editor is disabled.
fn enabled_editor(renderer: &mut AnsiRenderer, vt_cfg: Option<&VTCodeConfig>) -> Result<Option<EditorToolConfig>> {
    let editor = vt_cfg.map(|config| config.tools.editor.clone()).unwrap_or_default();
    if editor.enabled {
        return Ok(Some(editor));
    }
    renderer.line(MessageStyle::Warning, "External editor is disabled (`tools.editor.enabled = false`).")?;
    Ok(None)
}

/// Open `text` in the editor and return it as saved. The file can hold a whole
/// conversation, so it is private to the user, and it goes away with the editor
/// even when this future is dropped or the editor fails.
///
/// This also runs in the middle of a turn, so an editor with a window of its
/// own leaves the TUI running: a frozen one would hide approval prompts.
async fn edit_text(
    handle: &InlineHandle,
    editor_config: &EditorToolConfig,
    workspace: &Path,
    text: &str,
) -> Result<String> {
    let mut temp = tempfile::NamedTempFile::new()?;
    temp.write_all(text.as_bytes())?;
    temp.flush()?;
    // Closed, because an editor on Windows cannot save an open file.
    let path = temp.into_temp_path();
    let launcher = TerminalAppLauncher::new(workspace.to_path_buf());
    let preferred_editor =
        (!editor_config.preferred_editor.trim().is_empty()).then(|| editor_config.preferred_editor.clone());

    if let Some(command) = launcher.windowed_editor_command(path.to_path_buf(), preferred_editor.as_deref())? {
        // Not a blocking task, which would hold up the exit until the window closes.
        let status = Command::from(command)
            .kill_on_drop(true)
            .status()
            .await
            .context("failed to start the editor")?;
        ensure!(status.success(), "the editor failed ({status})");
        return read_edited(&path);
    }

    run_blocking_with_event_loop_suspended(handle, editor_config.suspend_tui, move || {
        let launch_config = EditorLaunchConfig { preferred_editor, wait_for_editor: true };
        launcher.launch_editor_with_config(Some(path.to_path_buf()), launch_config)?;
        read_edited(&path)
    })
    .await
}

fn read_edited(path: &Path) -> Result<String> {
    fs::read_to_string(path).context("failed to read the edited text")
}

pub(crate) async fn open_tool_output(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    vt_cfg: Option<&VTCodeConfig>,
    workspace: &Path,
    text: &str,
) -> Result<()> {
    let Some(editor_config) = enabled_editor(renderer, vt_cfg)? else {
        return Ok(());
    };

    let result = edit_text(handle, &editor_config, workspace, text).await;
    handle.force_redraw();

    match result {
        Ok(_) => {
            renderer.line(MessageStyle::Info, "Tool output opened in editor.")?;
        }
        Err(err) => {
            renderer.line(MessageStyle::Error, &format!("Failed to open tool output in editor: {err:#}"))?;
        }
    }

    Ok(())
}

pub(crate) async fn edit_draft(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    vt_cfg: Option<&VTCodeConfig>,
    workspace: &Path,
    draft: &str,
) -> Result<()> {
    let Some(editor_config) = enabled_editor(renderer, vt_cfg)? else {
        return Ok(());
    };

    let result = edit_text(handle, &editor_config, workspace, draft).await;
    let (message_style, message) = match result {
        Ok(content) => {
            handle.apply_edited_draft(draft.to_owned(), content);
            (MessageStyle::Info, "Editor closed. Input updated with edited content.".to_owned())
        }
        Err(err) => (MessageStyle::Error, format!("Failed to launch editor: {err:#}")),
    };

    handle.force_redraw();
    renderer.line(message_style, &message)?;
    Ok(())
}

fn show_tool_output_in_scrollback(text: &str, mouse_capture: bool) -> Result<()> {
    use ratatui::crossterm::{
        event::{
            self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
            EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEventKind,
        },
        execute,
        terminal::{Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
    };

    let mut stderr = io::stderr();
    // Purge the alternate viewport before leaving so the fullscreen TUI frame
    // is never revealed in the main scrollback (mirrors the canonical
    // `panic_hook::restore_tui` ordering).
    // Best-effort: a failed clear must not block the native scrollback view.
    let _ = execute!(stderr, Clear(ClearType::All));
    execute!(stderr, LeaveAlternateScreen)?;
    if mouse_capture {
        let _ = execute!(stderr, DisableMouseCapture);
    }
    let _ = execute!(stderr, DisableFocusChange, DisableBracketedPaste);
    // The text left the transcript view, which ignores control characters.
    write!(stderr, "{}", sanitize_terminal_block(text))?;
    if !text.ends_with('\n') {
        writeln!(stderr)?;
    }
    writeln!(stderr)?;
    writeln!(stderr, "{TOOL_OUTPUT_SCROLLBACK_EXIT_HINT}")?;
    stderr.flush()?;

    loop {
        match event::read()? {
            Event::Key(key)
                if matches!(key.kind, KeyEventKind::Press)
                    && matches!(key.code, KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q')) =>
            {
                break;
            }
            _ => {}
        }
    }

    execute!(stderr, EnterAlternateScreen, Clear(ClearType::All))?;
    let _ = execute!(stderr, EnableBracketedPaste, EnableFocusChange);
    if mouse_capture {
        let _ = execute!(stderr, EnableMouseCapture);
    }
    stderr.flush()?;
    Ok(())
}

pub(crate) async fn scroll_tool_output(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    vt_cfg: Option<&VTCodeConfig>,
    text: String,
) -> Result<()> {
    let mouse_capture = vt_cfg.map(|config| config.ui.fullscreen.mouse_capture).unwrap_or(true);
    let result = run_blocking_with_event_loop_suspended(handle, true, move || {
        show_tool_output_in_scrollback(&text, mouse_capture)
    })
    .await;
    handle.force_redraw();
    if let Err(err) = result {
        renderer.line(MessageStyle::Error, &format!("Failed to open tool output in native scrollback: {err}"))?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc;
    use vtcode_ui::tui::app::InlineCommand;

    use super::*;

    fn editor(dir: &Path, name: &str, script: &str) -> EditorToolConfig {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\nfor file; do :; done\n{script}\n")).expect("editor");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("mode");
        EditorToolConfig {
            preferred_editor: path.display().to_string(),
            ..EditorToolConfig::default()
        }
    }

    /// The file can hold a whole conversation.
    #[tokio::test]
    async fn the_edited_file_is_private_and_never_left_behind() {
        for (name, exit_code) in [("editor", 0), ("editor", 3), ("code", 0), ("code", 3)] {
            let dir = tempfile::tempdir().expect("dir");
            let log = dir.path().join("log");
            let script = format!(
                "printf '%s' \"$file\" > '{log}'\nls -l \"$file\" | cut -c1-10 > '{log}.mode'\nprintf more >> \"$file\"\nexit {exit_code}",
                log = log.display()
            );
            let config = EditorToolConfig {
                suspend_tui: false,
                ..editor(dir.path(), name, &script)
            };
            let handle = InlineHandle::new_for_tests(mpsc::unbounded_channel().0);

            let edited = edit_text(&handle, &config, dir.path(), "draft ").await;

            assert_eq!(edited.ok().as_deref(), (exit_code == 0).then_some("draft more"));
            let path = fs::read_to_string(&log).expect("the editor ran");
            assert!(!Path::new(&path).exists(), "{name} with exit {exit_code} left {path}");
            assert_eq!(fs::read_to_string(dir.path().join("log.mode")).expect("mode").trim(), "-rw-------");
        }
    }

    /// The TUI keeps drawing and taking keys beside an editor with a window of
    /// its own. An unknown editor may need the terminal, so it gets it.
    #[tokio::test]
    async fn only_an_editor_with_its_own_window_leaves_the_tui_running() {
        for (name, suspends) in [("code", false), ("zed", false), ("vim", true), ("my-editor", true)] {
            let dir = tempfile::tempdir().expect("dir");
            let config = editor(dir.path(), name, "printf more >> \"$file\"");
            assert!(config.suspend_tui, "the default");
            let (sender, mut commands) = mpsc::unbounded_channel();
            let handle = InlineHandle::new_for_tests(sender);

            let edited = edit_text(&handle, &config, dir.path(), "draft ").await.expect(name);

            assert_eq!(edited, "draft more", "{name}");
            let suspended = std::iter::from_fn(|| commands.try_recv().ok())
                .any(|command| matches!(command, InlineCommand::StopEventStream));
            assert_eq!(suspended, suspends, "{name}");
        }
    }

    /// The user can quit while the window is still open.
    #[test]
    fn an_open_window_does_not_hold_up_the_exit() {
        let dir = tempfile::tempdir().expect("dir");
        let config = editor(dir.path(), "code", "exec sleep 20");
        let handle = InlineHandle::new_for_tests(mpsc::unbounded_channel().0);
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let started = Instant::now();

        let closed = runtime.block_on(async {
            tokio::time::timeout(Duration::from_millis(300), edit_text(&handle, &config, dir.path(), "")).await
        });
        assert!(closed.is_err(), "the editor is still open");
        drop(runtime);

        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }
}
