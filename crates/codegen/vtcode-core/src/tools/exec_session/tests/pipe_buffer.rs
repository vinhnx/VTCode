use super::*;

#[tokio::test]
#[cfg(unix)]
async fn pipe_session_drain_clears_so_old_output_does_not_reappear() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    manager
        .create_pipe_session(
            "drain-clear".to_string().into(),
            vec!["/bin/sh".to_string(), "-c".to_string(), "printf hello".to_string()],
            workspace_root,
            HashMap::new(),
        )
        .await?;

    let mut activity_rx = manager
        .activity_receiver("drain-clear")
        .await?
        .expect("pipe sessions should expose activity receiver");

    timeout(Duration::from_secs(2), activity_rx.changed()).await??;
    let drained = manager
        .read_session_output("drain-clear", true)
        .await?
        .expect("should drain hello");
    assert!(drained.contains("hello"));

    let stale = manager.read_session_output("drain-clear", true).await?;
    assert!(stale.is_none(), "drained output must not reappear: {stale:?}");

    manager.close_session("drain-clear").await?;
    Ok(())
}
#[tokio::test]
#[cfg(unix)]
async fn pipe_session_returns_new_output_after_drain() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    manager
        .create_pipe_session(
            "drain-resume".to_string().into(),
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "printf one; sleep 1; printf two".to_string(),
            ],
            workspace_root,
            HashMap::new(),
        )
        .await?;

    let mut activity_rx = manager
        .activity_receiver("drain-resume")
        .await?
        .expect("pipe sessions should expose activity receiver");

    timeout(Duration::from_secs(2), activity_rx.changed()).await??;
    let _first = manager.read_session_output("drain-resume", true).await?;

    timeout(Duration::from_secs(3), activity_rx.changed()).await??;
    let second = manager
        .read_session_output("drain-resume", true)
        .await?
        .expect("should drain post-drain output");
    assert!(second.contains("two"), "output produced after a drain must still be returned: {second:?}");

    manager.close_session("drain-resume").await?;
    Ok(())
}
#[tokio::test]
async fn pipe_output_buffer_peek_is_idempotent_and_non_consuming() {
    let buffer = super::super::PipeOutputBuffer::default();
    buffer.append("hello", 5).await;

    let first = buffer.peek_pending().await;
    let second = buffer.peek_pending().await;
    assert_eq!(first, second);
    assert_eq!(first, Some("hello".to_string()));
}
#[tokio::test]
async fn pipe_output_buffer_drain_returns_exactly_once() {
    let buffer = super::super::PipeOutputBuffer::default();
    buffer.append("hello", 5).await;

    let first = buffer.drain_pending().await;
    let second = buffer.drain_pending().await;
    assert_eq!(first, Some("hello".to_string()));
    assert_eq!(second, None);
}
#[tokio::test]
async fn pipe_output_buffer_drain_clears_internal_pending_length() {
    let buffer = super::super::PipeOutputBuffer::default();
    buffer.append("hello", 5).await;

    buffer.drain_pending().await;
    let peek: Option<String> = buffer.peek_pending().await;
    assert!(peek.is_none(), "buffer must be empty after drain: {peek:?}");
}
#[tokio::test]
async fn pipe_output_buffer_append_after_drain_returns_only_fresh_output() {
    let buffer = super::super::PipeOutputBuffer::default();
    buffer.append("first", 5).await;
    buffer.drain_pending().await;

    buffer.append("second", 6).await;
    let output = buffer.peek_pending().await;
    assert_eq!(output, Some("second".to_string()));
}
#[tokio::test]
async fn pipe_output_buffer_batched_tail_drain_keeps_preview_window() {
    let buffer = super::super::PipeOutputBuffer::default();
    let head = "h".repeat(super::super::PIPE_OUTPUT_HEAD_BYTES);
    buffer.append(&head, head.len()).await;
    // Grow the tail past the window in small chunks that stay below the
    // 2x batch threshold, so no drain runs yet; the preview must still
    // slice exactly the last window.
    for _ in 0..3 {
        let chunk = "t".repeat(4096);
        buffer.append(&chunk, chunk.len()).await;
    }
    // The preview tail segment (after the truncation marker) must be
    // exactly the last window, even though the stored tail is longer.
    let preview = buffer.peek_pending().await.expect("bounded preview");
    let tail = preview
        .rsplit("[output preview truncated]\n")
        .next()
        .expect("truncation marker");
    assert_eq!(tail.len(), super::super::PIPE_OUTPUT_TAIL_BYTES, "preview tail must be exactly the last window");
    assert!(tail.bytes().all(|b| b == b't'), "preview tail must end at the newest bytes");

    // Crossing twice the window triggers the batched drain; the visible
    // window content must not change.
    let more = "t".repeat(8192);
    buffer.append(&more, more.len()).await;
    let preview = buffer.peek_pending().await.expect("preview after batch drain");
    let tail = preview
        .rsplit("[output preview truncated]\n")
        .next()
        .expect("truncation marker");
    assert_eq!(tail.len(), super::super::PIPE_OUTPUT_TAIL_BYTES);
    assert!(tail.bytes().all(|b| b == b't'));
}

