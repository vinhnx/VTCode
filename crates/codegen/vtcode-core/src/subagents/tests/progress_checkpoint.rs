//! A running child's transcript reaches its archive before the run ends.

use super::*;
use crate::core::threads::{ThreadBootstrap, ThreadManager};
use crate::llm::provider::Message;
use crate::utils::session_archive::{
    SessionArchive, SessionArchiveMetadata, clear_sessions_dir_override_for_tests, override_sessions_dir_for_tests,
};

async fn archived_text(archive: &SessionArchive) -> String {
    match load_session_listing(archive.path()).await {
        Ok(listing) => serde_json::to_string(&listing.snapshot.messages).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

#[tokio::test]
#[serial_test::serial(session_dir_override)]
async fn running_child_transcript_is_checkpointed_before_the_run_ends() {
    let sessions = TempDir::new().expect("sessions dir");
    override_sessions_dir_for_tests(sessions.path());
    let metadata = SessionArchiveMetadata::new("workspace", "/workspace", "model", "provider", "theme", "medium");
    let archive = SessionArchive::new_with_identifier(metadata, "child-progress".to_string())
        .await
        .expect("archive");
    let thread = ThreadManager::new().start_thread_with_identifier("child-progress", ThreadBootstrap::new(None));

    let release = Arc::new(Notify::new());
    let run = {
        let thread = thread.clone();
        let release = Arc::clone(&release);
        Box::pin(async move {
            thread.replace_messages(vec![
                Message::user("inspect the asymmetric module".to_string()),
                Message::assistant("first finding: mid-run".to_string()),
            ]);
            // The run stays live until the observer has seen the checkpoint.
            release.notified().await;
            thread.append_message(Message::assistant("final answer".to_string()));
            "finished"
        })
    };
    let observer = async {
        let seen = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let text = archived_text(&archive).await;
                if text.contains("first finding: mid-run") {
                    return text;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("checkpoint landed while the run was live");
        release.notify_one();
        seen
    };

    let (output, mid_run) =
        tokio::join!(run_with_progress_checkpoints(run, &archive, &thread, Duration::from_millis(10)), observer);

    assert_eq!(output, "finished");
    assert!(mid_run.contains("inspect the asymmetric module"));
    assert!(!mid_run.contains("final answer"), "the checkpoint predates the run's end");
    clear_sessions_dir_override_for_tests();
}

#[tokio::test]
#[serial_test::serial(session_dir_override)]
async fn unchanged_history_is_not_rewritten() {
    let sessions = TempDir::new().expect("sessions dir");
    override_sessions_dir_for_tests(sessions.path());
    let metadata = SessionArchiveMetadata::new("workspace", "/workspace", "model", "provider", "theme", "medium");
    let archive = SessionArchive::new_with_identifier(metadata, "child-idle".to_string())
        .await
        .expect("archive");
    let thread = ThreadManager::new().start_thread_with_identifier(
        "child-idle",
        ThreadBootstrap::new(None).with_messages(vec![Message::user("bootstrap only".to_string())]),
    );

    let before = archived_text(&archive).await;
    // The run spans many ticks without publishing new history.
    let run = Box::pin(tokio::time::sleep(Duration::from_millis(80)));
    run_with_progress_checkpoints(run, &archive, &thread, Duration::from_millis(5)).await;

    let after = archived_text(&archive).await;
    assert!(!after.contains("bootstrap only"), "no new history means no checkpoint write");
    assert_eq!(after, before);
    clear_sessions_dir_override_for_tests();
}

#[tokio::test]
#[serial_test::serial(session_dir_override)]
async fn checkpoints_keep_full_history_once_and_a_bounded_recent_tail() {
    let sessions = TempDir::new().expect("sessions dir");
    override_sessions_dir_for_tests(sessions.path());
    let metadata = SessionArchiveMetadata::new("workspace", "/workspace", "model", "provider", "theme", "medium");
    let archive = SessionArchive::new_with_identifier(metadata, "child-long".to_string())
        .await
        .expect("archive");
    let thread = ThreadManager::new().start_thread_with_identifier("child-long", ThreadBootstrap::new(None));
    let total = SUBAGENT_PROGRESS_RECENT_MESSAGES * 3 + 1;

    let run = {
        let thread = thread.clone();
        Box::pin(async move {
            thread.replace_messages((0..total).map(|i| Message::assistant(format!("step {i}"))).collect());
            tokio::time::sleep(Duration::from_millis(80)).await;
        })
    };
    run_with_progress_checkpoints(run, &archive, &thread, Duration::from_millis(10)).await;

    let listing = load_session_listing(archive.path()).await.expect("checkpoint written");
    assert_eq!(listing.snapshot.messages.len(), total, "the full history is kept");
    assert_eq!(listing.snapshot.total_messages, total);
    let progress = listing.snapshot.progress.expect("progress block");
    assert_eq!(progress.recent_messages.len(), SUBAGENT_PROGRESS_RECENT_MESSAGES);
    let newest = serde_json::to_string(&progress.recent_messages).expect("serialize tail");
    assert!(newest.contains(&format!("step {}", total - 1)));
    assert!(!newest.contains("\"step 0\""), "the tail holds only the newest messages");
    clear_sessions_dir_override_for_tests();
}
