//! Audit logging for externally modified file conflicts.

use crate::utils::error_messages::ERR_CREATE_AUDIT_DIR;
use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use vtcode_commons::VtCodePaths;

/// Audit event emitted when a tracked file changes outside VT Code control.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileConflictAuditEvent {
    pub timestamp: DateTime<Local>,
    pub path: PathBuf,
    pub reason: String,
    pub file_exists: bool,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
}

/// JSONL audit logger for file-conflict events.
pub struct FileConflictAuditLog {
    writer: Option<BufWriter<std::fs::File>>,
    log_path: PathBuf,
}

impl FileConflictAuditLog {
    /// Create or open today's file-conflict audit log in the given directory.
    pub fn new(audit_dir: PathBuf) -> Result<Self> {
        VtCodePaths::ensure_user_dir(&audit_dir).context(ERR_CREATE_AUDIT_DIR)?;
        prune_old_file_conflict_logs(&audit_dir, DEFAULT_MAX_AGE_DAYS);

        let date = Local::now().format("%Y-%m-%d");
        let log_path = audit_dir.join(format!("file-conflicts-{date}.log"));
        Ok(Self { writer: None, log_path })
    }

    pub fn record(&mut self, event: &FileConflictAuditEvent) -> Result<()> {
        use std::io::Write;

        let json = serde_json::to_string(event).context("Failed to serialize file conflict audit event")?;
        let writer = self.writer_mut()?;
        writeln!(writer, "{json}").context("Failed to write file conflict audit event")?;
        writer.flush().context("Failed to flush file conflict audit log")?;
        Ok(())
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    fn writer_mut(&mut self) -> Result<&mut BufWriter<std::fs::File>> {
        if self.writer.is_none() {
            let file = VtCodePaths::open_private_append_file(&self.log_path)
                .with_context(|| format!("Failed to open file conflict audit log at {:?}", self.log_path))?;
            self.writer = Some(BufWriter::new(file));
        }

        self.writer
            .as_mut()
            .context("file conflict audit log writer was not initialized")
    }
}

const DEFAULT_MAX_AGE_DAYS: u64 = 30;
const SECONDS_PER_DAY: u64 = 86_400;

fn prune_old_file_conflict_logs(audit_dir: &Path, max_age_days: u64) {
    if max_age_days == 0 {
        return;
    }
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(max_age_days.saturating_mul(SECONDS_PER_DAY)))
        .unwrap_or(UNIX_EPOCH);
    let Ok(entries) = std::fs::read_dir(audit_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("file-conflicts-") || !name.ends_with(".log") {
            continue;
        }
        let expired = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .is_some_and(|modified| modified <= cutoff);
        if expired {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn defers_file_conflict_audit_log_creation_until_first_record() -> Result<()> {
        let dir = TempDir::new()?;
        let log = FileConflictAuditLog::new(dir.path().to_path_buf())?;
        assert!(!log.log_path().exists());
        Ok(())
    }

    #[test]
    fn prune_removes_only_expired_file_conflict_logs() -> Result<()> {
        let dir = TempDir::new()?;
        let expired = dir.path().join("file-conflicts-2020-01-01.log");
        let retained = dir.path().join("file-conflicts-current.log");
        let unrelated = dir.path().join("other.log");
        std::fs::write(&expired, b"old")?;
        std::fs::write(&retained, b"keep")?;
        std::fs::write(&unrelated, b"keep")?;
        let file = std::fs::OpenOptions::new().write(true).open(&expired)?;
        file.set_times(std::fs::FileTimes::new().set_modified(UNIX_EPOCH))?;

        prune_old_file_conflict_logs(dir.path(), 30);
        assert!(!expired.exists());
        assert!(retained.exists());
        assert!(unrelated.exists());
        Ok(())
    }
}
