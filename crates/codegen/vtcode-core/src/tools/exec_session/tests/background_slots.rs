use super::*;

#[tokio::test]
#[cfg(unix)]
async fn background_sessions_are_bounded_and_fourth_launch_does_not_spawn() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    for index in 0..MAX_BACKGROUND_PROCESSES {
        manager
            .create_pipe_session_with_sandbox_and_background(
                format!("background-{index}").into(),
                vec!["/bin/sh".to_string(), "-c".to_string(), "sleep 5".to_string()],
                workspace_root.clone(),
                HashMap::new(),
                false,
                true,
            )
            .await?;
    }

    assert_eq!(manager.active_background_processes(), MAX_BACKGROUND_PROCESSES);
    let fourth = manager
        .create_pipe_session_with_sandbox_and_background(
            "background-fourth".to_string().into(),
            vec!["/bin/sh".to_string(), "-c".to_string(), "sleep 5".to_string()],
            workspace_root.clone(),
            HashMap::new(),
            false,
            true,
        )
        .await
        .expect_err("the fourth background launch must be rejected before spawning");
    assert!(fourth.to_string().contains("maximum background process limit"));
    assert_eq!(manager.active_background_processes(), MAX_BACKGROUND_PROCESSES);
    assert_eq!(manager.list_sessions().await.len(), MAX_BACKGROUND_PROCESSES);

    for index in 0..MAX_BACKGROUND_PROCESSES {
        manager.close_session(&format!("background-{index}")).await?;
    }
    Ok(())
}
#[tokio::test]
async fn active_cleanup_preserves_background_sessions() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    manager
        .create_pipe_session(
            "foreground-cleanup".to_string().into(),
            vec!["/bin/sh".to_string(), "-c".to_string(), "sleep 5".to_string()],
            workspace_root.clone(),
            HashMap::new(),
        )
        .await?;
    manager
        .create_pipe_session_with_sandbox_and_background(
            "background-survives-cleanup".to_string().into(),
            vec!["/bin/sh".to_string(), "-c".to_string(), "sleep 5".to_string()],
            workspace_root,
            HashMap::new(),
            false,
            true,
        )
        .await?;

    manager.terminate_active_sessions_async().await?;
    assert!(manager.snapshot_session("foreground-cleanup").await.is_err());
    assert!(manager.snapshot_session("background-survives-cleanup").await?.background);

    manager.close_session("background-survives-cleanup").await?;
    Ok(())
}
#[tokio::test]
#[cfg(unix)]
async fn managed_background_sessions_do_not_consume_raw_background_slots_or_drawer_entries() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    let metadata = manager
        .create_pipe_session_for_managed_background(
            "managed-background".to_string().into(),
            vec!["/bin/sh".to_string(), "-c".to_string(), "sleep 5".to_string()],
            workspace_root,
            HashMap::new(),
        )
        .await?;

    assert!(metadata.background);
    assert_eq!(manager.active_background_processes(), 0);
    assert!(manager.background_session_snapshots().await.is_empty());
    manager.close_session("managed-background").await?;
    Ok(())
}
#[test]
#[cfg(unix)]
fn truncated_repeated_output_keeps_preview_marker() {
    let mut preview = RetainedSessionPreview::default();
    preview.append(&"x".repeat(EXEC_SESSION_PREVIEW_HEAD_BYTES + EXEC_SESSION_PREVIEW_TAIL_BYTES + 1));

    assert!(preview.truncated);
    assert!(preview.render().contains("[output preview truncated]"));
}
#[test]
#[cfg(unix)]
fn retained_preview_batched_tail_keeps_window_content() {
    let mut preview = RetainedSessionPreview::default();
    preview.append(&"h".repeat(EXEC_SESSION_PREVIEW_HEAD_BYTES));
    // Grow the tail past the window but stay below the 2x batch-drain
    // threshold: render must still show only the last window.
    for _ in 0..3 {
        preview.append(&"t".repeat(4096));
    }

    let rendered = preview.render();
    assert!(preview.truncated);
    let tail = rendered
        .rsplit("[output preview truncated]\n")
        .next()
        .expect("truncation marker");
    assert_eq!(tail.len(), EXEC_SESSION_PREVIEW_TAIL_BYTES, "rendered tail must be exactly the last window");
    assert!(tail.bytes().all(|b| b == b't'), "rendered tail must end at the newest bytes");
}

#[tokio::test]
#[cfg(unix)]
async fn in_progress_foreground_sessions_honor_the_cap() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    for index in 0..6 {
        manager
            .create_pipe_session(
                format!("cap-{index}").into(),
                vec!["/bin/sh".to_string(), "-c".to_string(), "sleep 5".to_string()],
                workspace_root.clone(),
                HashMap::new(),
            )
            .await?;
    }

    let capped = manager.in_progress_foreground_exec_sessions(4).await;
    assert_eq!(capped.len(), 4, "cap must truncate the newest-first list");
    assert!(capped.iter().any(|session| session.id.as_str() == "cap-5"), "newest session must survive the cap");
    assert_eq!(manager.in_progress_foreground_exec_sessions(usize::MAX).await.len(), 6);

    for index in 0..6 {
        manager.close_session(&format!("cap-{index}")).await?;
    }
    Ok(())
}