#[tokio::test]
async fn pipe_output_buffer_bounds_preview_and_tracks_total_bytes() {
    let buffer = super::super::PipeOutputBuffer::default();
    let chunk = "x".repeat(super::super::PIPE_OUTPUT_HEAD_BYTES * 4);
    buffer.append(&chunk, chunk.len()).await;

    let preview = buffer.peek_pending().await.expect("bounded preview");
    assert!(preview.len() <= super::super::PIPE_OUTPUT_HEAD_BYTES * 3);
    let (total_bytes, truncated) = buffer.stats().await;
    assert_eq!(total_bytes, chunk.len() as u64);
    assert!(truncated);
}
/// Close must not deadlock or panic when a reader still holds
/// `output_read_lock` past `EXEC_SESSION_OUTPUT_READ_LOCK_TIMEOUT`.
/// Post-close reads must fail with a normal error, not a panic.
#[tokio::test]
async fn close_proceeds_cleanly_when_output_read_lock_is_held() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    manager
        .create_pipe_session(
            "lock-race".to_string().into(),
            vec!["/bin/sh".to_string(), "-c".to_string(), "printf hello".to_string()],
            workspace_root,
            HashMap::new(),
        )
        .await?;

    let record = manager.session_record("lock-race").await?;
    let _held = record.output_read_lock.lock().await;

    // Close waits at most EXEC_SESSION_OUTPUT_READ_LOCK_TIMEOUT (1s) for
    // the lock, then proceeds; bound the whole call so a hang fails fast.
    let closed = timeout(Duration::from_secs(5), manager.close_session("lock-race")).await;
    let session = closed
        .expect("close_session must finish while the read lock is held")
        .expect("close_session must succeed after the lock acquire timeout");
    assert_eq!(session.id.as_str(), "lock-race");

    drop(_held);

    let after = manager.read_session_output("lock-race", true).await;
    assert!(after.is_err(), "post-close read must be a clean error, got {after:?}");
    Ok(())
}

#[tokio::test]
#[cfg(unix)]
async fn pipe_output_keeps_multibyte_characters_split_across_reads() -> anyhow::Result<()> {
    let temp_dir = tempdir()?;
    let workspace_root = canonicalize_workspace(temp_dir.path());
    let pty_sessions = PtySessionManager::new(workspace_root.clone(), PtyConfig::default());
    let manager = ExecSessionManager::new(workspace_root.clone(), pty_sessions);

    // `世` is E4 B8 96: write its first two bytes, pause so they arrive as their
    // own read, then the rest followed by `界` (E7 95 8C).
    manager
        .create_pipe_session(
            "utf8-split".to_string().into(),
            vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "printf '\\344\\270'; sleep 0.3; printf '\\226\\347\\225\\214\\n'".to_string(),
            ],
            workspace_root,
            HashMap::new(),
        )
        .await?;

    let mut collected = String::new();
    for _ in 0..40 {
        if let Some(chunk) = manager.read_session_output("utf8-split", true).await? {
            collected.push_str(&chunk);
        }
        if collected.contains('\n') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(collected.contains("世界"), "split character must decode intact: {collected:?}");
    assert!(!collected.contains('\u{FFFD}'), "no replacement characters: {collected:?}");

    manager.close_session("utf8-split").await?;
    Ok(())
}
