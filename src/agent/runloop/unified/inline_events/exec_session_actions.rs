//! Actions on exec sessions. The idle interaction loop and the live action lane
//! share them, so a click does the same thing whether or not a turn runs.

use anyhow::Result;
use vtcode_core::tools::exec_session::{BackgroundShortcutResult, ExecSessionManager, ExecSessionUiSnapshot};
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{ExecSessionAction, InlineHandle};

/// Report what a request to background the foreground command did.
pub(crate) fn show_background_result(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    result: BackgroundShortcutResult,
) -> Result<()> {
    match result {
        BackgroundShortcutResult::Requested => {
            handle.show_local_agents();
            Ok(())
        }
        BackgroundShortcutResult::AtCapacity => renderer.line(
            MessageStyle::Warning,
            "Cannot background the foreground process: the runtime already has three live background processes. Wait for or close one first.",
        ),
    }
}

/// Escape hatch: force-stop foreground exec sessions so a stuck PTY
/// cannot keep the runloop loading and the composer locked. Background
/// sessions are user-owned and stay untouched — unless the outstanding
/// stop was forced ("stop means stop"), which tears down every session.
pub(crate) async fn force_cancel(
    renderer: &mut AnsiRenderer,
    registry: Option<&ToolRegistry>,
    exec_sessions: Option<&ExecSessionManager>,
    forced: bool,
) -> Result<()> {
    renderer.line(
        MessageStyle::Status,
        if forced {
            "Force-cancelling exec sessions..."
        } else {
            "Force-cancelling foreground exec sessions..."
        },
    )?;
    // Prefer the registry-owned path so force-cancelled mutating sessions
    // retire their verification boundary instead of stranding it. The
    // manager-direct path is the fallback when no registry is wired; it
    // cannot observe verification bookkeeping.
    let (stopped, closed, failed) = if let Some(registry) = registry {
        if forced {
            registry.force_cancel_all_sessions_and_observe_cleanup().await
        } else {
            registry.force_cancel_foreground_sessions_and_observe_cleanup().await
        }
    } else if let Some(exec_sessions) = exec_sessions {
        if forced {
            exec_sessions.force_cancel_all_sessions().await
        } else {
            exec_sessions.force_cancel_foreground_sessions().await
        }
    } else {
        return renderer.line(MessageStyle::Warning, "No exec session manager is available to force-cancel.");
    };
    if stopped + closed + failed == 0 {
        renderer.line(MessageStyle::Info, "No foreground exec sessions to force-cancel.")?;
    } else {
        let mut parts = Vec::new();
        if stopped > 0 {
            parts.push(format!("{stopped} force-terminated"));
        }
        if closed > 0 {
            parts.push(format!("{closed} closed"));
        }
        if failed > 0 {
            parts.push(format!("{failed} failed"));
        }
        let style = if failed > 0 {
            MessageStyle::Warning
        } else {
            MessageStyle::Info
        };
        renderer.line(style, &format!("Force-cancel complete: {}.", parts.join(", ")))?;
    }
    Ok(())
}

