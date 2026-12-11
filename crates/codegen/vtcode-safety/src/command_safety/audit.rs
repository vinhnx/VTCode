//! Audit logging for command safety decisions.
//!
//! Records all command safety checks for compliance and debugging.
//! Can be used to generate security audit trails and identify patterns.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A single command safety audit entry
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    /// The command that was evaluated
    command: Vec<String>,
    /// Whether the command was allowed
    pub(crate) allowed: bool,
    /// Reason for the decision
    reason: String,
    /// Decision type (Allow, Deny, Unknown)
    pub(crate) decision_type: String,
    /// Timestamp (ISO 8601 format)
    timestamp: String,
}

impl AuditEntry {
    /// Creates a new audit entry
    pub(crate) fn new(command: Vec<String>, allowed: bool, reason: String, decision_type: String) -> Self {
        // Use a simple timestamp (can be improved with chrono if available)
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_else(|_| "unknown".to_string());

        Self { command, allowed, reason, decision_type, timestamp }
    }
}

/// Audit logger for command safety decisions
pub struct SafetyAuditLogger {
    entries: Arc<Mutex<Vec<AuditEntry>>>,
    enabled: bool,
}

impl SafetyAuditLogger {
    /// Creates a new audit logger
    pub(crate) fn new(enabled: bool) -> Self {
        Self { entries: Arc::new(Mutex::new(Vec::new())), enabled }
    }

    /// Logs an audit entry
    pub(crate) fn log(&self, entry: AuditEntry) {
        if self.enabled {
            let mut entries = self.entries.lock();
            entries.push(entry);
        }
    }

    /// Returns all logged entries
    #[cfg(test)]
    pub(crate) fn entries(&self) -> Vec<AuditEntry> {
        let entries = self.entries.lock();
        entries.clone()
    }

    /// Returns entries for a specific command
    pub fn entries_for_command(&self, cmd: &str) -> Vec<AuditEntry> {
        self.entries
            .lock()
            .iter()
            .filter(|e| e.command.join(" ").contains(cmd))
            .cloned()
            .collect()
    }

    /// Returns denied entries only
    #[cfg(test)]
    fn denied_entries(&self) -> Vec<AuditEntry> {
        self.entries.lock().iter().filter(|e| !e.allowed).cloned().collect()
    }

    /// Clears all entries
    pub fn clear(&self) {
        let mut entries = self.entries.lock();
        entries.clear();
    }

    /// Returns count of entries
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        let entries = self.entries.lock();
        entries.len()
    }
}

impl Clone for SafetyAuditLogger {
    fn clone(&self) -> Self {
        Self {
            entries: Arc::clone(&self.entries),
            enabled: self.enabled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_audit_entry() {
        let cmd = vec!["git".to_string(), "status".to_string()];
        let entry = AuditEntry::new(cmd, true, "git status allowed".to_string(), "Allow".to_string());
        assert!(entry.allowed);
        assert!(!entry.timestamp.is_empty());
    }

    #[test]
    fn logs_entries() {
        let logger = SafetyAuditLogger::new(true);
        let cmd = vec!["git".to_string(), "status".to_string()];
        let entry = AuditEntry::new(cmd, true, "git status allowed".to_string(), "Allow".to_string());

        logger.log(entry);
        assert_eq!(logger.count(), 1);
    }

    #[test]
    fn filters_denied_entries() {
        let logger = SafetyAuditLogger::new(true);

        let cmd1 = vec!["git".to_string(), "status".to_string()];
        logger.log(AuditEntry::new(cmd1, true, "allowed".to_string(), "Allow".to_string()));

        let cmd2 = vec!["git".to_string(), "reset".to_string()];
        logger.log(AuditEntry::new(cmd2, false, "denied".to_string(), "Deny".to_string()));

        let denied = logger.denied_entries();
        assert_eq!(denied.len(), 1);
        assert!(!denied[0].allowed);
    }

    #[test]
    fn disabled_logger_ignores_entries() {
        let logger = SafetyAuditLogger::new(false);
        let cmd = vec!["git".to_string(), "status".to_string()];
        let entry = AuditEntry::new(cmd, true, "allowed".to_string(), "Allow".to_string());

        logger.log(entry);
        assert_eq!(logger.count(), 0);
    }

    #[test]
    fn clones_share_same_entries() {
        let logger1 = SafetyAuditLogger::new(true);
        let logger2 = logger1.clone();

        let cmd = vec!["git".to_string(), "status".to_string()];
        let entry = AuditEntry::new(cmd, true, "allowed".to_string(), "Allow".to_string());

        logger1.log(entry);

        // Both loggers see the same entry
        assert_eq!(logger1.count(), 1);
        assert_eq!(logger2.count(), 1);
    }
}
