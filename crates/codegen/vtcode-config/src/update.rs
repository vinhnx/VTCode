//! Update configuration for VT Code auto-updater
//!
//! Manages release channel preferences, version pinning, and download mirrors.
//! Configuration stored in the canonical user config directory's `update.toml`.

use anyhow::{Context, Result, anyhow};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use vtcode_commons::VtCodePaths;

static UPDATE_CONFIG_CACHE: OnceLock<RwLock<Option<UpdateConfig>>> = OnceLock::new();

/// Release channel for VT Code updates
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    /// Stable releases (default)
    #[default]
    Stable,
    /// Beta releases (pre-release testing)
    Beta,
    /// Nightly builds (bleeding edge)
    Nightly,
    /// Catch-all for unknown channels added by future versions.
    #[serde(other)]
    Unknown,
}

impl std::fmt::Display for ReleaseChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stable => write!(f, "stable"),
            Self::Beta => write!(f, "beta"),
            Self::Nightly => write!(f, "nightly"),
            Self::Unknown => write!(f, "unknown"),
        }
    }
}

/// Version pinning configuration
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct VersionPin {
    /// Pinned version (if set, auto-update will stay on this version)
    version: Option<Version>,
    /// Reason for pinning (user note)
    pub reason: Option<String>,
    /// Auto-unpin after successful update check (for temporary pins)
    #[serde(default)]
    auto_unpin: bool,
}

/// Update configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UpdateConfig {
    /// Release channel to follow
    #[serde(default)]
    pub channel: ReleaseChannel,

    /// Pinned version (None = follow channel latest)
    #[serde(default)]
    pub pin: Option<VersionPin>,

    /// Auto-update check interval in hours (0 = disable)
    #[serde(default = "default_check_interval")]
    pub check_interval_hours: u64,

    /// Download timeout in seconds
    #[serde(default = "default_download_timeout")]
    pub download_timeout_secs: u64,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            channel: ReleaseChannel::Stable,
            pin: None,
            check_interval_hours: default_check_interval(),
            download_timeout_secs: default_download_timeout(),
        }
    }
}

fn default_check_interval() -> u64 {
    24 // Check daily by default
}

fn default_download_timeout() -> u64 {
    300 // 5 minutes
}

impl UpdateConfig {
    /// Load update configuration from default location
    pub fn load() -> Result<Self> {
        let lock = UPDATE_CONFIG_CACHE.get_or_init(|| RwLock::new(None));

        {
            let cached = lock.read().map_err(|_error| anyhow!("update config cache is poisoned"))?;
            if let Some(cached) = cached.as_ref() {
                return Ok(cached.clone());
            }
        }

        let config = Self::load_inner()?;
        let _ = lock
            .write()
            .map_err(|_error| anyhow!("update config cache is poisoned"))?
            .insert(config.clone());
        Ok(config)
    }

