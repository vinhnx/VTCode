/// Approval Decision Recording and Learning
///
/// Records user approval decisions for high-risk tools and enables pattern learning
/// to reduce approval friction over time.
use super::justification::{ApprovalPattern, JustificationManager};
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use vtcode_commons::VtCodePaths;

/// Records tool approval decisions for learning
#[derive(Clone)]
pub struct ApprovalRecorder {
    manager: Arc<RwLock<JustificationManager>>,
}

impl ApprovalRecorder {
    /// Create a new approval recorder
    pub fn new(cache_dir: PathBuf) -> Self {
        let manager = JustificationManager::new(cache_dir);
        Self { manager: Arc::new(RwLock::new(manager)) }
    }

    /// Create a recorder that can recover approval patterns from older cache directories.
    pub fn new_with_legacy_cache_dirs(
        cache_dir: PathBuf,
        legacy_cache_dirs: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let legacy_pattern_files = legacy_cache_dirs
            .into_iter()
            .map(|directory| directory.join("approval_patterns.json"));
        let manager = JustificationManager::new_with_legacy_pattern_files(cache_dir, legacy_pattern_files);
        Self { manager: Arc::new(RwLock::new(manager)) }
    }

    /// Create a recorder without reading approval-pattern files.
    ///
    /// First-paint path uses this; hydration must call [`Self::reload`] before
    /// the first model turn so auto-approval history matches prior behavior.
    pub fn new_deferred(cache_dir: PathBuf, legacy_cache_dirs: impl IntoIterator<Item = PathBuf>) -> Self {
        let legacy_pattern_files = legacy_cache_dirs
            .into_iter()
            .map(|directory| directory.join("approval_patterns.json"));
        let manager = JustificationManager::new_without_load(cache_dir, legacy_pattern_files);
        Self { manager: Arc::new(RwLock::new(manager)) }
    }

    /// Load (or re-load) approval patterns from disk, merging with in-memory state.
    pub async fn reload(&self) {
        let manager = self.manager.read().await;
        if let Err(err) = manager.refresh_patterns() {
            tracing::debug!(error = %err, "Failed to load approval patterns during hydration");
        }
    }
}

impl Default for ApprovalRecorder {
    fn default() -> Self {
        match VtCodePaths::resolve() {
            Ok(paths) => match paths.ensure_cache_child_dir("approval") {
                Ok(cache_dir) => {
                    let legacy_cache_dirs = [
                        paths.cache_dir().to_path_buf(),
                        paths.config_dir().join("cache"),
                        paths.legacy_dir().join("cache"),
                    ];
                    Self::new_with_legacy_cache_dirs(cache_dir, legacy_cache_dirs)
                }
                Err(_) => Self::fallback(),
            },
            Err(_) => Self::fallback(),
        }
    }
}

impl ApprovalRecorder {
    fn fallback() -> Self {
        let cache_dir = std::env::temp_dir()
            .join(format!("vtcode-{}", std::process::id()))
            .join("approval");
        Self::new(cache_dir)
    }
}

impl ApprovalRecorder {
    /// Record a user's approval decision for a learned approval key
    pub async fn record_approval(
        &self,
        approval_key: &str,
        display_name: Option<&str>,
        approved: bool,
        reason: Option<String>,
    ) -> Result<()> {
        let manager = self.manager.write().await;
        manager.record_decision(approval_key, display_name, approved, reason);
        Ok(())
    }

    /// Get the approval pattern for a learned approval key
    pub async fn get_pattern(&self, approval_key: &str) -> Option<ApprovalPattern> {
        let manager = self.manager.read().await;
        manager.get_pattern(approval_key)
    }

    /// Check if a key has high approval rate from history within the TTL
    pub async fn has_high_approval_rate(&self, approval_key: &str) -> bool {
        let manager = self.manager.read().await;
        if let Some(pattern) = manager.get_pattern(approval_key) {
            pattern.has_high_approval_rate() && pattern.is_fresh(crate::tool_policy::epoch_secs_now())
        } else {
            false
        }
    }

    /// Every learned pattern sorted by key, for management surfaces.
    pub async fn list_patterns(&self) -> Vec<(String, ApprovalPattern)> {
        self.manager.read().await.patterns_snapshot()
    }

    /// Forget every learned pattern, in memory and on disk.
    pub async fn clear_patterns(&self) -> Result<()> {
        self.manager.read().await.clear_patterns()
    }

    /// Get learning summary for a learned approval key
    pub async fn get_learning_summary(&self, approval_key: &str) -> Option<String> {
        let manager = self.manager.read().await;
        manager.get_learning_summary(approval_key)
    }

