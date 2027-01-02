//! Safe atomic configuration file writing with smart merging.
//!
//! Provides atomic writes and marker-based config merging to preserve user customizations.

use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;
use tempfile::NamedTempFile;
use vtcode_commons::fs::ensure_dir_exists_sync;

/// Opening marker for a VT Code-managed configuration section.
const VTCODE_BEGIN_MARKER: &str = "BEGIN VTCODE CONFIGURATION";
/// Closing marker for a VT Code-managed configuration section.
const VTCODE_END_MARKER: &str = "END VTCODE CONFIGURATION";

/// Write content to a file atomically using a temp file and rename
///
/// This ensures that the file is never left in a partially-written state
pub(super) fn write_atomic(path: &Path, content: &str) -> Result<()> {
    // Create parent directory if it doesn't exist
    if let Some(parent) = path.parent() {
        ensure_dir_exists_sync(parent).with_context(|| format!("Failed to create directory: {}", parent.display()))?;
    }

    // Create temp file in the same directory for atomic rename
    let temp_file = NamedTempFile::new_in(path.parent().unwrap_or_else(|| Path::new(".")))
        .with_context(|| format!("Failed to create temp file in directory: {}", path.display()))?;

    // Write content to temp file
    temp_file
        .as_file()
        .write_all(content.as_bytes())
        .with_context(|| "Failed to write content to temp file")?;

    // Sync to ensure data is written to disk
    temp_file
        .as_file()
        .sync_all()
        .with_context(|| "Failed to sync temp file to disk")?;

    // Atomically rename temp file to target path
    temp_file
        .persist(path)
        .with_context(|| format!("Failed to write config file: {}", path.display()))?;

    Ok(())
}

/// Merge new VT Code configuration section with existing config
///
/// Removes old VT Code sections and adds the new section, preserving user customizations.
/// Fails without touching anything when the existing markers are unbalanced, so a
/// half-edited section can never silently eat user content.
pub(super) fn merge_with_markers(existing: &str, new_section: &str) -> Result<String> {
    // Remove any existing VT Code section
    let cleaned = remove_vtcode_section(existing)?;

    // Add new VT Code section with markers
    let vtcode_section = wrap_with_markers(new_section);

    // Determine where to insert the new section
    let merged = if cleaned.trim().is_empty() {
        // File is empty, just use the VT Code section
        vtcode_section
    } else {
        // Prepend VT Code section so user-defined settings stay authoritative.
        // Most terminal configs resolve duplicate keys as "last value wins".
        format!("{}\n\n{}", vtcode_section, cleaned.trim_start())
    };

    Ok(merged)
}

/// Remove existing VT Code configuration sections from content
///
/// Fails closed on an unterminated section: returning the truncated text
/// would delete every user line after the stray marker.
fn remove_vtcode_section(content: &str) -> Result<String> {
    let mut result = Vec::new();
    let mut in_vtcode_section = false;

    for line in content.lines() {
        if line.contains(VTCODE_BEGIN_MARKER) {
            in_vtcode_section = true;
            continue;
        }

        if line.contains(VTCODE_END_MARKER) {
            in_vtcode_section = false;
            continue;
        }

        if !in_vtcode_section {
            result.push(line);
        }
    }

    if in_vtcode_section {
        anyhow::bail!(
            "unbalanced VT Code section: found '{VTCODE_BEGIN_MARKER}' without '{VTCODE_END_MARKER}'; refusing to modify the file"
        );
    }

    Ok(result.join("\n"))
}

/// Wrap configuration content with VT Code markers
fn wrap_with_markers(content: &str) -> String {
    format!(
        "# {VTCODE_BEGIN_MARKER}\n# VT Code-managed section - auto-generated\n# Do not edit manually\n{}\n# {VTCODE_END_MARKER}",
        content.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_atomic_write() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("test.conf");

        let content = "test content";
        write_atomic(&path, content).unwrap();

        assert!(path.exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
    }

    #[test]
    fn test_remove_vtcode_section() {
        let content = r#"# User config
user_setting = 1

# BEGIN VTCODE CONFIGURATION
# VT Code-managed section - auto-generated
vtcode_setting = 2
# END VTCODE CONFIGURATION

# More user config
another_setting = 3
"#;

        let result = remove_vtcode_section(content).expect("balanced section strips");

        assert!(!result.contains("vtcode_setting"));
        assert!(result.contains("user_setting"));
        assert!(result.contains("another_setting"));
        assert!(!result.contains("VTCODE CONFIGURATION"));
    }

    #[test]
    fn unterminated_section_fails_closed() {
        let content = "# User config\nuser_setting = 1\n\n# BEGIN VTCODE CONFIGURATION\nvtcode_setting = 2\n";

        let result = remove_vtcode_section(content);
        assert!(result.is_err(), "unterminated section must fail, not truncate user content");

        let merged = merge_with_markers(content, "vtcode_setting = 3");
        assert!(merged.is_err(), "merge must propagate the failure instead of writing");
    }

    #[test]
    fn multiple_balanced_sections_are_all_removed() {
        let content = "# BEGIN VTCODE CONFIGURATION\nold = 1\n# END VTCODE CONFIGURATION\nuser = 2\n# BEGIN VTCODE CONFIGURATION\nolder = 0\n# END VTCODE CONFIGURATION\n";

        let result = remove_vtcode_section(content).expect("balanced sections strip");

        assert!(!result.contains("old"));
        assert!(result.contains("user = 2"));
    }

    #[test]
    fn test_merge_with_markers() {
        let existing = r#"# User config
user_setting = 1
"#;

        let new_section = "vtcode_setting = 2";

        let result = merge_with_markers(existing, new_section).unwrap();

        assert!(result.contains("user_setting"));
        assert!(result.contains("vtcode_setting"));
        assert!(result.contains(VTCODE_BEGIN_MARKER));
        assert!(result.contains(VTCODE_END_MARKER));
        assert!(
            result.find("vtcode_setting").expect("missing VT Code setting")
                < result.find("user_setting").expect("missing user setting")
        );
    }

    #[test]
    fn test_merge_empty_file() {
        let new_section = "vtcode_setting = 1";

        let result = merge_with_markers("", new_section).unwrap();

        assert!(result.contains("vtcode_setting"));
        assert!(result.contains(VTCODE_BEGIN_MARKER));
    }

    #[test]
    fn test_wrap_with_markers_toml() {
        let content = "setting = 1";
        let result = wrap_with_markers(content);

        assert!(result.starts_with("# BEGIN VTCODE CONFIGURATION"));
        assert!(result.ends_with("# END VTCODE CONFIGURATION"));
        assert!(result.contains("setting = 1"));
    }
}
