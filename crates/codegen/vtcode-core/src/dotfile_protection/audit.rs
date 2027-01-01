//! Immutable audit logging for dotfile access attempts.
//!
//! Provides comprehensive, tamper-evident logging of all dotfile
//! access attempts with timestamps, outcomes, and contextual information.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use vtcode_commons::VtCodePaths;
use vtcode_commons::utils::calculate_sha256;

use super::AccessRequest;

/// Previous hash of the first entry.
const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Outcome of a dotfile access attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AuditOutcome {
    /// Access was allowed because the configuration asks for no confirmation.
    AllowedUnprotected,
    /// Access is awaiting the user's decision.
    PendingConfirmation,
}

/// Type of access being attempted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AccessType {
    Write,
    Delete,
    Modify,
}

impl std::fmt::Display for AccessType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AccessType::Write => write!(f, "WRITE"),
            AccessType::Delete => write!(f, "DELETE"),
            AccessType::Modify => write!(f, "MODIFY"),
        }
    }
}

/// A single audit log entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AuditEntry {
    /// Unique identifier for this entry.
    pub(crate) id: String,
    /// Timestamp of the access attempt (UTC).
    pub(crate) timestamp: DateTime<Utc>,
    /// Path to the dotfile being accessed.
    pub(crate) file_path: String,
    /// Type of access attempted.
    pub(crate) access_type: AccessType,
    /// Outcome of the access attempt.
    pub(crate) outcome: AuditOutcome,
    /// Tool or operation that initiated the access.
    pub(crate) initiator: String,
    /// Session identifier.
    pub(crate) session_id: String,
    /// Description of proposed changes (if applicable).
    pub(crate) proposed_changes: Option<String>,
    /// Hash of the previous entry (for tamper detection).
    pub(crate) previous_hash: String,
    /// Hash of this entry (computed after creation).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) entry_hash: Option<String>,
    /// Always empty; kept so the hash and the file format stay stable.
    pub(crate) context: Option<String>,
    /// Always false; kept so the hash and the file format stay stable.
    pub(crate) during_automation: bool,
}

impl AuditEntry {
    /// The log sets the chain hashes when it appends the entry.
    pub(crate) fn new(request: &AccessRequest<'_>, outcome: AuditOutcome) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            file_path: request.path.to_string_lossy().into_owned(),
            access_type: request.access_type,
            outcome,
            initiator: request.initiator.to_string(),
            session_id: request.session_id.to_string(),
            proposed_changes: Some(request.proposed_changes.to_string()),
            previous_hash: String::new(),
            entry_hash: None,
            context: None,
            during_automation: false,
        }
    }

    /// Compute SHA-256 hash of the entry (excluding entry_hash field).
    fn compute_hash(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.id.as_bytes());
        hasher.update(self.timestamp.to_rfc3339().as_bytes());
        hasher.update(self.file_path.as_bytes());
        hasher.update(format!("{:?}", self.access_type).as_bytes());
        hasher.update(format!("{:?}", self.outcome).as_bytes());
        hasher.update(self.initiator.as_bytes());
        hasher.update(self.session_id.as_bytes());
        hasher.update(self.previous_hash.as_bytes());
        if let Some(ref changes) = self.proposed_changes {
            hasher.update(changes.as_bytes());
        }
        if let Some(ref ctx) = self.context {
            hasher.update(ctx.as_bytes());
        }
        hasher.update([self.during_automation as u8]);
        calculate_sha256(&hasher.finalize())
    }

    /// Verify the entry hash is valid.
    #[cfg(test)]
    pub(crate) fn verify(&self) -> bool {
        self.entry_hash.as_ref().is_some_and(|hash| *hash == self.compute_hash())
    }
}

/// Immutable audit log for dotfile access.
///
/// Exactly one `AuditLog` may exist per file: two instances would keep separate
/// chain hashes and corrupt the chain.
pub(crate) struct AuditLog {
    log_path: PathBuf,
    /// Hash of the last entry. The lock also serializes file access; its owned
    /// guard moves into the blocking closures, so an append that started stays
    /// serialized even when the calling task is cancelled.
    last_hash: Arc<Mutex<String>>,
}