    /// Get approval count for a learned approval key
    pub async fn get_approval_count(&self, approval_key: &str) -> u32 {
        let manager = self.manager.read().await;
        if let Some(pattern) = manager.get_pattern(approval_key) {
            pattern.approval_count()
        } else {
            0
        }
    }

    /// Should auto-approve based on approval pattern
    /// Rules:
    /// - At least 3 approvals
    /// - Approval rate > 80%
    ///
    /// Refreshes the in-memory pattern map from disk first so we observe
    /// approvals recorded by concurrent sessions (e.g. another running vtcode
    /// instance sharing the same user cache approval-pattern file).
    pub async fn should_auto_approve(&self, approval_key: &str) -> bool {
        let manager = self.manager.write().await;
        if let Err(err) = manager.refresh_patterns() {
            tracing::debug!(
                approval_key = %approval_key,
                error = %err,
                "Failed to refresh approval patterns before auto-approve check"
            );
        }
        if let Some(pattern) = manager.get_pattern(approval_key) {
            pattern.has_high_approval_rate() && pattern.is_fresh(crate::tool_policy::epoch_secs_now())
        } else {
            false
        }
    }

    /// Suggest auto-approval message if user has approved this target many times
    pub async fn get_auto_approval_suggestion(
        &self,
        approval_key: &str,
        fallback_display_name: &str,
    ) -> Option<String> {
        let manager = self.manager.read().await;
        if let Some(pattern) = manager.get_pattern(approval_key) {
            let rate = pattern.approval_rate();
            if pattern.approval_count() >= 5 && pattern.is_fresh(crate::tool_policy::epoch_secs_now()) {
                let display_name = pattern.display_name(fallback_display_name);
                return Some(format!(
                    "You've approved {} {} times ({:.0}% approval rate)",
                    display_name,
                    pattern.approval_count(),
                    rate * 100.0
                ));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn temp_cache_dir() -> TempDir {
        TempDir::new().expect("temp approval cache")
    }

    #[tokio::test]
    async fn test_approval_recording() {
        let temp_dir = temp_cache_dir();
        let recorder = ApprovalRecorder::new(temp_dir.path().to_path_buf());

        // Record some approvals
        recorder
            .record_approval("read_file", Some("Read File"), true, None)
            .await
            .unwrap();
        recorder
            .record_approval("read_file", Some("Read File"), true, None)
            .await
            .unwrap();
        recorder
            .record_approval("read_file", Some("Read File"), false, None)
            .await
            .unwrap();

        // Check pattern
        let pattern = recorder.get_pattern("read_file").await;
        assert!(pattern.is_some());
        assert_eq!(pattern.unwrap().approval_count(), 2);
    }

    #[tokio::test]
    async fn test_auto_approval_suggestion() {
        let temp_dir = temp_cache_dir();
        let recorder = ApprovalRecorder::new(temp_dir.path().to_path_buf());

        // Not enough approvals initially
        assert!(recorder.get_auto_approval_suggestion("read_file", "Read File").await.is_none());

        // Add 5 approvals
        for _ in 0..5 {
            let _ = recorder.record_approval("read_file", Some("Read File"), true, None).await;
        }

        // Now we should get a suggestion
        let suggestion = recorder.get_auto_approval_suggestion("read_file", "Read File").await;
        assert!(suggestion.is_some());
        assert!(suggestion.unwrap().contains("100%"));
    }

    #[tokio::test]
    async fn test_should_auto_approve() {
        let temp_dir = temp_cache_dir();
        let recorder = ApprovalRecorder::new(temp_dir.path().to_path_buf());

        // Not approved initially
        assert!(!recorder.should_auto_approve("run_command").await);

        // Add 3 approvals (minimum threshold)
        for _ in 0..3 {
            let _ = recorder.record_approval("run_command", Some("Run Command"), true, None).await;
        }

        // Now should auto-approve
        assert!(recorder.should_auto_approve("run_command").await);
    }

    #[tokio::test]
    async fn test_auto_approval_suggestion_uses_display_name() {
        let temp_dir = temp_cache_dir();
        let recorder = ApprovalRecorder::new(temp_dir.path().to_path_buf());

        for _ in 0..5 {
            let _ = recorder
                .record_approval(
                    "cargo test|sandbox_permissions=\"require_escalated\"|additional_permissions=null",
                    Some("commands starting with `cargo test`"),
                    true,
                    None,
                )
                .await;
        }

        let suggestion = recorder
            .get_auto_approval_suggestion(
                "cargo test|sandbox_permissions=\"require_escalated\"|additional_permissions=null",
                "fallback label",
            )
            .await
            .expect("suggestion");
        assert!(suggestion.contains("commands starting with `cargo test`"));
    }

    #[tokio::test]
    async fn test_should_auto_approve_refreshes_patterns_from_disk() {
        // Simulates a second vtcode session: one ApprovalRecorder records
        // approvals to disk, then a separately constructed recorder must
        // observe them on the next auto-approve check without restart.
        let temp_dir = temp_cache_dir();

        let key =
            "find src -type f -name '*.rs' '|' sort|sandbox_permissions=\"use_default\"|additional_permissions=null";

        let reader = ApprovalRecorder::new(temp_dir.path().to_path_buf());
        assert!(!reader.should_auto_approve(key).await);

        let writer = ApprovalRecorder::new(temp_dir.path().to_path_buf());
        for _ in 0..3 {
            writer.record_approval(key, Some("find src"), true, None).await.unwrap();
        }

        // Without the disk refresh in should_auto_approve, the reader's
        // in-memory map would still be empty and this assertion would fail.
        assert!(reader.should_auto_approve(key).await);
    }

    #[tokio::test]
    async fn recovers_legacy_patterns_and_republishes_to_canonical_cache() {
        let temp_dir = temp_cache_dir();
        let legacy_dir = temp_dir.path().join("legacy-cache");
        let canonical_dir = temp_dir.path().join("cache/approval");
        std::fs::create_dir_all(&legacy_dir).expect("legacy cache directory");

        let mut patterns = HashMap::new();
        patterns.insert(
            "run_command".to_string(),
            ApprovalPattern {
                tool_name: "run_command".to_string(),
                display_name: Some("Run Command".to_string()),
                approve_count: 3,
                deny_count: 0,
                last_decision: Some(true),
                recent_reason: None,
                last_decision_at: None,
            },
        );
        std::fs::write(
            legacy_dir.join("approval_patterns.json"),
            serde_json::to_vec(&patterns).expect("serialize legacy patterns"),
        )
        .expect("write legacy patterns");

        let recorder = ApprovalRecorder::new_with_legacy_cache_dirs(canonical_dir.clone(), [legacy_dir]);
        assert_eq!(recorder.get_approval_count("run_command").await, 3);
        assert!(recorder.has_high_approval_rate("run_command").await);
        assert!(canonical_dir.join("approval_patterns.json").is_file());
    }

    #[tokio::test]
    async fn canonical_patterns_take_precedence_over_legacy_patterns() {
        let temp_dir = temp_cache_dir();
        let legacy_dir = temp_dir.path().join("legacy-cache");
        let canonical_dir = temp_dir.path().join("cache/approval");
        std::fs::create_dir_all(&legacy_dir).expect("legacy cache directory");
        std::fs::create_dir_all(&canonical_dir).expect("canonical cache directory");

        let pattern = |approve_count| ApprovalPattern {
            tool_name: "run_command".to_owned(),
            display_name: Some("Run Command".to_owned()),
            approve_count,
            deny_count: 0,
            last_decision: Some(true),
            recent_reason: None,
            last_decision_at: None,
        };
        let mut canonical_patterns = HashMap::new();
        canonical_patterns.insert("run_command".to_owned(), pattern(1));
        let mut legacy_patterns = HashMap::new();
        legacy_patterns.insert("run_command".to_owned(), pattern(5));

        std::fs::write(
            canonical_dir.join("approval_patterns.json"),
            serde_json::to_vec(&canonical_patterns).expect("serialize canonical patterns"),
        )
        .expect("write canonical patterns");
        std::fs::write(
            legacy_dir.join("approval_patterns.json"),
            serde_json::to_vec(&legacy_patterns).expect("serialize legacy patterns"),
        )
        .expect("write legacy patterns");

        let recorder = ApprovalRecorder::new_with_legacy_cache_dirs(canonical_dir, [legacy_dir]);
        assert_eq!(recorder.get_approval_count("run_command").await, 1);
    }

    #[tokio::test]
    async fn malformed_canonical_patterns_recover_legacy_without_replacing_them() {
        let temp_dir = temp_cache_dir();
        let legacy_dir = temp_dir.path().join("legacy-cache");
        let canonical_dir = temp_dir.path().join("cache/approval");
        std::fs::create_dir_all(&legacy_dir).expect("legacy cache directory");
        std::fs::create_dir_all(&canonical_dir).expect("canonical cache directory");
        let canonical_file = canonical_dir.join("approval_patterns.json");
        std::fs::write(&canonical_file, b"not json").expect("malformed canonical patterns");

        let mut patterns = HashMap::new();
        patterns.insert(
            "run_command".to_owned(),
            ApprovalPattern {
                tool_name: "run_command".to_owned(),
                display_name: Some("Run Command".to_owned()),
                approve_count: 3,
                deny_count: 0,
                last_decision: Some(true),
                recent_reason: None,
                last_decision_at: None,
            },
        );
        std::fs::write(
            legacy_dir.join("approval_patterns.json"),
            serde_json::to_vec(&patterns).expect("serialize legacy patterns"),
        )
        .expect("write legacy patterns");

        let recorder = ApprovalRecorder::new_with_legacy_cache_dirs(canonical_dir, [legacy_dir]);

        assert_eq!(recorder.get_approval_count("run_command").await, 3);
        assert_eq!(std::fs::read(canonical_file).expect("read canonical patterns"), b"not json");
    }

    #[tokio::test]
    async fn deferred_recorder_skips_disk_read_until_reload() {
        let temp_dir = temp_cache_dir();
        let canonical_dir = temp_dir.path().join("cache/approval");
        std::fs::create_dir_all(&canonical_dir).expect("canonical cache directory");

        let mut patterns = HashMap::new();
        patterns.insert(
            "run_command".to_string(),
            ApprovalPattern {
                tool_name: "run_command".to_string(),
                display_name: Some("Run Command".to_string()),
                approve_count: 3,
                deny_count: 0,
                last_decision: Some(true),
                recent_reason: None,
                last_decision_at: None,
            },
        );
        std::fs::write(
            canonical_dir.join("approval_patterns.json"),
            serde_json::to_vec(&patterns).expect("serialize patterns"),
        )
        .expect("write patterns");

        let recorder = ApprovalRecorder::new_deferred(canonical_dir, Vec::<PathBuf>::new());
        assert_eq!(
            recorder.get_approval_count("run_command").await,
            0,
            "deferred recorder must not touch disk on the paint path"
        );

        recorder.reload().await;
        assert_eq!(recorder.get_approval_count("run_command").await, 3);
        assert!(recorder.has_high_approval_rate("run_command").await);
    }

    #[tokio::test]
    async fn stale_high_rate_patterns_do_not_auto_approve() {
        let temp_dir = temp_cache_dir();
        let cache_dir = temp_dir.path().join("cache/approval");
        std::fs::create_dir_all(&cache_dir).expect("canonical cache directory");

        let mut patterns = HashMap::new();
        patterns.insert(
            "run_command".to_string(),
            ApprovalPattern {
                tool_name: "run_command".to_string(),
                display_name: Some("Run Command".to_string()),
                approve_count: 9,
                deny_count: 0,
                last_decision: Some(true),
                recent_reason: None,
                // Epoch 0 is far past any TTL measured from the real clock.
                last_decision_at: Some(0),
            },
        );
        std::fs::write(
            cache_dir.join("approval_patterns.json"),
            serde_json::to_vec(&patterns).expect("serialize patterns"),
        )
        .expect("write patterns");

        let recorder = ApprovalRecorder::new(cache_dir);
        assert!(!recorder.should_auto_approve("run_command").await, "stale patterns must not auto-approve");
        assert!(recorder.list_patterns().await.is_empty(), "stale patterns are pruned at load");
    }

    #[tokio::test]
    async fn clear_patterns_forgets_and_persists_empty() {
        let temp_dir = temp_cache_dir();
        let cache_dir = temp_dir.path().join("cache/approval");
        let recorder = ApprovalRecorder::new(cache_dir.clone());
        for _ in 0..3 {
            recorder
                .record_approval("run_command", Some("Run Command"), true, None)
                .await
                .unwrap();
        }
        assert_eq!(recorder.list_patterns().await.len(), 1);

        recorder.clear_patterns().await.unwrap();
        assert!(recorder.list_patterns().await.is_empty());

        let reloaded = ApprovalRecorder::new(cache_dir);
        assert!(reloaded.list_patterns().await.is_empty(), "clear must persist, not resurrect from disk");
    }

    #[tokio::test]
    async fn test_shell_scoped_history_does_not_reuse_tool_level_key() {
        let temp_dir = temp_cache_dir();
        let recorder = ApprovalRecorder::new(temp_dir.path().to_path_buf());

        for _ in 0..5 {
            let _ = recorder
                .record_approval("command_session", Some("Unified Exec"), true, None)
                .await;
        }

        assert_eq!(
            recorder
                .get_approval_count("cargo test|sandbox_permissions=\"require_escalated\"|additional_permissions=null")
                .await,
            0
        );
        assert!(
            recorder
                .get_auto_approval_suggestion(
                    "cargo test|sandbox_permissions=\"require_escalated\"|additional_permissions=null",
                    "commands starting with `cargo test`",
                )
                .await
                .is_none()
        );
    }
}
