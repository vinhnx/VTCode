//! Plugin validation and debugging tools for VT Code
//!
//! Provides utilities for validating plugin manifests, structures, and debugging
//! plugin functionality.

use crate::plugins::{PluginError, PluginManifest, PluginResult};

/// Plugin validator
pub struct PluginValidator;

impl PluginValidator {
    /// Validate a plugin manifest
    pub fn validate_manifest(manifest: &PluginManifest) -> PluginResult<()> {
        // Validate required fields
        if manifest.name.is_empty() {
            return Err(PluginError::ManifestValidationError("Plugin name is required".to_string()));
        }

        // Validate name format (kebab-case)
        if !Self::is_valid_plugin_name(&manifest.name) {
            return Err(PluginError::ManifestValidationError(
                "Plugin name must be in kebab-case (lowercase with hyphens)".to_string(),
            ));
        }

        // Validate version format if present
        if let Some(version) = &manifest.version
            && !Self::is_valid_version(version)
        {
            return Err(PluginError::ManifestValidationError(
                "Plugin version must follow semantic versioning (e.g., 1.0.0)".to_string(),
            ));
        }

        // Validate author if present
        if let Some(author) = &manifest.author
            && author.name.is_empty()
        {
            return Err(PluginError::ManifestValidationError(
                "Plugin author name is required when author is specified".to_string(),
            ));
        }

        Ok(())
    }

    /// Check if a plugin name is valid (kebab-case)
    fn is_valid_plugin_name(name: &str) -> bool {
        // Check if name contains only lowercase letters, numbers, and hyphens
        name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !name.starts_with('-')
            && !name.ends_with('-')
            && !name.is_empty()
    }

    /// Check if a version string is valid semantic version
    fn is_valid_version(version: &str) -> bool {
        // Basic semantic version check (X.Y.Z format)
        let parts: Vec<&str> = version.split('.').collect();
        if parts.len() < 3 {
            return false;
        }

        // Check that each part is numeric
        parts.iter().all(|part| {
            // Handle pre-release versions (e.g., 1.0.0-beta.1)
            let clean_part = part.split('-').next().unwrap_or(part);
            clean_part.chars().all(|c| c.is_ascii_digit())
        })
    }
}
