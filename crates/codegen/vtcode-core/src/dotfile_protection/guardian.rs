use std::path::Path;
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result};
use vtcode_config::core::DotfileProtectionConfig;

use super::audit::{AccessType, AuditEntry, AuditLog, AuditOutcome};

static GLOBAL_GUARDIAN: OnceLock<Arc<DotfileGuardian>> = OnceLock::new();

/// Initialize the global dotfile guardian at startup. Later calls are ignored.
pub async fn init_global_guardian(config: DotfileProtectionConfig) -> Result<()> {
    if GLOBAL_GUARDIAN.get().is_none() {
        let _ = GLOBAL_GUARDIAN.set(Arc::new(DotfileGuardian::new(config).await?));
    }
    Ok(())
}

pub(crate) fn get_global_guardian() -> Option<Arc<DotfileGuardian>> {
    GLOBAL_GUARDIAN.get().cloned()
}

/// One attempt to change a file.
pub(crate) struct AccessRequest<'a> {
    pub(crate) path: &'a Path,
    pub(crate) access_type: AccessType,
    /// Tool asking for access.
    pub(crate) initiator: &'a str,
    pub(crate) session_id: &'a str,
    pub(crate) proposed_changes: &'a str,
}

pub(crate) struct DotfileGuardian {
    config: DotfileProtectionConfig,
    audit_log: Option<AuditLog>,
}

impl DotfileGuardian {
    pub(crate) async fn new(config: DotfileProtectionConfig) -> Result<Self> {
        let audit_log = if config.audit_logging_enabled {
            let configured = &config.audit_log_path;
            let path = match (configured.strip_prefix("~/"), dirs::home_dir()) {
                (Some(relative), Some(home)) => home.join(relative),
                _ => configured.into(),
            };
            Some(AuditLog::new(path).await.context("Failed to initialize dotfile audit log")?)
        } else {
            None
        };
        Ok(Self { config, audit_log })
    }

    /// Record the request and return the text to approve, or `None` when the
    /// file is not protected or needs no confirmation.
    pub(crate) async fn approval_prompt(&self, request: &AccessRequest<'_>) -> Result<Option<String>> {
        let path = request.path.to_string_lossy();
        if !self.config.is_protected(&path) {
            return Ok(None);
        }
        let heading = if self.config.require_secondary_auth_for_whitelist && self.config.is_whitelisted(&path) {
            "DOTFILE SECONDARY AUTHENTICATION REQUIRED\n\nThis file is on the whitelist but requires secondary \
             authentication."
        } else if self.config.require_explicit_confirmation {
            "DOTFILE PROTECTION\n\nThis is a hidden configuration file that could affect your system, development \
             environment, or contain sensitive information."
        } else {
            self.log_access(request, AuditOutcome::AllowedUnprotected).await?;
            return Ok(None);
        };
        self.log_access(request, AuditOutcome::PendingConfirmation).await?;
        Ok(Some(format!(
            "{heading}\n\nRequested by: {}\nFile: {path}\nOperation: {}\nReason: {}\n\nProposed changes:\n{}\n\n\
             Please review carefully before approving.",
            request.initiator,
            request.access_type,
            protection_reason(request.path),
            request.proposed_changes,
        )))
    }

    async fn log_access(&self, request: &AccessRequest<'_>, outcome: AuditOutcome) -> Result<()> {
        match &self.audit_log {
            Some(log) => log.log(AuditEntry::new(request, outcome)).await,
            None => Ok(()),
        }
    }
}

/// Why a file is protected, for the approval prompt.
fn protection_reason(path: &Path) -> &'static str {
    let filename = path.file_name().and_then(|name| name.to_str()).unwrap_or("unknown");
    let has = |part| filename.contains(part);
    if filename.starts_with(".git") {
        "Git configuration file - changes may affect repository behavior"
    } else if filename.starts_with(".env") {
        "Environment configuration - may contain secrets or critical settings"
    } else if has("ssh") || has("gpg") {
        "Security-sensitive file - may contain credentials or keys"
    } else if has("rc") || has("profile") {
        "Shell configuration - changes may affect system behavior"
    } else if has("config") {
        "Configuration file - changes may affect tool behavior"
    } else {
        "Hidden configuration file - modifications require explicit approval"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{TempDir, tempdir};

    async fn guardian(adjust: impl FnOnce(&mut DotfileProtectionConfig)) -> (DotfileGuardian, TempDir) {
        let dir = tempdir().unwrap();
        let mut config = DotfileProtectionConfig {
            audit_log_path: dir.path().join("audit.log").to_string_lossy().into_owned(),
            ..Default::default()
        };
        adjust(&mut config);
        (DotfileGuardian::new(config).await.unwrap(), dir)
    }

    async fn prompt(guardian: &DotfileGuardian, path: &str) -> Option<String> {
        let request = AccessRequest {
            path: Path::new(path),
            access_type: AccessType::Write,
            initiator: "write_file",
            session_id: "test-session",
            proposed_changes: "Adding node_modules to ignore list",
        };
        guardian.approval_prompt(&request).await.unwrap()
    }

    async fn outcomes(guardian: &DotfileGuardian) -> Vec<AuditOutcome> {
        let entries = guardian.audit_log.as_ref().unwrap().get_entries().await.unwrap();
        entries.iter().map(|entry| entry.outcome).collect()
    }

    #[tokio::test]
    async fn a_dotfile_change_asks_and_is_audited_as_pending() {
        let (guardian, _dir) = guardian(|_| {}).await;
        let text = prompt(&guardian, ".gitignore").await.expect("approval prompt");
        for part in [
            "File: .gitignore",
            "Requested by: write_file",
            "Operation: WRITE",
            "node_modules",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_eq!(outcomes(&guardian).await, [AuditOutcome::PendingConfirmation]);
    }

    #[tokio::test]
    async fn whitelisted_files_ask_even_without_explicit_confirmation() {
        let (guardian, _dir) = guardian(|config| {
            config.whitelist.insert(".gitignore".into());
            config.require_explicit_confirmation = false;
        })
        .await;
        let text = prompt(&guardian, ".gitignore").await.expect("approval prompt");
        assert!(text.contains("SECONDARY AUTHENTICATION"), "{text}");
        assert_eq!(prompt(&guardian, ".env").await, None);
        assert_eq!(outcomes(&guardian).await, [AuditOutcome::PendingConfirmation, AuditOutcome::AllowedUnprotected]);
    }

    #[tokio::test]
    async fn ordinary_files_and_disabled_protection_pass_silently() {
        let (enabled, _dir) = guardian(|_| {}).await;
        assert_eq!(prompt(&enabled, "README.md").await, None);
        assert!(outcomes(&enabled).await.is_empty());
        let (disabled, _dir) = guardian(|config| config.enabled = false).await;
        assert_eq!(prompt(&disabled, ".gitignore").await, None);
    }
}
