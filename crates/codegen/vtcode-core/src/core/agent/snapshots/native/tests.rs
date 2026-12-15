use super::*;
use crate::llm::provider::MessageRole;
use tempfile::TempDir;

#[test]
#[cfg(unix)]
fn rewind_lock_acquire_verifies_and_blocks_concurrent_holders() {
    let temp = TempDir::new().expect("tempdir");
    let lock_path = temp.path().join("rewind.lock");

    let first = acquire_verified_rewind_lock(&lock_path).expect("first acquire");
    assert!(
        locked_file_matches_path(&first, &lock_path),
        "a fresh acquisition must cover the current path inode"
    );

    // A live holder blocks other acquirers (WouldBlock), preserving the
    // pre-existing mutual-exclusion behavior.
    let second = acquire_verified_rewind_lock(&lock_path);
    let error = second.expect_err("held lock must block");
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);

    drop(first);
    let third = acquire_verified_rewind_lock(&lock_path).expect("re-acquire after release");
    assert!(locked_file_matches_path(&third, &lock_path));
}

#[test]
#[cfg(unix)]
fn rewind_lock_detects_replaced_path_inode() {
    let temp = TempDir::new().expect("tempdir");
    let lock_path = temp.path().join("rewind.lock");
    fs::write(&lock_path, b"").expect("create lock file");
    let ghost = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("open old inode");

    // The completion path's unlink-while-held replaced the file: the old
    // fd is now a ghost and must not be treated as covering the path.
    fs::remove_file(&lock_path).expect("unlink");
    fs::write(&lock_path, b"").expect("recreate lock file");
    assert!(
        !locked_file_matches_path(&ghost, &lock_path),
        "a ghost fd must not verify against the replaced path"
    );

    // The acquire helper never accepts a ghost: it retries onto the
    // current file even while the ghost is still open.
    let verified = acquire_verified_rewind_lock(&lock_path).expect("acquire onto current inode");
    assert!(locked_file_matches_path(&verified, &lock_path));
}

#[test]
#[cfg(unix)]
fn shell_redirects_only_capture_literal_targets_with_a_known_cwd() {
    let paths = |script: &str| shell_redirect_paths(&serde_json::json!({"cmd": script}));
    assert_eq!(paths("printf 'hello' > hello.py && cat hello.py"), BTreeSet::from([PathBuf::from("hello.py")]));
    assert_eq!(
        paths("cat > 'hello world.py' <<'PY'\nprint('> not-a-path')\nPY"),
        BTreeSet::from([PathBuf::from("hello world.py")])
    );
    assert_eq!(paths("printf hi >> log.txt 2>&1"), BTreeSet::from([PathBuf::from("log.txt")]));
    for script in [
        "cat hello.py",
        "cat < input.txt",
        "printf '> innocent.txt'",
        "echo hi 2>&1",
        "echo hi > $OUTPUT",
        "echo hi > $(pwd)/hello.py",
        "echo hi > ~/hello.py",
        "cd nested && echo hi > hello.py",
        "command cd nested; echo hi > hello.py",
        "eval 'cd nested'; echo hi > hello.py",
        "f() { echo hi > hello.py; }; f",
        "echo hi >",
    ] {
        assert!(paths(script).is_empty(), "must not guess paths for {script}");
    }
}

#[tokio::test]
async fn cancelled_prompt_preparation_never_admits_a_lease_and_a_fresh_prompt_can_start() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let cancellation = tokio_util::sync::CancellationToken::new();
    cancellation.cancel();
    assert!(
        manager
            .begin_prompt_with_cancellation(1, &session, "cancelled", &[], cancellation)
            .await?
            .is_none()
    );
    assert!(!active_map().lock().unwrap().contains_key(&session));
    let lease = manager.begin_prompt(2, &session, "fresh", &[]).await?;
    assert!(active_map().lock().unwrap().contains_key(&session));
    assert!(manager.begin_prompt(3, &session, "must not overlap", &[]).await.is_err());
    drop(lease);
    assert!(!active_map().lock().unwrap().contains_key(&session));
    let _next_lease = manager.begin_prompt(3, &session, "after release", &[]).await?;
    Ok(())
}

