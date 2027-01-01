//! Turn metadata for LLM requests
//!
//! This module provides utilities for building turn metadata headers that are
//! sent with LLM requests, similar to OpenAI Codex PR #10145. The metadata
//! includes workspace information like git remote URLs and commit hash.

use crate::git_info::{self};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// Workspace information included in turn metadata
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkspaceInfo {
    /// Git remote URLs keyed by remote name
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub(crate) remote_urls: BTreeMap<String, String>,
    /// HEAD commit hash
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) commit_hash: Option<String>,
    /// Repository root path
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) repo_root: Option<String>,
}

/// Turn metadata structure sent as X-Turn-Metadata header
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TurnMetadata {
    /// Workspace information
    pub(crate) workspace: WorkspaceInfo,
}

/// Build turn metadata as a serde_json::Value for direct use in LLM requests.
///
/// # Arguments
/// * `cwd` - The working directory to collect metadata from
///
/// # Returns
/// A serde_json::Value containing the turn metadata, or Null if
/// metadata collection fails or the directory is not in a git repository.
pub(crate) fn build_turn_metadata_value(cwd: &Path) -> Result<Value> {
    if !git_info::is_git_repo(cwd) {
        return Ok(Value::Null);
    }

    let git_info = git_info::collect_git_info(cwd)?;

    let metadata = TurnMetadata {
        workspace: WorkspaceInfo {
            remote_urls: git_info.remotes,
            commit_hash: git_info.head_commit,
            repo_root: git_info.repo_root,
        },
    };

    let value = serde_json::to_value(metadata)?;
    Ok(value)
}

/// Build turn metadata with a timeout to avoid blocking turn execution.
///
/// Returns `Ok(None)` when metadata is unavailable or times out.
pub async fn build_turn_metadata_value_with_timeout(cwd: &Path, timeout: Duration) -> Result<Option<Value>> {
    let cwd = cwd.to_path_buf();
    let handle = tokio::task::spawn_blocking(move || build_turn_metadata_value(&cwd));
    match tokio::time::timeout(timeout, handle).await {
        Ok(join_result) => {
            let value = join_result.context("Turn metadata task failed")??;
            if value.is_null() { Ok(None) } else { Ok(Some(value)) }
        }
        Err(_) => {
            tracing::debug!("Turn metadata collection timed out");
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_build_turn_metadata_value() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let value = build_turn_metadata_value(&repo_root).unwrap();

        assert!(!value.is_null());
        assert!(value.get("workspace").is_some());
    }

    #[test]
    fn test_workspace_info_serialization() {
        let mut remotes = BTreeMap::new();
        remotes.insert("origin".to_string(), "https://github.com/user/repo.git".to_string());

        let workspace = WorkspaceInfo {
            remote_urls: remotes,
            commit_hash: Some("abc1234".to_string()),
            repo_root: Some("/path/to/repo".to_string()),
        };

        let json = serde_json::to_string(&workspace).unwrap();
        assert!(json.contains("origin"));
        assert!(json.contains("abc1234"));
        assert!(json.contains("/path/to/repo"));
    }

    #[test]
    fn test_empty_remotes_skipped() {
        let workspace = WorkspaceInfo {
            commit_hash: Some("abc1234".to_string()),
            ..Default::default()
        };

        let json = serde_json::to_string(&workspace).unwrap();
        // Empty remotes should be skipped due to skip_serializing_if
        assert!(!json.contains("remote_urls"));
        assert!(json.contains("commit_hash"));
    }
}
