//! Attribution of command-caused file writes back to the agent.
//!
//! Command execution is a blind spot for the tool-mediated write bookkeeping
//! (`record_agent_write_*`): a formatter, codegen step, or in-place editor
//! rewrites tracked files without the monitor learning about it, so the next
//! edit sees a stale read snapshot and raises a file-conflict dialog even
//! though the agent caused the change.
//!
//! [`EditedFileMonitor::capture_command_write_baseline`] records metadata for
//! every tracked file before a mutating command runs (including a `poll`,
//! `wait`, or `inspect` of a session that command left running), and
//! [`EditedFileMonitor::adopt_command_caused_writes`] adopts the files that
//! changed as agent writes afterwards. Only files that were fresh when the
//! command started are adopted, so an unrelated command never launders a
//! pre-existing external edit.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{EditedFileMonitor, snapshot_path_sync};

/// Metadata-only identity of a path on disk.
///
/// Comparing it before and after an agent command is enough to tell whether
/// the command changed the file without reading its contents. The timestamp
/// keeps nanosecond precision (unlike `FileSnapshot::modified_millis`) so a
/// same-size rewrite inside a single millisecond still counts as a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DiskMetadata {
    exists: bool,
    size_bytes: u64,
    modified_nanos: Option<u128>,
}

impl DiskMetadata {
    /// Whether this metadata is consistent with the monitor's last known
    /// snapshot of the path.
    ///
    /// The snapshot keeps millisecond timestamps, so compare at that precision
    /// (the disk value still keeps nanoseconds for the before/after
    /// comparison). Deletions ignore size and timestamp.
    fn matches_snapshot(&self, known: SnapshotMetadata) -> bool {
        if self.exists != known.exists {
            return false;
        }
        if !self.exists {
            return true;
        }
        self.size_bytes == known.size_bytes
            && self.modified_nanos.map(|nanos| nanos / 1_000_000) == known.modified_millis
    }
}

/// The parts of a [`super::FileSnapshot`] needed to validate disk metadata.
#[derive(Clone, Copy, Debug)]
struct SnapshotMetadata {
    exists: bool,
    size_bytes: u64,
    modified_millis: Option<u128>,
}

impl SnapshotMetadata {
    fn from_snapshot(snapshot: &super::FileSnapshot) -> Self {
        Self {
            exists: snapshot.exists,
            size_bytes: snapshot.size_bytes,
            modified_millis: snapshot.modified_millis,
        }
    }

    /// A real on-disk snapshot carries a timestamp. Snapshots synthesized from
    /// agent-written content do not, so their contents cannot be checked
    /// against metadata alone.
    fn has_disk_identity(&self) -> bool {
        !self.exists || self.modified_millis.is_some()
    }
}

#[derive(Clone, Debug)]
struct CommandWriteBaselineEntry {
    path: PathBuf,
    metadata: Option<DiskMetadata>,
    adoptable: bool,
}

/// Disk state of every tracked file captured before an agent command runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct CommandWriteBaseline {
    entries: Vec<CommandWriteBaselineEntry>,
}

impl EditedFileMonitor {
    /// Capture the on-disk metadata of every tracked file before an agent
    /// command runs.
    ///
    /// Only metadata is read, so the cost is one `stat` per tracked path.
    /// `adoptable` records whether the agent's last read snapshot matched the
    /// last observed disk contents *and* the path still matches the metadata
    /// the monitor last saw. A file that was already stale when the command
    /// started keeps its conflict, because the command did not cause that
    /// change and adopting it would launder an external edit.
    pub(crate) async fn capture_command_write_baseline(&self) -> CommandWriteBaseline {
        let entries = {
            let state = self.inner.state.lock();
            state
                .tracked_files
                .iter()
                .map(|(path, entry)| {
                    let monitor_fresh = entry
                        .last_read_snapshot
                        .as_ref()
                        .zip(entry.last_known_disk_snapshot.as_ref())
                        .is_some_and(|(read, known)| read.same_contents(known));
                    let known = entry.last_known_disk_snapshot.as_ref().map(SnapshotMetadata::from_snapshot);
                    (path.clone(), monitor_fresh, known)
                })
                .collect::<Vec<_>>()
        };
        if entries.is_empty() {
            return CommandWriteBaseline::default();
        }

        let entries = match tokio::task::spawn_blocking(move || {
            let entries = entries
                .into_iter()
                .map(|(path, monitor_fresh, known)| {
                    let metadata = read_disk_metadata(&path).ok();
                    let adoptable = monitor_fresh
                        && known.is_none_or(|known| {
                            if known.has_disk_identity() {
                                // A real read recorded the disk metadata; if the
                                // path no longer matches it, an external edit
                                // landed before the command and must stay a
                                // conflict.
                                metadata.is_some_and(|disk| disk.matches_snapshot(known))
                            } else {
                                // Synthesized agent-write snapshot: contents
                                // cannot be checked from metadata, so trust the
                                // monitor's fresh belief.
                                true
                            }
                        });
                    CommandWriteBaselineEntry { path, metadata, adoptable }
                })
                .collect::<Vec<_>>();
            // A same-size write in the tick of an earlier one would be
            // invisible, and later reported as an external conflict.
            if let Some(newest) = entries
                .iter()
                .filter_map(|entry| entry.metadata.as_ref()?.modified_nanos)
                .max()
                .and_then(|nanos| u64::try_from(nanos).ok())
            {
                vtcode_commons::fs::wait_out_mtime_tick(UNIX_EPOCH + Duration::from_nanos(newest));
            }
            entries
        })
        .await
        {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!(error = %err, "Failed to capture command-write baseline");
                return CommandWriteBaseline::default();
            }
        };