    fn load_inner() -> Result<Self> {
        let config_path = Self::config_path().context("Failed to determine update config path")?;

        match std::fs::symlink_metadata(&config_path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(anyhow!("Refusing to read symlinked update config: {}", config_path.display()));
            }
            Ok(metadata) if !metadata.is_file() => {
                return Err(anyhow!("Update config is not a regular file: {}", config_path.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to inspect update config: {}", config_path.display()));
            }
        }

        let content = String::from_utf8(VtCodePaths::read_file_no_follow(&config_path)?)
            .with_context(|| format!("Failed to read update config: {}", config_path.display()))?;

        let config: UpdateConfig = toml::from_str(&content)
            .with_context(|| format!("Failed to parse update config: {}", config_path.display()))?;

        Ok(config)
    }

    /// Save update configuration to default location
    pub fn save(&self) -> Result<()> {
        let config_path = Self::config_path().context("Failed to determine update config path")?;

        // Ensure directory exists
        if let Some(parent) = config_path.parent() {
            VtCodePaths::ensure_user_dir(parent)
                .with_context(|| format!("Failed to create config directory: {}", parent.display()))?;
        }

        let content = toml::to_string_pretty(self).context("Failed to serialize update config")?;

        VtCodePaths::write_private_file_atomic(&config_path, content.as_bytes())
            .with_context(|| format!("Failed to write update config: {}", config_path.display()))?;

        // Invalidate the in-process cache so the next load() observes the new file.
        if let Some(lock) = UPDATE_CONFIG_CACHE.get() {
            lock.write()
                .map_err(|_error| anyhow!("update config cache is poisoned"))?
                .take();
        }

        Ok(())
    }

    /// Get the configuration file path
    pub fn config_path() -> Result<PathBuf> {
        VtCodePaths::resolve()?
            .config_path("update.toml")
            .context("Failed to get update config path")
    }

    /// Check if version is pinned
    pub fn is_pinned(&self) -> bool {
        self.pin.as_ref().is_some_and(|p| p.version.is_some())
    }

    /// Get pinned version if set
    pub fn pinned_version(&self) -> Option<&Version> {
        self.pin.as_ref().and_then(|p| p.version.as_ref())
    }

    /// Set version pin
    pub fn set_pin(&mut self, version: Version, reason: Option<String>, auto_unpin: bool) {
        self.pin = Some(VersionPin { version: Some(version), reason, auto_unpin });
    }

    /// Clear version pin
    pub fn clear_pin(&mut self) {
        self.pin = None;
    }

    /// Whether the current pin should be automatically removed when a newer
    /// release is available. Returns `false` when not pinned or when
    /// `auto_unpin` was not set.
    pub fn should_auto_unpin(&self) -> bool {
        self.pin.as_ref().is_some_and(|p| p.auto_unpin && p.version.is_some())
    }

    /// Check if update check is due based on interval
    pub fn is_check_due(&self, last_check: Option<std::time::SystemTime>) -> bool {
        if self.check_interval_hours == 0 {
            return false; // Checks disabled
        }

        let Some(last_check) = last_check else {
            return true; // Never checked before
        };

        let elapsed = std::time::SystemTime::now().duration_since(last_check).unwrap_or_default();

        elapsed >= std::time::Duration::from_secs(self.check_interval_hours * 3600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = UpdateConfig::default();
        assert_eq!(config.channel, ReleaseChannel::Stable);
        assert_eq!(config.check_interval_hours, 24);
        assert_eq!(config.download_timeout_secs, 300);
    }

    #[test]
    fn test_release_channel_display() {
        assert_eq!(ReleaseChannel::Stable.to_string(), "stable");
        assert_eq!(ReleaseChannel::Beta.to_string(), "beta");
        assert_eq!(ReleaseChannel::Nightly.to_string(), "nightly");
    }

    #[test]
    fn test_version_pin() {
        let mut config = UpdateConfig::default();
        let version = Version::parse("0.85.3").unwrap();
        config.set_pin(version.clone(), Some("Testing".to_string()), false);

        assert!(config.is_pinned());
        assert_eq!(config.pinned_version(), Some(&version));
        assert!(!config.should_auto_unpin());

        config.clear_pin();
        assert!(!config.is_pinned());
    }

    #[test]
    fn test_auto_unpin() {
        let mut config = UpdateConfig::default();
        let version = Version::parse("0.85.3").unwrap();
        config.set_pin(version, Some("Temporary".to_string()), true);

        assert!(config.is_pinned());
        assert!(config.should_auto_unpin());
    }

    #[test]
    fn test_deserialize_with_unknown_fields() {
        // Configs from older versions may contain removed fields like
        // keep_backup, auto_rollback, or mirrors. serde(ignore) via
        // deny_unknown_fields=false (the default) silently skips them.
        let toml = r#"
channel = "stable"
check_interval_hours = 12
download_timeout_secs = 60
keep_backup = true
auto_rollback = false
"#;
        let config: UpdateConfig = toml::from_str(toml).unwrap();
        assert_eq!(config.check_interval_hours, 12);
    }
}
