//! Index record types shared by the indexer, its storage, and its snapshot format.

use serde::{Deserialize, Serialize};

/// Simple file index entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileIndex {
    /// File path.
    pub(crate) path: String,
    /// File content hash for change detection.
    pub(crate) hash: String,
    /// Last modified timestamp.
    pub(crate) modified: u64,
    /// Subsecond part of the modification time; absent in legacy entries.
    #[serde(default)]
    pub(crate) modified_nanos: Option<u32>,
    /// File size.
    pub(crate) size: u64,
    /// Language/extension.
    pub(crate) language: String,
    /// Simple tags.
    pub(crate) tags: Vec<String>,
}

/// Simple search result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub(crate) file_path: String,
    pub(crate) line_number: usize,
    pub(crate) line_content: String,
    pub(crate) matches: Vec<String>,
}
