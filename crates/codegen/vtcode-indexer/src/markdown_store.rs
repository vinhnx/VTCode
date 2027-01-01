#![expect(unused_results, reason = "Lock and storage cleanup is best effort.")]

//! Markdown-backed storage utilities extracted from VT Code.
//!
//! This module provides lightweight persistence helpers that serialize
//! structured data into Markdown files with embedded JSON and YAML blocks.
//! It also exposes simple project and cache managers built on top of the
//! markdown storage abstraction so command-line tools can persist
//! human-readable state without requiring a database.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use fs2::FileExt;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::atomic_write::{canonical_storage_dir, contained_record_path, reject_symlink_destination, write_atomic};

/// Simple markdown storage manager
#[derive(Clone)]
pub struct MarkdownStorage {
    storage_dir: PathBuf,
}

impl MarkdownStorage {
    /// Create a new markdown storage instance rooted at `storage_dir`.
    fn new(storage_dir: PathBuf) -> Self {
        Self { storage_dir }
    }

    /// Initialize storage directory
    fn init(&self) -> Result<()> {
        canonical_storage_dir(&self.storage_dir)?;
        Ok(())
    }

    /// Store data as markdown
    fn store<T: Serialize>(&self, key: &str, data: &T, title: &str) -> Result<()> {
        let file_path = self.storage_path(key)?;
        let markdown = self.serialize_to_markdown(data, title)?;
        write_with_lock(&file_path, markdown.as_bytes())
    }

    /// Resolve `key` to the record path inside the canonical storage dir.
    ///
    /// Keys must be single file names: separators, parent components, and
    /// absolute paths fail closed so record operations cannot escape the
    /// store when names arrive from workspaces or CLI input.
    fn storage_path(&self, key: &str) -> Result<PathBuf> {
        contained_record_path(&self.storage_dir, key, "md")
    }

    fn serialize_to_markdown<T: Serialize>(&self, data: &T, title: &str) -> Result<String> {
        let json = serde_json::to_string_pretty(data)?;
        let yaml = serde_saphyr::to_string(data)?;

        let markdown = format!(
            "# {}\n\n\
            ## JSON\n\n\
            ```json\n\
            {}\n\
            ```\n\n\
            ## YAML\n\n\
            ```yaml\n\
            {}\n\
            ```\n\n\
            ## Raw Data\n\n\
            {}\n",
            title,
            json,
            yaml,
            self.format_raw_data(data)
        );

        Ok(markdown)
    }

    fn format_raw_data<T: Serialize>(&self, data: &T) -> String {
        match serde_json::to_value(data) {
            Ok(serde_json::Value::Object(map)) => {
                let mut lines = Vec::with_capacity(map.len());
                for (key, value) in map {
                    lines.push(format!("- **{}**: {}", key, self.format_value(&value)));
                }
                lines.join("\n")
            }
            _ => "Complex data structure".to_string(),
        }
    }

    fn format_value(&self, value: &serde_json::Value) -> String {
        match value {
            serde_json::Value::String(s) => format!("\"{s}\""),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Array(arr) => format!("[{} items]", arr.len()),
            serde_json::Value::Object(obj) => format!("{{{} fields}}", obj.len()),
            serde_json::Value::Null => "null".to_string(),
        }
    }
}

fn write_with_lock(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("storage path {} has no parent", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow::anyhow!("storage path {} has no file name", path.display()))?;
    reject_symlink_destination(path)?;

    // Lock the destination inode itself while the bytes land atomically:
    // the destination is never truncated in place, so readers observe the
    // old or the new record but never a mix, and a failed write keeps the
    // last committed record instead of a torn one. A writer that opens the
    // path after our rename locks the new inode instead, so overlapping
    // writes resolve as last-writer-wins between complete files.
    let lock = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("Failed to open file at {}", path.display()))?;

    FileExt::lock_exclusive(&lock)
        .with_context(|| format!("Failed to acquire exclusive lock for {}", path.display()))?;

    let result = write_atomic(parent, file_name, data);

    FileExt::unlock(&lock).with_context(|| format!("Failed to release exclusive lock for {}", path.display()))?;
    result
}

