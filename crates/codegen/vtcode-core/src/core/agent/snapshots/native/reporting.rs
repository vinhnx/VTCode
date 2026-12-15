//! What a native snapshot capture left out, phrased for the turn-start warning
//! and stored on the snapshot so a later rewind stays honest about coverage.

use std::fs;
use std::path::Path;

use vtcode_commons::canonicalize;

use super::{SnapshotSkippedPath, SnapshotSkippedPaths};

/// One filesnap drop reason as a short human phrase.
fn drop_reason_phrase(reason: filesnap::DropReason) -> String {
    match reason {
        filesnap::DropReason::OverSizeLimit => {
            let mib = filesnap::ScanLimits::default().max_file_bytes / (1024 * 1024);
            format!("larger than the {mib} MiB snapshot size limit")
        }
        filesnap::DropReason::Unreadable => "unreadable".to_string(),
        filesnap::DropReason::NotARegularFile => "not a regular file".to_string(),
    }
}

/// Whether a dropped path is a symlink whose target resolves inside the
/// workspace.
///
/// Such a link is not a rewind gap: anything inside the workspace is either
/// captured under its real path or deliberately excluded by the scan policy,
/// and filesnap never stores the link entry itself, so naming the link every
/// turn cannot change what /rewind restores. Links that escape the workspace,
/// broken links, sockets and devices stay reported because the workspace
/// policy does not cover them.
fn covered_workspace_symlink(workspace: &Path, path: &Path) -> bool {
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return false;
    }
    canonicalize(path).is_ok_and(|target| target.starts_with(workspace))
}

/// Stop reporting workspace-internal symlinks as skipped paths.
///
/// filesnap never stores symlinks, so a tracked bridge like `.claude/skills`
/// (a relative link to `.agents/skills`) lands in the turn-start capture as a
/// `NotARegularFile` drop. Warning about it every turn points the user at a
/// gap that does not exist. Only a fully sampled drop set is filtered: when
/// filesnap's bounded sample cannot account for every drop, suppressing the
/// links it does show would leave an unnamed residual count the user cannot
/// act on.
pub(in crate::core::agent::snapshots) fn suppress_covered_symlink_drops(
    workspace: &Path,
    stats: &mut filesnap::CheckpointStats,
) {
    if stats.dropped != stats.sample.len() {
        return;
    }
    let mut suppressed = 0usize;
    stats.sample.retain(|(path, reason)| {
        let covered =
            matches!(reason, filesnap::DropReason::NotARegularFile) && covered_workspace_symlink(workspace, path);
        suppressed += usize::from(covered);
        !covered
    });
    stats.dropped = stats.dropped.saturating_sub(suppressed);
}

/// Record what a capture left out: the exact dropped count plus filesnap's
/// bounded sample, relativized for display. Stored on the snapshot and
/// carried by the lease so both the turn-start warning and a later rewind
/// can stay honest about coverage.
pub(in crate::core::agent::snapshots) fn skipped_paths_record(
    workspace: &Path,
    checkpoint: &filesnap::Checkpoint,
) -> SnapshotSkippedPaths {
    SnapshotSkippedPaths {
        total: checkpoint.stats.dropped,
        sample: checkpoint
            .stats
            .sample
            .iter()
            .map(|(path, reason)| SnapshotSkippedPath {
                path: path
                    .strip_prefix(workspace)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace('\\', "/"),
                reason: drop_reason_phrase(*reason),
            })
            .collect(),
    }
}