#[tokio::test]
#[cfg(unix)]
async fn shell_preimages_respect_ignore_and_workspace_boundaries() -> Result<()> {
    let dir = TempDir::new()?;
    let outside = TempDir::new()?;
    fs::write(dir.path().join(".filesnapignore"), "ignored.txt\n")?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let lease = manager.begin_prompt(1, &session, "create files", &[]).await?;
    let outside_file = outside.path().join("outside.txt");
    let script = format!("echo hi > ignored.txt; echo hi > {}", shell_words::quote(&outside_file.to_string_lossy()));
    declare_prompt_edit(session.clone(), "exec_command".into(), serde_json::json!({"cmd":script})).await?;
    fs::write(dir.path().join("ignored.txt"), "ignored")?;
    fs::write(&outside_file, "outside")?;
    // No input or display text should be mistaken for a shell write.
    declare_prompt_edit(session.clone(), "exec_command".into(), serde_json::json!({"cmd":"cat ignored.txt"})).await?;
    assert!(
        manager
            .load_snapshot_for_session(&session, 1)
            .await?
            .expect("checkpoint")
            .files
            .is_empty()
    );
    drop(lease);
    manager.navigate_prompt(Some(1), RevertScope::Both, &session, &[]).await?;
    assert_eq!(fs::read_to_string(dir.path().join("ignored.txt"))?, "ignored");
    assert_eq!(fs::read_to_string(outside_file)?, "outside");
    let _lease = manager.begin_prompt(2, &session, "next prompt", &[]).await?;
    assert!(
        manager
            .load_snapshot_for_session(&session, 2)
            .await?
            .expect("next checkpoint")
            .files
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
#[cfg(unix)]
async fn shell_creation_rewind_redo_then_rewind_creation_removes_file() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let nested = dir.path().join("nested");
    fs::create_dir(&nested)?;
    let file = nested.join("hello.py");
    let neighbor = dir.path().join("hello.py");
    fs::write(&neighbor, "unrelated existing file")?;
    let original = vec![SessionMessage::new(MessageRole::User, "pwd")];
    let created = vec![SessionMessage::new(MessageRole::User, "add a hello world py")];
    let current = vec![SessionMessage::new(MessageRole::User, "add greetings")];
    let hello = "print(\"Hello, World!\")\n";
    let greetings = "print(\"Hello, Ada!\")\n";

    let lease = manager.begin_prompt(1, &session, "add a hello world py", &original).await?;
    let script = "printf 'print(\"Hello, World!\")\\n' > hello.py && cat hello.py";
    declare_prompt_edit(session.clone(), "exec_command".into(), serde_json::json!({"cmd":script,"workdir":"nested"}))
        .await?;
    let output = tokio::process::Command::new("sh")
        .args(["-c", script])
        .current_dir(&nested)
        .output()
        .await?;
    assert!(output.status.success());
    assert_eq!(fs::read_to_string(&file)?, hello);
    // A subsequent write in the same prompt must retain the first absence.
    declare_prompt_edit(session.clone(), "exec_command".into(), serde_json::json!({"cmd":script,"workdir":"nested"}))
        .await?;
    assert!(
        manager
            .load_snapshot_for_session(&session, 1)
            .await?
            .expect("creation checkpoint")
            .files
            .iter()
            .any(|f| f.path == "nested/hello.py" && f.deleted)
    );
    drop(lease);

    let lease = manager.begin_prompt(2, &session, "add greetings", &created).await?;
    let script = "cat > hello.py <<'PY'\nprint(\"Hello, Ada!\")\nPY";
    declare_prompt_edit(
        session.clone(),
        "unified_exec".into(),
        serde_json::json!({"action":"run","command":script,"working_dir":nested}),
    )
    .await?;
    let output = tokio::process::Command::new("sh")
        .args(["-c", script])
        .current_dir(&nested)
        .output()
        .await?;
    assert!(output.status.success());
    assert_eq!(fs::read_to_string(&file)?, greetings);
    drop(lease);
    // A file never declared or captured must not be swept away by rewind.
    fs::write(dir.path().join("unrelated.txt"), "leave me alone")?;

    let restored = manager.navigate_prompt(Some(2), RevertScope::Both, &session, &current).await?;
    assert_eq!(restored.conversation, created);
    assert_eq!(fs::read_to_string(&file)?, hello);
    let restored = manager
        .navigate_prompt(None, RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(restored.conversation, current);
    assert_eq!(fs::read_to_string(&file)?, greetings);
    let restored = manager
        .navigate_prompt(Some(1), RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(restored.conversation, original);
    assert!(!file.exists());
    assert_eq!(fs::read_to_string(&neighbor)?, "unrelated existing file");
    assert_eq!(fs::read_to_string(dir.path().join("unrelated.txt"))?, "leave me alone");
    let resumed = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let restored = resumed
        .navigate_prompt(None, RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(restored.conversation, current);
    assert_eq!(fs::read_to_string(&file)?, greetings);
    Ok(())
}

#[tokio::test]
async fn native_history_restores_prompt_prefix_binary_assets_and_nested_redo() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let asset = dir.path().join("asset.bin");
    fs::write(&asset, [0, 255, 7])?;
    let original = vec![SessionMessage::new(MessageRole::User, "original")];
    let lease = manager.begin_prompt(1, &session, "first", &original).await?;
    fs::write(&asset, "first result")?;
    drop(lease);
    let second = vec![SessionMessage::new(MessageRole::User, "second")];
    let lease = manager.begin_prompt(2, &session, "second", &second).await?;
    declare_prompt_edit(session.clone(), "write_file".into(), serde_json::json!({"path":".created"})).await?;
    fs::write(dir.path().join(".created"), "second result")?;
    drop(lease);
    let current = vec![SessionMessage::new(MessageRole::User, "current")];
    let restored = manager.navigate_prompt(Some(2), RevertScope::Both, &session, &current).await?;
    assert_eq!(restored.conversation, second);
    assert!(!dir.path().join(".created").exists());
    let restored = manager
        .navigate_prompt(Some(1), RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(restored.conversation, original);
    assert_eq!(fs::read(&asset)?, vec![0, 255, 7]);
    let restored = manager
        .navigate_prompt(None, RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(restored.conversation, second);
    let restored = manager
        .navigate_prompt(None, RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(restored.conversation, current);
    assert_eq!(fs::read_to_string(dir.path().join(".created"))?, "second result");
    assert!(
        manager
            .navigate_prompt(None, RevertScope::Both, &session, &current)
            .await
            .is_err()
    );
    // One jump across both prompts must also reverse later file creation.
    let restored = manager.navigate_prompt(Some(1), RevertScope::Both, &session, &current).await?;
    assert_eq!(restored.conversation, original);
    assert!(!dir.path().join(".created").exists());
    let resumed = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let restored = resumed.navigate_prompt(None, RevertScope::Both, &session, &original).await?;
    assert_eq!(restored.conversation, current);
    Ok(())
}

fn live_recovery_files(workspace: &Path) -> Vec<PathBuf> {
    let storage = workspace.join(".vtcode").join("checkpoints");
    fs::read_dir(&storage)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("turn_recovery_") && name.ends_with(".json"))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn consumed_recovery_records_are_retired_not_leaked() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let original = vec![SessionMessage::new(MessageRole::User, "original")];
    let lease = manager.begin_prompt(1, &session, "first", &original).await?;
    drop(lease);
    let second = vec![SessionMessage::new(MessageRole::User, "second")];
    let lease = manager.begin_prompt(2, &session, "second", &second).await?;
    drop(lease);
    let current = vec![SessionMessage::new(MessageRole::User, "current")];

    assert!(live_recovery_files(dir.path()).is_empty());
    let restored = manager.navigate_prompt(Some(2), RevertScope::Both, &session, &current).await?;
    assert_eq!(live_recovery_files(dir.path()).len(), 1);

    let restored = manager
        .navigate_prompt(None, RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(restored.conversation, current);
    assert!(live_recovery_files(dir.path()).is_empty(), "consumed redo must retire its recovery record");

    // A new rewind followed by a new prompt must also retire the discarded redo.
    let restored = manager.navigate_prompt(Some(2), RevertScope::Both, &session, &current).await?;
    assert_eq!(live_recovery_files(dir.path()).len(), 1);
    let _lease = manager.begin_prompt(3, &session, "third", &restored.conversation).await?;
    assert!(live_recovery_files(dir.path()).is_empty(), "begin_prompt must retire discarded redo records");
    Ok(())
}

#[tokio::test]
async fn recover_pending_fails_closed_without_touching_redo() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let original = vec![SessionMessage::new(MessageRole::User, "original")];
    let lease = manager.begin_prompt(1, &session, "first", &original).await?;
    drop(lease);
    let current = vec![SessionMessage::new(MessageRole::User, "current")];

    // No interrupted rewind: recovery must fail and must not consume redo.
    assert!(manager.recover_pending_rewind(&session).await.is_err());
    let restored = manager.navigate_prompt(Some(1), RevertScope::Both, &session, &current).await?;
    assert!(manager.recover_pending_rewind(&session).await.is_err());
    // Redo is still intact for the completed rewind.
    let redone = manager
        .navigate_prompt(None, RevertScope::Both, &session, &restored.conversation)
        .await?;
    assert_eq!(redone.conversation, current);
    Ok(())
}

#[tokio::test]
async fn complete_session_navigation_trims_active_and_clears_redo() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let storage = dir.path().join(".vtcode").join("checkpoints");
    let session = uuid::Uuid::new_v4().to_string();
    let key: String = session.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    let branch_path = storage.join(format!("branch_{key}.json"));
    let lock_path = storage.join(format!("rewind-{key}.lock"));
    fs::write(&lock_path, b"")?;

    // 20 protected turns plus a redo entry: the completion trim must keep
    // only the newest REWIND_ACTIVE_KEEP actives and drop redo entirely.
    let active: Vec<usize> = (1435..=1454).collect();
    let recovery = Recovery {
        policy: String::new(),
        snapshot: uuid::Uuid::new_v4().to_string(),
        active: vec![1435],
    };
    let recovery_path = recovery_path(&storage, &recovery.snapshot);
    atomic_json(&recovery_path, &serde_json::json!({}))?;
    let state = Navigation {
        active: active.clone(),
        redo: vec![recovery],
        pending: None,
    };
    atomic_json(&branch_path, &state)?;

    manager.complete_session_navigation(&session).await?;

    let saved: Navigation = serde_json::from_slice(&fs::read(&branch_path)?)?;
    assert_eq!(
        saved.active,
        active[active.len() - REWIND_ACTIVE_KEEP..].to_vec(),
        "only the newest rewind window stays pinned"
    );
    assert!(saved.redo.is_empty(), "completion must clear redo");
    assert!(saved.pending.is_none());
    assert!(!lock_path.exists(), "completion must reclaim the session lock file");
    assert!(!recovery_path.exists(), "completion must retire redo recovery records");
    Ok(())
}

#[tokio::test]
async fn sequential_sessions_keep_disjoint_records_and_rewind_points() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session_a = "session-a";
    let session_b = "session-b";
    let lease_a = manager.begin_prompt(1, session_a, "first a", &[]).await?;
    drop(lease_a);
    let lease_b = manager.begin_prompt(1, session_b, "first b", &[]).await?;
    drop(lease_b);
    // Same turn number, disjoint records with asymmetric owners.
    let stored_a = manager.load_snapshot_for_session(session_a, 1).await?.expect("a1");
    let stored_b = manager.load_snapshot_for_session(session_b, 1).await?.expect("b1");
    assert_eq!(stored_a.metadata.session_id.as_deref(), Some(session_a));
    assert_eq!(stored_b.metadata.session_id.as_deref(), Some(session_b));
    assert_ne!(stored_a.metadata.description, stored_b.metadata.description);
    // Rewind points stay session-local.
    assert_eq!(manager.rewind_points(session_a).await?.len(), 1);
    assert_eq!(manager.rewind_points(session_b).await?.len(), 1);
    // Per-session numbering advances independently.
    assert_eq!(manager.next_turn_number(session_a)?, 2);
    assert_eq!(manager.next_turn_number(session_b)?, 2);
    Ok(())
}

#[tokio::test]
async fn concurrent_sessions_begin_overlapping_turns_without_contention() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    // Hold A's whole-turn lease while B begins: different sessions must not
    // block each other (the pre-scoping workspace lock denied this).
    let lease_a = manager.begin_prompt(1, "session-a", "first a", &[]).await?;
    let lease_b = manager.begin_prompt(1, "session-b", "first b", &[]).await?;
    // Same-session overlap still fails closed while its lease is held.
    let err = manager
        .begin_prompt(2, "session-a", "must not overlap", &[])
        .await
        .expect_err("a second turn in the same session must fail while its lease is held");
    assert!(format!("{err:#}").contains("Another turn is using this session"), "unexpected error: {err:#}");
    drop(lease_a);
    drop(lease_b);
    // Both records survived with their own owners.
    let stored_a = manager.load_snapshot_for_session("session-a", 1).await?.expect("a1");
    let stored_b = manager.load_snapshot_for_session("session-b", 1).await?.expect("b1");
    assert_ne!(stored_a.metadata.description, stored_b.metadata.description);
    // And the session frees up once its lease drops.
    let _lease = manager.begin_prompt(2, "session-a", "after release", &[]).await?;
    Ok(())
}

#[tokio::test]
async fn rewind_waits_for_own_session_turn_but_not_others() -> Result<()> {
    let dir = TempDir::new()?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    fs::write(dir.path().join("file.txt"), "v1")?;
    let lease_a = manager.begin_prompt(1, "session-a", "first a", &[]).await?;
    // Own-session rewind is refused while the turn runs.
    let err = manager
        .navigate_prompt(Some(1), RevertScope::Both, "session-a", &[])
        .await
        .map(|_| ())
        .expect_err("own-session rewind must wait for the turn");
    assert!(format!("{err:#}").contains("Wait for the current turn to finish"), "unexpected error: {err:#}");
    // Another session's rewind is not blocked by A's lease: it gets past the
    // lock and fails only because turn 1 is not on its (empty) branch.
    let err = manager
        .navigate_prompt(Some(1), RevertScope::Both, "session-b", &[])
        .await
        .map(|_| ())
        .expect_err("unknown turn must fail");
    assert!(format!("{err:#}").contains("not on this branch"), "unexpected error: {err:#}");
    drop(lease_a);
    // Once the turn settles, the own-session rewind proceeds.
    manager.navigate_prompt(Some(1), RevertScope::Both, "session-a", &[]).await?;
    Ok(())
}

#[tokio::test]
async fn oversized_untracked_file_proceeds_with_recorded_exclusions() -> Result<()> {
    let dir = TempDir::new()?;
    // One byte over the filesnap recency size bound, untracked and
    // undeclared, so the turn-start scan must drop it.
    let big = vec![0u8; filesnap::ScanLimits::default().max_file_bytes as usize + 1];
    fs::write(dir.path().join("demo.mov"), &big)?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    // The turn proceeds instead of failing closed ...
    let lease = manager
        .begin_prompt(1, &session, "prompt with an uncapturable file nearby", &[])
        .await?;
    // ... and the exclusions ride the lease for the turn-start warning.
    let skipped = lease.skipped_paths().expect("lease must carry the exclusions");
    assert_eq!(skipped.total, 1);
    assert_eq!(skipped.sample.len(), 1);
    assert!(skipped.sample[0].path.ends_with("demo.mov"), "lease must name the path: {skipped:?}");
    // ... and the persisted record for a later rewind.
    let stored = manager
        .load_snapshot_for_session(&session, 1)
        .await?
        .expect("checkpoint record");
    let recorded = stored.metadata.skipped_paths.expect("record must carry the exclusions");
    assert_eq!(recorded.total, 1);
    assert!(recorded.sample[0].path.ends_with("demo.mov"), "record must name the path: {recorded:?}");
    drop(lease);
    // Ignoring the file restores a clean capture on the same fixture.
    fs::write(dir.path().join(".filesnapignore"), "demo.mov\n")?;
    let clean = manager.begin_prompt(2, &session, "retry after ignoring the file", &[]).await?;
    assert!(clean.skipped_paths().is_none(), "ignored file must not leave exclusions");
    Ok(())
}

#[tokio::test]
#[cfg(unix)]
async fn workspace_internal_symlinks_are_not_reported_but_escapes_are() -> Result<()> {
    let dir = TempDir::new()?;
    let real = dir.path().join("real");
    fs::create_dir(&real)?;
    fs::write(real.join("file.txt"), "content")?;
    std::os::unix::fs::symlink("real", dir.path().join("bridge"))?;
    let outside = TempDir::new()?;
    fs::write(outside.path().join("secret.txt"), "secret")?;
    std::os::unix::fs::symlink(outside.path().join("secret.txt"), dir.path().join("escape"))?;
    std::os::unix::fs::symlink("missing-target", dir.path().join("broken"))?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let lease = manager.begin_prompt(1, &session, "symlink coverage", &[]).await?;
    let skipped = lease.skipped_paths().expect("escaping and broken links must stay reported");
    assert_eq!(skipped.total, 2, "{skipped:?}");
    assert!(
        skipped.sample.iter().any(|entry| entry.path.ends_with("escape")),
        "escaping link must be named: {skipped:?}"
    );
    assert!(
        skipped.sample.iter().any(|entry| entry.path.ends_with("broken")),
        "broken link must be named: {skipped:?}"
    );
    assert!(
        skipped.sample.iter().all(|entry| !entry.path.ends_with("bridge")),
        "workspace-internal link must be suppressed: {skipped:?}"
    );
    drop(lease);
    let stored = manager
        .load_snapshot_for_session(&session, 1)
        .await?
        .expect("checkpoint record");
    let recorded = stored.metadata.skipped_paths.expect("record must carry the exclusions");
    assert_eq!(recorded.total, 2, "{recorded:?}");
    assert!(
        recorded.sample.iter().all(|entry| !entry.path.ends_with("bridge")),
        "record must not carry the internal link: {recorded:?}"
    );
    Ok(())
}

#[test]
#[cfg(unix)]
fn covered_symlink_suppression_keeps_unsampled_drops_actionable() {
    let dir = TempDir::new().expect("tempdir");
    let workspace = canonicalize(dir.path()).expect("canonical workspace");
    let link = workspace.join("bridge");
    std::os::unix::fs::symlink(".", &link).expect("symlink");
    let mut stats = filesnap::CheckpointStats {
        dropped: 4,
        sample: vec![(link, filesnap::DropReason::NotARegularFile)],
        ..filesnap::CheckpointStats::default()
    };
    suppress_covered_symlink_drops(&workspace, &mut stats);
    assert_eq!(stats.dropped, 4, "unsampled drops must keep the report intact");
    assert_eq!(stats.sample.len(), 1, "the sampled link must stay named");
}

#[test]
fn skipped_paths_summary_names_sample_and_overflow() {
    let full = SnapshotSkippedPaths {
        total: 2,
        sample: vec![
            SnapshotSkippedPath {
                path: "a.mov".to_string(),
                reason: "larger than the 16 MiB snapshot size limit".to_string(),
            },
            SnapshotSkippedPath {
                path: "b.sock".to_string(),
                reason: "not a regular file".to_string(),
            },
        ],
    };
    assert_eq!(
        full.summary(),
        "2 paths (a.mov (larger than the 16 MiB snapshot size limit), b.sock (not a regular file))"
    );
    let truncated = SnapshotSkippedPaths {
        total: 5,
        sample: vec![SnapshotSkippedPath {
            path: "a.mov".to_string(),
            reason: "unreadable".to_string(),
        }],
    };
    assert_eq!(truncated.summary(), "5 paths (a.mov (unreadable), and 4 more)");
    let singular = SnapshotSkippedPaths { total: 1, sample: Vec::new() };
    assert_eq!(singular.summary(), "1 path");
    assert!(SnapshotSkippedPaths { total: 0, sample: Vec::new() }.is_empty());
}

#[tokio::test]
async fn rewind_carries_destination_exclusions_but_rescue_stays_clean() -> Result<()> {
    let dir = TempDir::new()?;
    let big = vec![0u8; filesnap::ScanLimits::default().max_file_bytes as usize + 1];
    fs::write(dir.path().join("demo.mov"), &big)?;
    fs::write(dir.path().join("file.txt"), "v1")?;
    let manager = SnapshotManager::new(SnapshotConfig::new(dir.path().into()))?;
    let session = uuid::Uuid::new_v4().to_string();
    let lease = manager.begin_prompt(1, &session, "first", &[]).await?;
    drop(lease);
    // The rewind target keeps its exclusions so the restore warning fires ...
    let restored = manager.navigate_prompt(Some(1), RevertScope::Both, &session, &[]).await?;
    let skipped = restored.metadata.skipped_paths.expect("destination exclusions must survive");
    assert_eq!(skipped.total, 1);
    // ... while the rescue record captured for redo stays clean: its explicit
    // file list was captured fail-closed, so cloned exclusions would cry wolf.
    let redone = manager.navigate_prompt(None, RevertScope::Both, &session, &[]).await?;
    assert!(
        redone.metadata.skipped_paths.is_none(),
        "rescue record must not inherit exclusions: {:?}",
        redone.metadata.skipped_paths
    );
    Ok(())
}