impl AuditLog {
    /// Create or open an audit log at the specified path.
    pub(crate) async fn new(log_path: impl Into<PathBuf>) -> Result<Self> {
        let log_path = log_path.into();

        // Create parent directories if needed
        if let Some(parent) = log_path.parent() {
            VtCodePaths::ensure_user_dir(parent)
                .with_context(|| format!("Failed to create audit log directory: {parent:?}"))?;
        }

        // `read_last_hash` does a blocking file seek+read; run it off the async
        // executor. See `# Blocking` docs in `src/agent/runloop/git.rs`.
        let last_hash = if log_path.exists() {
            let path = log_path.clone();
            tokio::task::spawn_blocking(move || Self::read_last_hash(&path))
                .await
                .context("audit log hash read task panicked")??
        } else {
            GENESIS_HASH.to_string()
        };

        Ok(Self {
            log_path,
            last_hash: Arc::new(Mutex::new(last_hash)),
        })
    }

    /// Read the last entry's hash from the log file.
    ///
    /// Only the tail of the file is scanned (bounded window) so startup cost is
    /// `O(window)` rather than `O(file size)` — the audit log grows unbounded
    /// over the tool's lifetime, and the prior full-file scan made launch time
    /// scale with historical audit volume.
    fn read_last_hash(log_path: &Path) -> Result<String> {
        use std::io::{Read, Seek, SeekFrom};

        let mut file = File::open(log_path).with_context(|| "Failed to open audit log")?;
        let len = file.metadata().with_context(|| "Failed to read audit log metadata")?.len();
        if len == 0 {
            return Ok(GENESIS_HASH.to_string());
        }

        // Window large enough to contain the final (and longest plausible)
        // entry; capped so the scan cost is bounded regardless of log size.
        let window: u64 = (1 << 18).min(len); // 256 KiB cap
        file.seek(SeekFrom::End(-(window as i64)))
            .with_context(|| "Failed to seek audit log")?;
        let mut buf = Vec::with_capacity(window as usize);
        file.read_to_end(&mut buf).with_context(|| "Failed to read audit log tail")?;

        let text = String::from_utf8_lossy(&buf);
        Ok(text
            .lines()
            .rev()
            .find_map(|line| serde_json::from_str::<AuditEntry>(line).ok()?.entry_hash)
            .unwrap_or_else(|| GENESIS_HASH.to_string()))
    }

    /// Log an access attempt.
    ///
    /// The chain hash moves forward once the line is readable in the file, and
    /// before the sync, so a failed sync leaves the chain consistent. A failed
    /// append changes neither the file nor the hash.
    pub(crate) async fn log(&self, mut entry: AuditEntry) -> Result<()> {
        let mut last_hash = self.last_hash.clone().lock_owned().await;
        entry.previous_hash.clone_from(&last_hash);
        let new_hash = entry.compute_hash();
        entry.entry_hash = Some(new_hash.clone());
        let json = serde_json::to_string(&entry).context("Failed to serialize audit entry")?;

        let log_path = self.log_path.clone();
        tokio::task::spawn_blocking(move || {
            Self::append_entry_blocking(&log_path, &json)?;
            *last_hash = new_hash;
            File::open(&log_path)
                .and_then(|file| file.sync_all())
                .context("Failed to sync audit log")
        })
        .await
        .context("audit log write task panicked")?
    }

    /// Append one finalized JSON line to the audit log file.
    ///
    /// Records the pre-append file length and truncates back to it on any
    /// `write_all` failure, ensuring the file never has a partial/malformed
    /// tail. The append uses a single
    /// `write_all` of the pre-built line (including `\n`) to minimize the
    /// chance of a partial write.
    ///
    /// # Blocking
    /// Performs synchronous file open/write. Must not be called on a Tokio
    /// worker thread.
    fn append_entry_blocking(log_path: &Path, json: &str) -> Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .with_context(|| format!("Failed to open audit log: {log_path:?}"))?;

