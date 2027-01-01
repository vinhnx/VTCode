use std::path::Path;

use anyhow::{Context, Result};
use vtcode_core::config::WorkspaceTrustLevel;
use vtcode_core::utils::dot_config::{load_workspace_trust_level, update_workspace_trust};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTrustSyncOutcome {
    AlreadyMatches(WorkspaceTrustLevel),
    Upgraded {
        previous: Option<WorkspaceTrustLevel>,
        new: WorkspaceTrustLevel,
    },
    SkippedDowngrade(WorkspaceTrustLevel),
}

/// Raise the saved trust level of `workspace` to the configured one. Never
/// lowers full-auto trust.
pub(crate) async fn synchronize_workspace_trust(
    workspace: &Path,
    desired_level: WorkspaceTrustLevel,
) -> Result<WorkspaceTrustSyncOutcome> {
    let current_level = load_workspace_trust_level(workspace)
        .await
        .context("Failed to load user configuration for trust sync")?;

    if let Some(level) = current_level {
        if level == desired_level {
            return Ok(WorkspaceTrustSyncOutcome::AlreadyMatches(level));
        }

        if level == WorkspaceTrustLevel::FullAuto && desired_level == WorkspaceTrustLevel::ToolsPolicy {
            return Ok(WorkspaceTrustSyncOutcome::SkippedDowngrade(level));
        }
    }

    update_workspace_trust(workspace, desired_level)
        .await
        .context("Failed to persist workspace trust sync")?;

    Ok(WorkspaceTrustSyncOutcome::Upgraded { previous: current_level, new: desired_level })
}
