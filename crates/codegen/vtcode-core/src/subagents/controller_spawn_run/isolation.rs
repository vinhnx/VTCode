//! Fail-closed validation of a spec's requested isolation.
//!
//! A spec that asks for isolation the runtime cannot provide must not run
//! unisolated: the author chose isolation because the agent should not touch
//! the parent's working tree or process. Rejecting the spawn is the only safe
//! answer until the mode is implemented.

use anyhow::{Result, bail};
use vtcode_config::{IsolationMode, SubagentSpec};

/// Where the child will run, which decides which isolation modes are honored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SpawnTarget {
    /// Resolution only; the launch path is not known yet.
    Any,
    /// In-process child task at the given controller depth.
    InProcess { depth: usize },
    /// Background OS subprocess sharing the parent's workspace.
    Subprocess,
}

pub(super) fn ensure_isolation_supported(spec: &SubagentSpec, target: SpawnTarget) -> Result<()> {
    match (spec.isolation, target) {
        (None, _) | (Some(IsolationMode::Worktree), SpawnTarget::Any) => Ok(()),
        (Some(IsolationMode::Full), _) => bail!(
            "Subagent '{}' requests isolation=full, which is not supported yet; use isolation=worktree or remove the field",
            spec.name
        ),
        (Some(IsolationMode::Worktree), SpawnTarget::Subprocess) => bail!(
            "Subagent '{}' requests isolation=worktree, but background subprocess subagents run in the parent's \
             workspace and do not support worktree isolation; run it in the foreground or remove the field",
            spec.name
        ),
        (Some(IsolationMode::Worktree), SpawnTarget::InProcess { depth }) if depth > 0 => bail!(
            "Subagent '{}' requests isolation=worktree, but nested worktree isolation is not supported \
             (child-scoped controllers operate inside the parent's worktree). Use isolation=worktree only \
             at the root delegation level.",
            spec.name
        ),
        (Some(IsolationMode::Worktree), SpawnTarget::InProcess { .. }) => Ok(()),
    }
}
