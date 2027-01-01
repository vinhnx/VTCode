//! Cheap workspace environment-delta observability.
//!
//! Long-horizon agents operate in a *changing environment*: files are written,
//! processes mutate state, git trees move. The harness needs a fast way to
//! detect that the environment drifted between turns so it can re-ground
//! assumptions instead of trusting a stale picture.
//!
//! [`WorkspaceSnapshot`] captures a lightweight fingerprint of every tracked
//! file (size + mtime + a short content hash of the head), and [`diff`]
//! computes added/changed/removed paths. Snapshots are cheap enough to take at
//! each turn boundary and to persist as a derived view.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A compact fingerprint of a single file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    /// Size in bytes.
    size: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    mtime_ns: i64,
    /// FNV-1a hash of the file's first 4096 bytes.
    head_hash: u64,
}

/// A point-in-time fingerprint of a workspace's tracked files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    /// `relative_path -> stat`, sorted for stable diffs.
    files: BTreeMap<String, FileStat>,
    /// RFC3339 capture timestamp.
    captured_at: String,
}

/// The difference between two workspace snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotDelta {
    /// Paths present in `new` but not `old`.
    added: Vec<String>,
    /// Paths present in both but with a different fingerprint.
    changed: Vec<String>,
    /// Paths present in `old` but not `new`.
    removed: Vec<String>,
}
