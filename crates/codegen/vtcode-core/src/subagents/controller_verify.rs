#![allow(
    unused_imports,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use futures::future::select_all;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{Notify, RwLock};

use crate::config::VTCodeConfig;
use crate::config::types::ReasoningEffortLevel;
use crate::core::agent::runner::{AgentRunner, RunnerSettings};
use crate::core::agent::task::Task;
use crate::core::threads::{ThreadBootstrap, ThreadId, ThreadRuntimeHandle, ThreadSnapshot};
use crate::hooks::{LifecycleHookEngine, SessionStartTrigger};
use crate::llm::provider::Message;
use crate::tools::exec_session::ExecSessionManager;
use crate::tools::pty::{PtyManager, PtySize};
use crate::utils::session_archive::{SessionArchive, find_session_by_identifier};
use vtcode_config::SubagentSpec;

use self::background::*;
use self::config::*;
use self::constants::*;
use self::discovery::discover_controller_subagents;
use self::model::*;
use vtcode_config::subagents::SUBAGENT_HARD_CONCURRENCY_LIMIT;

#[allow(
    unused_imports,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::*;

impl SubagentController {
    /// Reconcile a worktree-isolated child: diff → verify → merge → cleanup.
    ///
    /// Uses `WorktreeReconciler::reconcile` in a single `spawn_blocking` call
    /// with the canonical [`HeuristicDiffVerifier`](crate::git::HeuristicDiffVerifier).
    /// This avoids borrowing `&self` across spawn boundaries, which would make
    /// the parent `tokio::spawn` future non-Send due to the recursive spawn
    /// chain through `verify_proposed_change`.
    pub(super) async fn run_worktree_reconciliation(&self, child_id: &str, wt_path: &std::path::Path, wt_name: &str) {
        let ws = self.config.workspace_root.clone();
        let wt_name_owned = wt_name.to_string();
        let wt_path_owned = wt_path.to_path_buf();

        let result = tokio::task::spawn_blocking(move || {
            let reconciler = crate::git::WorktreeReconciler::new(&ws, "main");
            let verifier: Box<dyn crate::git::DiffVerifier + Send + Sync> = Box::new(crate::git::HeuristicDiffVerifier);
            reconciler.reconcile(&wt_name_owned, &wt_path_owned, verifier.as_ref())
        })
        .await;

        match result {
            Ok(Ok(rr)) if rr.approved && rr.merged => {
                tracing::info!(
                    child_id,
                    worktree = %wt_name,
                    reasoning = %rr.reasoning,
                    "Worktree reconciled and merged"
                );
            }
            Ok(Ok(rr)) if !rr.approved => {
                tracing::warn!(
                    child_id,
                    worktree = %wt_name,
                    issues = ?rr.issues,
                    "Verifier rejected worktree changes; skipping merge"
                );
            }
            Ok(Ok(rr)) => {
                tracing::info!(
                    child_id,
                    worktree = %wt_name,
                    reasoning = %rr.reasoning,
                    "Worktree reconciliation completed (no merge needed)"
                );
            }
            Ok(Err(err)) => {
                tracing::warn!(
                    child_id,
                    worktree = %wt_name,
                    error = %err,
                    "Worktree reconciliation failed"
                );
            }
            Err(err) => {
                tracing::warn!(
                    child_id,
                    worktree = %wt_name,
                    error = %err,
                    "Reconciliation spawn_blocking panicked"
                );
            }
        }
    }
}
