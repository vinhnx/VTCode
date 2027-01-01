//! Dotfile protection configuration.
//!
//! Provides comprehensive protection for hidden configuration files (dotfiles)
//! to prevent automatic or implicit modifications by AI agents or automated tools.

use crate::env_helpers::default_true;
use indexmap::IndexSet;
use serde::{Deserialize, Serialize};
use vtcode_commons::VtCodePaths;

/// Dotfile protection configuration.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DotfileProtectionConfig {
    /// Enable dotfile protection globally.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Require explicit user confirmation for any dotfile modification.
    #[serde(default = "default_true")]
    pub require_explicit_confirmation: bool,

    /// Enable immutable audit logging of all dotfile access attempts.
    #[serde(default = "default_true")]
    pub audit_logging_enabled: bool,

    /// Path to the audit log file.
    #[serde(default = "default_audit_log_path")]
    pub audit_log_path: String,

    /// Whitelisted dotfiles that can be modified (after secondary confirmation).
    #[serde(default)]
    pub whitelist: IndexSet<String>,

    /// Additional file patterns to protect. Hidden files are always protected.
    #[serde(default)]
    pub additional_protected_patterns: Vec<String>,

    /// Secondary authentication required for whitelisted files.
    #[serde(default = "default_true")]
    pub require_secondary_auth_for_whitelist: bool,
}

impl Default for DotfileProtectionConfig {
    fn default() -> Self {
        Self {
            enabled: default_true(),
            require_explicit_confirmation: default_true(),
            audit_logging_enabled: default_true(),
            audit_log_path: default_audit_log_path(),
            whitelist: IndexSet::new(),
            additional_protected_patterns: Vec::new(),
            require_secondary_auth_for_whitelist: default_true(),
        }
    }
}

#[inline]
fn default_audit_log_path() -> String {
    VtCodePaths::resolve()
        .and_then(|paths| paths.state_path("audit/dotfiles.log"))
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| String::from("state/vtcode/audit/dotfiles.log"))
}

impl DotfileProtectionConfig {
    /// Check if a file path matches a protected dotfile pattern.
    pub fn is_protected(&self, path: &str) -> bool {
        if !self.enabled {
            return false;
        }

        // Normalize Windows separators first: nested-dotdir detection splits
        // on `/`, so without this `C:\u\.ssh\config` would evade every check.
        // On Unix a literal backslash can only widen matches (fail-closed).
        let normalized = path.replace('\\', "/");
        let path = normalized.as_str();
        let filename = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);

        path.split('/').any(|part| part.starts_with('.') && !matches!(part, "." | ".."))
            || self
                .additional_protected_patterns
                .iter()
                .any(|pattern| Self::matches_pattern(path, pattern) || Self::matches_pattern(filename, pattern))
    }

    /// Check if a file is in the whitelist.
    ///
    /// Compares separator-normalized forms on both sides, so a whitelist
    /// entry written with `\` still matches the same path written with `/`
    /// (whitelisted files face the stronger secondary-auth gate, so a missed
    /// match would weaken protection).
    pub fn is_whitelisted(&self, path: &str) -> bool {
        let normalized = path.replace('\\', "/");
        let filename = std::path::Path::new(&normalized)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&normalized);
        self.whitelist.iter().any(|entry| {
            let entry_normalized = entry.replace('\\', "/");
            let entry_filename = std::path::Path::new(&entry_normalized)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&entry_normalized);
            entry_normalized == normalized || entry_filename == filename
        })
    }

    /// Simple pattern matching with wildcard support.
    fn matches_pattern(path: &str, pattern: &str) -> bool {
        if pattern.contains('*') {
            // Handle wildcard patterns
            if let Some(prefix) = pattern.strip_suffix("/*") {
                path.starts_with(prefix) || path.contains(&format!("/{}/", prefix.trim_start_matches('.')))
            } else if pattern.ends_with(".*") {
                let prefix = &pattern[..pattern.len() - 1];
                path.starts_with(prefix)
            } else {
                // Simple glob matching
                let parts: Vec<&str> = pattern.split('*').collect();
                if parts.len() == 2 {
                    path.starts_with(parts[0]) && path.ends_with(parts[1])
                } else {
                    path == pattern
                }
            }
        } else {
            path == pattern || path.ends_with(&format!("/{pattern}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_protection() {
        let config = DotfileProtectionConfig::default();

        // Should be protected
        assert!(config.is_protected(".gitignore"));
        assert!(config.is_protected(".env"));
        assert!(config.is_protected(".env.local"));
        assert!(config.is_protected(".bashrc"));
        assert!(config.is_protected(".ssh/config"));
        assert!(config.is_protected("/home/user/.npmrc"));
        assert!(config.is_protected("/home/user/.bunfig.toml"));
        assert!(config.is_protected("./project/.vscode/settings.json"));

        // Should not be protected (not dotfiles)
        assert!(!config.is_protected("README.md"));
        assert!(!config.is_protected("src/main.rs"));
        assert!(!config.is_protected("./docker/../src/main.rs"));
    }

    #[test]
    fn additional_patterns_protect_visible_files() {
        let config = DotfileProtectionConfig {
            additional_protected_patterns: vec!["secrets.*".into()],
            ..Default::default()
        };
        assert!(config.is_protected("deploy/secrets.yaml"));
        assert!(!config.is_protected("deploy/values.yaml"));
    }

    #[test]
    fn test_whitelist() {
        let mut config = DotfileProtectionConfig::default();
        config.whitelist.insert(".gitignore".into());

        assert!(config.is_whitelisted(".gitignore"));
        assert!(!config.is_whitelisted(".env"));
    }

    #[test]
    fn test_disabled_protection() {
        let config = DotfileProtectionConfig { enabled: false, ..Default::default() };

        assert!(!config.is_protected(".gitignore"));
        assert!(!config.is_protected(".env"));
    }

    #[test]
    fn test_pattern_matching() {
        assert!(DotfileProtectionConfig::matches_pattern(".env.local", ".env.*"));
        assert!(DotfileProtectionConfig::matches_pattern(".env.production", ".env.*"));
        assert!(DotfileProtectionConfig::matches_pattern(".vscode/settings.json", ".vscode/*"));
    }

    #[test]
    fn test_windows_separators_do_not_evade_detection() {
        let config = DotfileProtectionConfig::default();

        assert!(config.is_protected("C:\\Users\\test\\.ssh\\config"));
        assert!(config.is_protected(".ssh\\known_hosts"));
        assert!(config.is_protected("C:\\Users\\test\\.env"));
        assert!(!config.is_protected("C:\\Users\\test\\README.md"));
        assert!(!config.is_protected("C:\\Users\\test\\src\\main.rs"));
    }

    #[test]
    fn test_whitelist_matches_across_separator_styles() {
        let mut config = DotfileProtectionConfig::default();
        config.whitelist.insert("C:\\Users\\test\\.gitignore".into());

        assert!(config.is_whitelisted("C:\\Users\\test\\.gitignore"));
        assert!(config.is_whitelisted("C:/Users/test/.gitignore"));
    }
}
