//! Configuration backup and restore system.
//!
//! Provides timestamped backups with retention policies to safely modify terminal configs.

use anyhow::{Context, Result};
use chrono::Local;
use std::fs;
use std::path::{Path, PathBuf};
use vtcode_commons::fs::ensure_dir_exists_sync;

/// Maximum number of backups to retain per config file
const MAX_BACKUPS: usize = 5;

/// Create a timestamped backup of the config file
///
/// Returns the path to the created backup file
pub(super) fn backup_config(config_path: &Path) -> Result<PathBuf> {
    // Check if config file exists
    if !config_path.exists() {
        anyhow::bail!("Config file does not exist: {}", config_path.display());
    }

    // Generate backup path with timestamp
    let backup_path = generate_backup_path(config_path)?;

    // Create parent directory if needed
    if let Some(parent) = backup_path.parent() {
        ensure_dir_exists_sync(parent)
            .with_context(|| format!("Failed to create backup directory: {}", parent.display()))?;
    }

    // Copy config to backup
    fs::copy(config_path, &backup_path).with_context(|| {
        format!("Failed to backup config from {} to {}", config_path.display(), backup_path.display())
    })?;

    // Cleanup old backups
    cleanup_old_backups(config_path)?;

    Ok(backup_path)
}

/// List all available backups for a config file
fn list_backups(config_path: &Path) -> Result<Vec<PathBuf>> {
    let config_name = config_path.file_name().context("Invalid config path")?.to_string_lossy();

    let config_dir = config_path.parent().context("Config file has no parent directory")?;

    if !config_dir.exists() {
        return Ok(Vec::new());
    }

    // Match pattern: config_name.vtcode_backup_YYYYMMDD_HHMMSS. The full
    // delimiter is part of the prefix so `alacritty.toml` never matches
    // backups of `alacritty.toml.bak` sharing the directory.
    let expected_prefix = format!("{config_name}.vtcode_backup_");
    let mut backups = Vec::new();

    for entry in
        fs::read_dir(config_dir).with_context(|| format!("Failed to read directory: {}", config_dir.display()))?
    {
        let entry = entry.with_context(|| "Failed to read directory entry")?;
        let file_name = entry.file_name();
        let file_name_str = file_name.to_string_lossy();

        if file_name_str.starts_with(&expected_prefix) {
            backups.push(entry.path());
        }
    }

    // Sort by modification time (newest first)
    backups.sort_by(|a, b| {
        let a_meta = fs::metadata(a).ok();
        let b_meta = fs::metadata(b).ok();
        let a_modified = a_meta
            .as_ref()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let b_modified = b_meta
            .as_ref()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);

        match b_modified.cmp(&a_modified) {
            std::cmp::Ordering::Equal => b
                .file_name()
                .and_then(|name| name.to_str())
                .cmp(&a.file_name().and_then(|name| name.to_str())),
            other => other,
        }
    });

    Ok(backups)
}

/// Clean up old backups, keeping only the most recent MAX_BACKUPS
fn cleanup_old_backups(config_path: &Path) -> Result<()> {
    let backups = list_backups(config_path)?;

    // Remove backups beyond MAX_BACKUPS
    for backup in backups.iter().skip(MAX_BACKUPS) {
        fs::remove_file(backup).with_context(|| format!("Failed to remove old backup: {}", backup.display()))?;
    }

    Ok(())
}

/// Generate a timestamped backup path
fn generate_backup_path(config_path: &Path) -> Result<PathBuf> {
    let timestamp = Local::now().format("%Y%m%d_%H%M%S_%6f");

    let config_name = config_path.file_name().context("Invalid config path")?.to_string_lossy();

    let backup_name = format!("{config_name}.vtcode_backup_{timestamp}");
    let parent = config_path.parent().context("Config file has no parent directory")?;

    let mut backup_path = parent.join(&backup_name);
    let mut collision_suffix: u32 = 0;
    while backup_path.exists() {
        collision_suffix += 1;
        backup_path = parent.join(format!("{backup_name}_{collision_suffix}"));
    }

    Ok(backup_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_list_backups() {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join("test.conf");

        fs::write(&config_path, "content").unwrap();

        // Create multiple backups
        let backup1 = backup_config(&config_path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let backup2 = backup_config(&config_path).unwrap();

        let backups = list_backups(&config_path).unwrap();

        assert_eq!(backups.len(), 2);
        // Newest should be first
        assert_eq!(backups[0], backup2);
        assert_eq!(backups[1], backup1);
    }

    #[test]
    fn test_cleanup_old_backups() {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join("test.conf");

        fs::write(&config_path, "content").unwrap();

        // Create more than MAX_BACKUPS
        for _ in 0..7 {
            backup_config(&config_path).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let backups = list_backups(&config_path).unwrap();

        // Should only have MAX_BACKUPS (5) remaining
        assert_eq!(backups.len(), MAX_BACKUPS);
    }

    #[test]
    fn cleanup_preserves_backups_of_other_configs_sharing_the_dir() {
        let temp_dir = TempDir::new().unwrap();
        let main_path = temp_dir.path().join("alacritty.toml");
        let sibling_path = temp_dir.path().join("alacritty.toml.bak");
        fs::write(&main_path, "main").unwrap();
        fs::write(&sibling_path, "sibling").unwrap();

        backup_config(&main_path).unwrap();
        for _ in 0..6 {
            backup_config(&sibling_path).unwrap();
        }

        cleanup_old_backups(&main_path).unwrap();

        assert_eq!(list_backups(&main_path).unwrap().len(), 1);
        assert_eq!(
            list_backups(&sibling_path).unwrap().len(),
            MAX_BACKUPS,
            "cleanup for one config must not delete a sibling config's backups"
        );
    }

    #[test]
    fn test_backup_nonexistent_file() {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join("nonexistent.conf");

        let result = backup_config(&config_path);

        result.unwrap_err();
    }
}