/// Run one action of the local agents drawer on an exec session.
pub(crate) async fn run(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    exec_sessions: Option<&ExecSessionManager>,
    session_id: &str,
    action: ExecSessionAction,
) -> Result<()> {
    let Some(exec_sessions) = exec_sessions else {
        return renderer.line(MessageStyle::Error, "Exec session manager is not available.");
    };

    handle.hide_local_agents();
    match action {
        ExecSessionAction::Inspect => {
            let snapshot = match exec_sessions.background_session_snapshot(session_id).await {
                Ok(snapshot) => snapshot,
                Err(error) => return render_error(renderer, session_id, action, &error),
            };
            render_inspection(renderer, &snapshot)?;
        }
        ExecSessionAction::Preview => {
            let snapshot = match exec_sessions.background_session_snapshot(session_id).await {
                Ok(snapshot) => snapshot,
                Err(error) => return render_error(renderer, session_id, action, &error),
            };
            handle.show_modal(
                format!("Exec session {}", snapshot.metadata.id.as_str()),
                exec_session_modal_lines(&snapshot),
                None,
            );
        }
        ExecSessionAction::GracefulTerminate => {
            // Coordinate with the runloop's live backend state before
            // signalling. Terminating an already-exited session is a
            // no-op kill that would misreport as a fresh termination;
            // surface the truthful `exited (code)` status instead and
            // retain the preview for inspection. `is_session_completed`
            // also clears focus/pending promotion so the composer stops
            // routing input to a dead session.
            match exec_sessions.is_session_completed(session_id).await {
                Ok(Some(code)) => {
                    let _ = exec_sessions.background_session_snapshot(session_id).await;
                    renderer.line(
                            MessageStyle::Info,
                            &format!(
                                "Exec session {session_id} already exited ({code}); output retained. Use ForceTerminateOrClose to close it."
                            ),
                        )?;
                }
                Ok(None) => {
                    if let Err(error) = exec_sessions.terminate_session(session_id).await {
                        return render_error(renderer, session_id, action, &error);
                    }
                    // Peek the retained preview so the drawer/inspect path
                    // shows output captured up to termination.
                    let _ = exec_sessions.background_session_snapshot(session_id).await;
                    renderer.line(
                        MessageStyle::Info,
                        &format!("Requested graceful termination for exec session {session_id}."),
                    )?;
                }
                Err(error) => return render_error(renderer, session_id, action, &error),
            }
        }
        ExecSessionAction::ForceTerminateOrClose => {
            let already_exited = match exec_sessions.force_terminate_or_close(session_id).await {
                Ok(already_exited) => already_exited,
                Err(error) => return render_error(renderer, session_id, action, &error),
            };
            let message = if already_exited {
                format!("Closed completed exec session {session_id}.")
            } else {
                format!("Force-terminated exec session {session_id}; it remains visible until closed.")
            };
            renderer.line(MessageStyle::Info, &message)?;
        }
        ExecSessionAction::Focus => {
            if exec_sessions.focused_session_id().as_deref() == Some(session_id) {
                exec_sessions.clear_focused_session();
                renderer.line(
                    MessageStyle::Info,
                    &format!("Unfocused exec session {session_id}; submitted lines return to the composer."),
                )?;
            } else {
                if let Err(error) = exec_sessions.focus_background_session(session_id).await {
                    return render_error(renderer, session_id, action, &error);
                }
                renderer.line(
                    MessageStyle::Info,
                    &format!("Focused exec session {session_id}; submitted lines go to its stdin."),
                )?;
            }
        }
    }

    Ok(())
}

fn render_error(
    renderer: &mut AnsiRenderer,
    session_id: &str,
    action: ExecSessionAction,
    error: &anyhow::Error,
) -> Result<()> {
    // Session-891943: the only debug ERROR was a UI action on an already
    // exited session whose result was recorded. Log the action and cause
    // chain so a missing session is not mistaken for a lost verifier
    // result, and tell the user to reuse recorded output.
    tracing::warn!(
        session_id = %session_id,
        action = ?action,
        error = %format!("{error:#}"),
        "exec session action failed"
    );
    renderer.line(
            MessageStyle::Error,
            &format!(
                "Exec session {session_id} action {action:?} failed: {error:#}. If its command already exited, reuse the recorded output instead of rerunning."
            ),
        )
}

fn render_inspection(renderer: &mut AnsiRenderer, snapshot: &ExecSessionUiSnapshot) -> Result<()> {
    let metadata = &snapshot.metadata;
    renderer
        .line(MessageStyle::Info, &format!("Exec session {}: {}", metadata.id.as_str(), metadata.command_label()))?;
    renderer.line(
        MessageStyle::Output,
        &format!(
            "Status: {} · cwd {} · pid {}",
            metadata.status_label(),
            metadata.working_dir.as_deref().unwrap_or("unknown"),
            metadata.child_pid.map_or_else(|| "-".to_string(), |pid| pid.to_string())
        ),
    )?;
    for line in bounded_preview_or_placeholder(&snapshot.preview).lines() {
        renderer.line(MessageStyle::Output, line)?;
    }
    Ok(())
}

fn bounded_preview_or_placeholder(preview: &str) -> &str {
    if preview.trim().is_empty() {
        "(no output yet)"
    } else {
        preview
    }
}

fn exec_session_modal_lines(snapshot: &ExecSessionUiSnapshot) -> Vec<String> {
    let metadata = &snapshot.metadata;
    vec![
        format!("Command: {}", metadata.command_label()),
        format!("Status: {}", metadata.status_label()),
        format!("Working dir: {}", metadata.working_dir.as_deref().unwrap_or("unknown")),
        format!("PID: {}", metadata.child_pid.map_or_else(|| "-".to_string(), |pid| pid.to_string())),
        format!("Preview:\n{}", bounded_preview_or_placeholder(&snapshot.preview)),
    ]
}