        CommandWriteBaseline { entries }
    }

    /// Adopt disk changes produced by a completed agent command as agent
    /// writes, so the next edit does not report a self-inflicted conflict.
    ///
    /// Only files whose metadata changed during the command and that were
    /// fresh before it are adopted. Content is read only for those files.
    /// Returns the number of adopted paths.
    pub(crate) async fn adopt_command_caused_writes(&self, baseline: CommandWriteBaseline) -> Result<usize> {
        if baseline.entries.is_empty() {
            return Ok(0);
        }

        let changed = tokio::task::spawn_blocking(move || {
            let mut changed = Vec::new();
            for entry in baseline.entries {
                if !entry.adoptable {
                    continue;
                }
                let Some(before) = entry.metadata else {
                    continue;
                };
                let Ok(after) = read_disk_metadata(&entry.path) else {
                    continue;
                };
                if before == after {
                    continue;
                }
                if let Ok(snapshot) = snapshot_path_sync(&entry.path) {
                    changed.push((entry.path, snapshot));
                }
            }
            changed
        })
        .await
        .context("Failed to join command-write reconciliation task")?;

        let adopted = changed.len();
        if adopted == 0 {
            return Ok(0);
        }

        let mut state = self.inner.state.lock();
        for (path, snapshot) in changed {
            let Some(entry) = state.tracked_files.get_mut(&path) else {
                continue;
            };
            entry.last_read_snapshot = Some(snapshot.clone());
            entry.last_known_disk_snapshot = Some(snapshot.clone());
            entry.last_agent_write_snapshot = Some(snapshot);
            entry.stale_conflict = None;
        }

        Ok(adopted)
    }
}

fn read_disk_metadata(path: &Path) -> Result<DiskMetadata> {
    let absent = DiskMetadata { exists: false, size_bytes: 0, modified_nanos: None };
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(DiskMetadata {
            exists: true,
            size_bytes: metadata.len(),
            modified_nanos: metadata.modified().ok().and_then(system_time_to_nanos),
        }),
        // Directories and other non-regular files are treated as absent, the
        // same way `snapshot_path_sync` classifies them. Directory mtime churn
        // from sibling entries must not look like a change to the path itself.
        Ok(_) => Ok(absent),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(absent),
        Err(err) => Err(err).with_context(|| format!("Failed to read metadata for {}", path.display())),
    }
}

fn system_time_to_nanos(time: SystemTime) -> Option<u128> {
    time.duration_since(UNIX_EPOCH).ok().map(|duration| duration.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::{DiskMetadata, SnapshotMetadata};

    #[test]
    fn metadata_drift_before_the_command_is_not_fresh() {
        let known = SnapshotMetadata {
            exists: true,
            size_bytes: 7,
            modified_millis: Some(1_000),
        };
        let matching = DiskMetadata {
            exists: true,
            size_bytes: 7,
            // Same millisecond; the sub-millisecond remainder is ignored.
            modified_nanos: Some(1_000_999_999),
        };
        assert!(matching.matches_snapshot(known));

        let drifted = DiskMetadata {
            exists: true,
            size_bytes: 7,
            modified_nanos: Some(1_001_000_000),
        };
        assert!(!drifted.matches_snapshot(known));

        let deleted = DiskMetadata { exists: false, size_bytes: 0, modified_nanos: None };
        assert!(!deleted.matches_snapshot(known));
    }
}
