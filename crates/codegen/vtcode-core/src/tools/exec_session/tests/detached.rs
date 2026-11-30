use super::*;

fn manager_with_sessions() -> (tempfile::TempDir, ExecSessionManager) {
    let temp_dir = tempdir().expect("workspace");
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    (temp_dir, ExecSessionManager::new(workspace_root, pty_sessions))
}

#[tokio::test]
#[cfg(unix)]
async fn detached_foreground_session_publishes_one_completion_with_output() -> anyhow::Result<()> {
    let (_temp_dir, manager) = manager_with_sessions();
    let workspace = canonicalize_workspace(_temp_dir.path());
    let mut completions = manager.subscribe_completion();

    manager
        .create_pipe_session(
            "run-detached-exit".to_string().into(),
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "printf 'first\\n'; sleep 0.05; printf 'second\\n'".to_string(),
            ],
            workspace,
            HashMap::new(),
        )
        .await?;
    manager.enable_detached_observation("run-detached-exit").await;

    let event = timeout(Duration::from_secs(2), completions.recv()).await??;
    assert_eq!(event.session_id.as_str(), "run-detached-exit");
    assert!(!event.background, "a foreground session that yielded must stay foreground in the payload");
    assert!(!event.managed_background);
    assert_eq!(event.exit_code, 0);
    let preview = event.output_preview.expect("captured output preview");
    assert!(preview.contains("first"), "preview: {preview}");
    assert!(preview.contains("second"), "preview: {preview}");

    // Exactly one terminal notice; the at-most-once guard is also exercised
    // by the watcher/handoff race inside `enable_detached_observation`.
    assert!(timeout(Duration::from_millis(100), completions.recv()).await.is_err());
    assert!(manager.drain_detached_progress_updates().is_empty());
    manager.close_session("run-detached-exit").await?;
    Ok(())
}

#[tokio::test]
#[cfg(unix)]
async fn detached_progress_is_non_draining_and_a_later_read_still_gets_output() -> anyhow::Result<()> {
    let (_temp_dir, manager) = manager_with_sessions();
    let workspace = canonicalize_workspace(_temp_dir.path());

    manager
        .create_pipe_session(
            "run-detached-progress".to_string().into(),
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "printf 'first\\n'; sleep 0.4; printf 'second\\n'".to_string(),
            ],
            workspace,
            HashMap::new(),
        )
        .await?;
    manager.enable_detached_observation("run-detached-progress").await;

    let updates = timeout(Duration::from_secs(2), async {
        loop {
            let updates = manager.drain_detached_progress_updates();
            if !updates.is_empty() {
                break updates;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].session_id.as_str(), "run-detached-progress");
    assert!(updates[0].preview.contains("first"), "progress preview: {}", updates[0].preview);
    assert!(manager.drain_detached_progress_updates().is_empty(), "unchanged output must not spam updates");

    // The peek must not consume bytes that a later `write_stdin` poll owns.
    let drained = manager
        .read_session_output("run-detached-progress", true)
        .await?
        .expect("pending output");
    assert!(drained.contains("first"), "drained: {drained}");

    timeout(Duration::from_secs(2), async {
        while manager.is_session_completed("run-detached-progress").await?.is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok::<(), anyhow::Error>(())
    })
    .await??;
    manager.close_session("run-detached-progress").await?;
    Ok(())
}

/// The reported shape: a long command blocks (e.g. on another process's
/// package-cache lock), emits a line while blocked, then unblocks and emits a
/// different line before exiting. Both phases must reach observers without a
/// user-initiated poll — the progress snapshot carries the blocked line, and
/// the terminal notice carries the whole run.
#[tokio::test]
#[cfg(unix)]
async fn blocked_command_publishes_progress_and_terminal_status_without_a_poll() -> anyhow::Result<()> {
    let (_temp_dir, manager) = manager_with_sessions();
    let workspace = canonicalize_workspace(_temp_dir.path());
    let mut completions = manager.subscribe_completion();

    manager
        .create_pipe_session(
            "run-blocked".to_string().into(),
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "printf 'while-blocked\\n'; sleep 0.4; printf 'after-unblock\\n'".to_string(),
            ],
            workspace,
            HashMap::new(),
        )
        .await?;
    manager.enable_detached_observation("run-blocked").await;

    // No read_session_output / write_stdin poll: the watcher's non-draining
    // peek must publish the blocked line on its own.
    let progress = timeout(Duration::from_secs(2), async {
        loop {
            let updates = manager.drain_detached_progress_updates();
            if let Some(update) = updates.into_iter().find(|update| update.session_id.as_str() == "run-blocked") {
                break update.preview;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    assert!(progress.contains("while-blocked"), "live progress: {progress}");
    assert!(
        !progress.contains("after-unblock"),
        "the later line must not leak into the blocked snapshot: {progress}"
    );

    // Still no poll: the watcher must publish the terminal notice with both
    // lines once the child unblocks and exits.
    let event = timeout(Duration::from_secs(2), completions.recv()).await??;
    assert_eq!(event.session_id.as_str(), "run-blocked");
    assert_eq!(event.exit_code, 0);
    let terminal = event.output_preview.expect("captured terminal output");
    assert!(terminal.contains("while-blocked"), "terminal preview: {terminal}");
    assert!(terminal.contains("after-unblock"), "terminal preview: {terminal}");
    manager.close_session("run-blocked").await?;
    Ok(())
}

#[tokio::test]
#[cfg(unix)]
async fn detached_pty_session_publishes_completion_with_output() -> anyhow::Result<()> {
    let (_temp_dir, manager) = manager_with_sessions();
    let workspace = canonicalize_workspace(_temp_dir.path());
    let mut completions = manager.subscribe_completion();

    manager
        .create_pty_session(
            "run-detached-pty".to_string().into(),
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "printf 'pty-output\\n'; sleep 0.05".to_string(),
            ],
            workspace,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            HashMap::new(),
            None,
        )
        .await?;
    manager.enable_detached_observation("run-detached-pty").await;

    let event = timeout(Duration::from_secs(2), completions.recv()).await??;
    assert_eq!(event.session_id.as_str(), "run-detached-pty");
    assert!(!event.background);
    assert_eq!(event.exit_code, 0);
    let preview = event.output_preview.expect("pty output preview");
    assert!(preview.contains("pty-output"), "preview: {preview}");
    manager.close_session("run-detached-pty").await?;
    Ok(())
}

#[tokio::test]
#[cfg(unix)]
async fn detached_preview_redacts_and_strips_controls() -> anyhow::Result<()> {
    let (_temp_dir, manager) = manager_with_sessions();
    let workspace = canonicalize_workspace(_temp_dir.path());
    let mut completions = manager.subscribe_completion();

    manager
        .create_pipe_session(
            "run-detached-redact".to_string().into(),
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "printf '\\033[31mtoken=supersecretvalue\\033[0m\\n'".to_string(),
            ],
            workspace,
            HashMap::new(),
        )
        .await?;
    manager.enable_detached_observation("run-detached-redact").await;

    let event = timeout(Duration::from_secs(2), completions.recv()).await??;
    let preview = event.output_preview.expect("preview");
    assert!(!preview.contains('\u{1b}'));
    assert!(!preview.contains("supersecretvalue"));
    assert!(preview.contains("[REDACTED_SECRET]"));
    manager.close_session("run-detached-redact").await?;
    Ok(())
}
