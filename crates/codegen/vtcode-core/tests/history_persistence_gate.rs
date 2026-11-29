#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
//! Regression: `history.persistence = "none"` disables history file writes.
//!
//! Lives in an integration test (separate process) because the persistence
//! flag is process-global state; flipping it in a lib unit test would race
//! with unrelated tests in the same binary.

use chrono::Utc;
use tempfile::TempDir;
use vtcode_core::config::{HistoryPersistence, VTCodeConfig};
use vtcode_core::context::{HistoryFileManager, HistoryMessage};
use vtcode_core::utils::session_archive::{apply_session_history_config_from_vtcode, history_persistence_enabled};

fn sample_messages() -> Vec<HistoryMessage> {
    vec![HistoryMessage {
        turn: 1,
        role: "user".to_string(),
        content: "hello".to_string(),
        tool_call_id: None,
        tool_name: None,
        timestamp: Utc::now(),
    }]
}

fn config_with_persistence(persistence: HistoryPersistence) -> VTCodeConfig {
    let mut cfg = VTCodeConfig::default();
    cfg.history.persistence = persistence;
    cfg
}

#[tokio::test]
async fn history_persistence_none_disables_history_file_writes() {
    let temp = TempDir::new().unwrap();

    apply_session_history_config_from_vtcode(&config_with_persistence(HistoryPersistence::None));
    assert!(!history_persistence_enabled());

    let mut manager = HistoryFileManager::new(temp.path(), "gate_session_sync");
    let sync_result = manager.write_history_sync(&sample_messages(), 1, "test", &[], &[]);
    assert!(sync_result.is_err(), "sync write must fail when persistence is none");

    let mut manager = HistoryFileManager::new(temp.path(), "gate_session_async");
    let async_result = manager.write_history(&sample_messages(), 1, "test", &[], &[]).await;
    assert!(async_result.is_err(), "async write must fail when persistence is none");

    assert!(
        !temp.path().join(".vtcode/history").exists(),
        "no history directory may be created when persistence is none"
    );

    apply_session_history_config_from_vtcode(&config_with_persistence(HistoryPersistence::File));
    assert!(history_persistence_enabled());

    let mut manager = HistoryFileManager::new(temp.path(), "gate_session_restored");
    let restored = manager.write_history_sync(&sample_messages(), 1, "test", &[], &[]);
    assert!(restored.is_ok(), "writes resume once persistence is re-enabled");
}
