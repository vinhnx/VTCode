//! Review-editor launch configuration.

use super::*;

pub(crate) fn review_editor_launch_config(editor_config: &EditorToolConfig) -> EditorLaunchConfig {
    EditorLaunchConfig {
        preferred_editor: (!editor_config.preferred_editor.trim().is_empty())
            .then(|| editor_config.preferred_editor.clone()),
        wait_for_editor: true,
    }
}

pub(crate) async fn open_tool_output_in_editor(ctx: &mut InteractionLoopContext<'_>, text: String) -> Result<()> {
    let editor_config = ctx
        .vt_cfg
        .as_ref()
        .map(|config| config.tools.editor.clone())
        .unwrap_or_default();
    if !editor_config.enabled {
        ctx.renderer
            .line(MessageStyle::Warning, "External editor is disabled (`tools.editor.enabled = false`).")?;
        return Ok(());
    }

    let mut temp = tempfile::NamedTempFile::new()?;
    temp.write_all(text.as_bytes())?;
    temp.flush()?;
    let (_, path) = temp.keep()?;
    let path_for_cleanup = path.clone();
    let launcher = TerminalAppLauncher::new(ctx.config.workspace.clone());
    let launch_config = review_editor_launch_config(&editor_config);
    let result = run_blocking_with_event_loop_suspended(ctx.handle, editor_config.suspend_tui, move || {
        launcher.launch_editor_with_config(Some(path.clone()), launch_config)
    })
    .await;
    let cleanup = fs::remove_file(&path_for_cleanup);
    ctx.handle.force_redraw();

    match result {
        Ok(_) => {
            ctx.renderer.line(MessageStyle::Info, "Tool output opened in editor.")?;
        }
        Err(err) => {
            ctx.renderer
                .line(MessageStyle::Error, &format!("Failed to open tool output in editor: {err}"))?;
        }
    }

    if let Err(err) = cleanup {
        tracing::debug!(%err, path = %path_for_cleanup.display(), "failed to remove tool output temp file");
    }

    Ok(())
}

pub(crate) async fn launch_input_editor_with_draft(ctx: &mut InteractionLoopContext<'_>, draft: &str) -> Result<()> {
    let editor_config = ctx
        .vt_cfg
        .as_ref()
        .map(|config| config.tools.editor.clone())
        .unwrap_or_default();
    if !editor_config.enabled {
        ctx.renderer
            .line(MessageStyle::Warning, "External editor is disabled (`tools.editor.enabled = false`).")?;
        return Ok(());
    }

    let mut temp = tempfile::NamedTempFile::new()?;
    temp.write_all(draft.as_bytes())?;
    temp.flush()?;
    let (_, path) = temp.keep()?;
    let path_for_cleanup = path.clone();
    let launcher = TerminalAppLauncher::new(ctx.config.workspace.clone());
    let launch_config = review_editor_launch_config(&editor_config);
    let result = run_blocking_with_event_loop_suspended(ctx.handle, editor_config.suspend_tui, move || {
        launcher.launch_editor_with_config(Some(path.clone()), launch_config)
    })
    .await;

    let (message_style, message) = match result {
        Ok(_) => {
            let content = fs::read_to_string(&path_for_cleanup)
                .with_context(|| format!("failed to read edited content from {}", path_for_cleanup.display()))?;
            ctx.handle.set_input(content);
            (MessageStyle::Info, "Editor closed. Input updated with edited content.".to_owned())
        }
        Err(err) => (MessageStyle::Error, format!("Failed to launch editor: {err}")),
    };

    if let Err(err) = fs::remove_file(&path_for_cleanup) {
        tracing::debug!(%err, path = %path_for_cleanup.display(), "failed to remove input editor temp file");
    }

    ctx.handle.force_redraw();
    ctx.renderer.line(message_style, &message)?;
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
    write!(stderr, "{text}")?;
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

pub(crate) async fn open_tool_output_scrollback(ctx: &mut InteractionLoopContext<'_>, text: String) -> Result<()> {
    let mouse_capture = ctx
        .vt_cfg
        .as_ref()
        .map(|config| config.ui.fullscreen.mouse_capture)
        .unwrap_or(true);
    let result = run_blocking_with_event_loop_suspended(ctx.handle, true, move || {
        show_tool_output_in_scrollback(&text, mouse_capture)
    })
    .await;
    ctx.handle.force_redraw();
    if let Err(err) = result {
        ctx.renderer
            .line(MessageStyle::Error, &format!("Failed to open tool output in native scrollback: {err}"))?;
    }
    Ok(())
}