/// Simple project metadata storage
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectData {
    name: String,
    pub description: Option<String>,
    version: String,
    tags: Vec<String>,
    metadata: IndexMap<String, String>,
}

impl ProjectData {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            description: None,
            version: "1.0.0".to_string(),
            tags: vec![],
            metadata: IndexMap::new(),
        }
    }
}

/// Project storage using markdown
#[derive(Clone)]
pub struct ProjectStorage {
    storage: MarkdownStorage,
}

impl ProjectStorage {
    fn new(storage_dir: PathBuf) -> Self {
        Self { storage: MarkdownStorage::new(storage_dir) }
    }

    fn init(&self) -> Result<()> {
        self.storage.init()
    }

    fn save_project(&self, project: &ProjectData) -> Result<()> {
        self.storage
            .store(&project.name, project, &format!("Project: {}", project.name))
    }
}

/// Simple project manager that orchestrates project metadata persistence.
#[derive(Clone)]
pub struct SimpleProjectManager {
    storage: ProjectStorage,
    project_root: PathBuf,
}

impl SimpleProjectManager {
    /// Construct a project manager that stores metadata under
    /// `<workspace_root>/.vtcode/projects`.
    pub fn new(workspace_root: PathBuf) -> Self {
        let project_root = workspace_root.join(".vtcode").join("projects");
        Self::with_project_root(project_root)
    }

    /// Construct a manager with a caller-supplied project storage root.
    fn with_project_root(project_root: PathBuf) -> Self {
        let storage = ProjectStorage::new(project_root.clone());
        Self { storage, project_root }
    }

    /// Initialize the project manager
    pub fn init(&self) -> Result<()> {
        self.storage.init()
    }

    /// Create a new project
    pub fn create_project(&self, name: &str, description: Option<&str>) -> Result<()> {
        let mut project = ProjectData::new(name);
        project.description = description.map(ToString::to_string);

        self.storage.save_project(&project)?;
        Ok(())
    }

    /// Update project metadata
    pub fn update_project(&self, project: &ProjectData) -> Result<()> {
        self.storage.save_project(project)
    }

    /// Get project data directory
    pub fn project_data_dir(&self, project_name: &str) -> PathBuf {
        self.project_root.join(project_name)
    }

    /// Get project config directory
    pub fn config_dir(&self, project_name: &str) -> PathBuf {
        self.project_data_dir(project_name).join("config")
    }

    /// Get project cache directory
    pub fn cache_dir(&self, project_name: &str) -> PathBuf {
        self.project_data_dir(project_name).join("cache")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn project_names_cannot_escape_the_store() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let projects = SimpleProjectManager::new(temp.path().to_path_buf());
        projects.init()?;
        for name in ["../evil", "..", ".", "", "a/b", "/abs", "a\0b"] {
            assert!(projects.create_project(name, None).is_err(), "{name:?}");
        }
        assert!(!temp.path().join("evil.md").exists());
        assert!(!temp.path().join(".vtcode").join("evil.md").exists());
        projects.create_project("demo", None)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn records_are_not_written_through_symlinks() -> Result<()> {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir()?;
        let victim = temp.path().join("victim.txt");
        fs::write(&victim, "untouched")?;
        let store = MarkdownStorage::new(temp.path().join("store"));
        store.init()?;
        symlink(&victim, temp.path().join("store").join("linked.md"))?;
        assert!(store.store("linked", &"overwrite", "Title").is_err());
        assert_eq!(fs::read_to_string(&victim)?, "untouched");

        let elsewhere = temp.path().join("elsewhere");
        fs::create_dir(&elsewhere)?;
        symlink(&elsewhere, temp.path().join("linked-root"))?;
        let escaped = MarkdownStorage::new(temp.path().join("linked-root"));
        assert!(escaped.store("hello", &"world", "Title").is_err());
        assert!(fs::read_dir(&elsewhere)?.next().is_none());
        Ok(())
    }
}