        // Record the pre-append length so we can roll back on write failure.
        let pre_len = file.metadata().with_context(|| "Failed to read audit log metadata")?.len();

        // Build the full line in memory so the append is a single write_all,
        // minimizing the chance of a partial line on failure.
        let mut line = json.to_string();
        line.push('\n');

        if let Err(e) = file.write_all(line.as_bytes()) {
            // Truncate any partial bytes back to the pre-append length so
            // the file never has a malformed tail.
            let _ = file.set_len(pre_len);
            return Err(e).with_context(|| "Failed to write audit entry");
        }

        Ok(())
    }

    /// Every entry, checked to form an unbroken chain.
    #[cfg(test)]
    pub(crate) async fn get_entries(&self) -> Result<Vec<AuditEntry>> {
        let _guard = self.last_hash.lock().await;
        let text = if self.log_path.exists() {
            std::fs::read_to_string(&self.log_path)?
        } else {
            String::new()
        };
        let mut previous_hash = GENESIS_HASH.to_string();
        let mut entries = Vec::new();
        for line in text.lines() {
            let entry: AuditEntry = serde_json::from_str(line)?;
            anyhow::ensure!(entry.verify() && entry.previous_hash == previous_hash, "broken chain at {}", entry.id);
            previous_hash = entry.entry_hash.clone().unwrap_or_default();
            entries.push(entry);
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn entry(path: &str) -> AuditEntry {
        let request = AccessRequest {
            path: Path::new(path),
            access_type: AccessType::Modify,
            initiator: "test_tool",
            session_id: "test-session",
            proposed_changes: "changes",
        };
        AuditEntry::new(&request, AuditOutcome::PendingConfirmation)
    }

    #[tokio::test]
    async fn concurrent_writes_form_one_chain_that_a_new_log_continues() {
        let dir = tempdir().unwrap();
        let log_path = dir.path().join("audit.log");
        let log = Arc::new(AuditLog::new(&log_path).await.unwrap());
        let writers = (0..8).map(|index| {
            let log = log.clone();
            tokio::spawn(async move { log.log(entry(&format!(".env.{index}"))).await })
        });
        for writer in writers.collect::<Vec<_>>() {
            writer.await.unwrap().unwrap();
        }
        assert_eq!(log.get_entries().await.unwrap().len(), 8);

        let reopened = AuditLog::new(&log_path).await.unwrap();
        reopened.log(entry(".bashrc")).await.unwrap();
        let entries = reopened.get_entries().await.unwrap();
        assert_eq!(entries.len(), 9);
        assert_eq!(entries[8].file_path, ".bashrc");
    }

    #[tokio::test]
    async fn a_changed_entry_breaks_the_chain() {
        let dir = tempdir().unwrap();
        let log_path = dir.path().join("audit.log");
        let log = AuditLog::new(&log_path).await.unwrap();
        log.log(entry(".env")).await.unwrap();
        let text = std::fs::read_to_string(&log_path).unwrap();
        std::fs::write(&log_path, text.replace(".env", ".foo")).unwrap();
        assert!(log.get_entries().await.is_err());
    }

    /// After a failed write the chain hash must stay at the last good entry.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_failed_write_preserves_chain() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let log_path = dir.path().join("audit.log");
        let set_mode = |mode| std::fs::set_permissions(&log_path, std::fs::Permissions::from_mode(mode)).unwrap();
        let log = AuditLog::new(&log_path).await.unwrap();
        log.log(entry(".gitignore")).await.unwrap();

        set_mode(0o444);
        assert!(log.log(entry(".env")).await.is_err(), "write to a read-only log should fail");
        set_mode(0o644);

        log.log(entry(".bashrc")).await.unwrap();
        assert_eq!(log.get_entries().await.unwrap().len(), 2);
    }

    #[test]
    fn append_to_a_missing_directory_creates_nothing() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("nonexistent_dir").join("audit.log");
        assert!(AuditLog::append_entry_blocking(&missing, "{}").is_err());
        assert!(!missing.exists());
    }
}
