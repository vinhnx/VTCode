//! PTY-related ToolRegistry accessors.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;

use anyhow::Result;

use crate::config::PtyConfig;
use crate::tools::exec_session::ExecSessionManager;
use crate::tools::pty::PtyManager;

use super::ToolRegistry;
use super::pty;

/// How long one stopped command may take to report its exit.
const STOP_CONFIRM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const STOP_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(20);

impl ToolRegistry {
    pub fn pty_manager(&self) -> &PtyManager {
        self.pty_sessions.manager()
    }

    pub fn pty_config(&self) -> &PtyConfig {
        self.pty_sessions.config()
    }

    pub fn can_start_pty_session(&self) -> bool {
        self.pty_sessions.can_start_session()
    }

    pub fn start_pty_session(&self) -> Result<pty::PtySessionGuard> {
        self.pty_sessions.start_session()
    }

    pub fn active_pty_sessions(&self) -> usize {
        self.pty_sessions.active_sessions()
    }

    /// Inline-delegating wrapper over [`pty::PtySessionManager::terminate_all_async`].
    /// Returns the inner future directly to avoid an extra coroutine state machine
    /// (per the async-state-machine bloat audit, section 16).
    pub fn terminate_all_pty_sessions_async(&self) -> impl Future<Output = Result<()>> + '_ {
        self.pty_sessions.terminate_all_async()
    }

    /// Terminates every exec session, then retires verification bookkeeping
    /// for the sessions that are actually gone (see
    /// `Self::terminate_exec_sessions_and_observe_cleanup`).
    pub async fn terminate_all_exec_sessions_async(&self) -> Result<()> {
        self.terminate_exec_sessions_and_observe_cleanup(false, false).await
    }

    /// Exit-path variant: terminates every exec session with `Immediate` PTY
    /// semantics (group SIGKILL, no SIGTERM grace window) so user-initiated
    /// exit is not parked ~600 ms per live PTY session.
    pub async fn terminate_all_exec_sessions_for_exit_async(&self) -> Result<()> {
        self.terminate_exec_sessions_and_observe_cleanup(false, true).await
    }

    /// Terminates only foreground exec sessions after a turn interruption,
    /// preserving user-owned background sessions, then retires verification
    /// bookkeeping for the sessions that are actually gone.
    pub async fn terminate_active_exec_sessions_async(&self) -> Result<()> {
        self.terminate_exec_sessions_and_observe_cleanup(true, false).await
    }

    /// Exit-path variant of [`Self::terminate_active_exec_sessions_async`]
    /// using `Immediate` PTY termination.
    pub async fn terminate_active_exec_sessions_for_exit_async(&self) -> Result<()> {
        self.terminate_exec_sessions_and_observe_cleanup(true, true).await
    }

    /// Shared bulk-termination path: snapshots the in-scope session ids,
    /// terminates, then retires verification bookkeeping for the sessions
    /// that are actually gone. Only gone ids are observed so a live mutator
    /// (e.g. when termination partially fails) keeps its pending boundary.
    /// Verification debt (`generation`) is preserved; only the
    /// terminated-session block is released so fresh checks can satisfy it.
    async fn terminate_exec_sessions_and_observe_cleanup(&self, active_only: bool, immediate: bool) -> Result<()> {
        let before = self.scoped_exec_session_ids(active_only).await;
        let result = if immediate {
            if active_only {
                self.exec_sessions.terminate_active_sessions_for_exit_async().await
            } else {
                self.exec_sessions.terminate_all_sessions_for_exit_async().await
            }
        } else if active_only {
            self.exec_sessions.terminate_active_sessions_async().await
        } else {
            self.exec_sessions.terminate_all_sessions_async().await
        };
        self.observe_terminated_exec_sessions(before).await;
        result
    }

    pub fn exec_session_manager(&self) -> ExecSessionManager {
        self.exec_sessions.clone()
    }

    /// Force-stop every foreground exec session and close it (TUI
    /// ForceCancel escape hatch), then retire verification bookkeeping for
    /// the sessions that are actually gone so a force-cancelled mutator
    /// cannot strand `pending_mutation_sessions` forever. Returns
    /// `(stopped, closed, failed)` counts from the session manager.
    /// Background sessions are user-owned and are left alone.
    pub async fn force_cancel_foreground_sessions_and_observe_cleanup(&self) -> (usize, usize, usize) {
        let before = self.scoped_exec_session_ids(true).await;
        let counts = self.exec_sessions.force_cancel_foreground_sessions().await;
        self.observe_terminated_exec_sessions(before).await;
        counts
    }

    /// Force-stop every exec session and close it — background sessions
    /// included — then retire verification bookkeeping for the sessions that
    /// are actually gone. Only the forced teardown ("stop means stop") uses
    /// this: the stop that ends the turn also ends the work background
    /// sessions carry. Returns `(stopped, closed, failed)` counts.
    pub async fn force_cancel_all_sessions_and_observe_cleanup(&self) -> (usize, usize, usize) {
        let before = self.scoped_exec_session_ids(false).await;
        let counts = self.exec_sessions.force_cancel_all_sessions().await;
        self.observe_terminated_exec_sessions(before).await;
        counts
    }

    /// Stop one background command and leave every other session running, then
    /// retire its verification bookkeeping. The ended session stays listed, so
    /// its exit is reported like any other.
    ///
    /// Only commands the user can see as background work are accepted. A
    /// managed background agent owns its session and is stopped through its
    /// controller; stopping the session here would strand that record.
    pub async fn stop_background_exec_session_and_observe_cleanup(&self, session_id: &str) -> Result<()> {
        let listed = self.exec_sessions.background_session_snapshots().await;
        anyhow::ensure!(
            listed.iter().any(|session| session.metadata.id.as_str() == session_id),
            "background command not found"
        );
        self.stop_exec_session_and_observe_cleanup(session_id).await
    }

    /// Stop the command that one tool call started, wherever it runs now, and
    /// leave the turn and every other command running. The call returns with
    /// the output so far and a note that the user stopped the command.
    ///
    /// `call` is the `ExecutionPolicySnapshot::invocation_id` of that call.
    /// Returns `false` when it has no running command.
    pub async fn stop_command_of_call_and_observe_cleanup(&self, call: &str) -> Result<bool> {
        let Some(session_id) = self.exec_sessions.running_session_of_call(call).await else {
            return Ok(false);
        };
        self.stop_exec_session_and_observe_cleanup(session_id.as_str()).await?;
        Ok(true)
    }

    async fn stop_exec_session_and_observe_cleanup(&self, session_id: &str) -> Result<()> {
        if self.exec_sessions.is_session_completed(session_id).await?.is_none() {
            self.exec_sessions.force_terminate_session(session_id).await?;
            // The kill is delivered; the exit is recorded by the session's own
            // waiter. Bookkeeping may only be retired once it has.
            let exit = async {
                loop {
                    match self.exec_sessions.is_session_completed(session_id).await {
                        Ok(None) => tokio::time::sleep(STOP_POLL_INTERVAL).await,
                        Ok(Some(_)) => return Ok(()),
                        // The call that waited for a foreground command removes
                        // its session as soon as it has the result.
                        Err(error) if error.is::<crate::tools::exec_session::ExecSessionNotFound>() => return Ok(()),
                        Err(error) => return Err(error),
                    }
                }
            };
            tokio::time::timeout(STOP_CONFIRM_TIMEOUT, exit)
                .await
                .map_err(|_elapsed| anyhow::anyhow!("the command was told to stop but has not ended yet"))??;
        }
        self.observe_completion_exec_sessions_terminated(&[session_id.to_owned()]);
        Ok(())
    }

    /// Snapshot the ids of in-scope exec sessions (foreground only when
    /// `active_only`) for post-cleanup reconciliation.
    async fn scoped_exec_session_ids(&self, active_only: bool) -> Vec<String> {
        self.exec_sessions
            .list_sessions()
            .await
            .into_iter()
            .filter(|session| !active_only || !session.background)
            .map(|session| session.id.as_str().to_owned())
            .collect()
    }

    /// Retire verification bookkeeping for snapshotted ids that are gone
    /// now. Only gone ids are observed so a live mutator (e.g. when
    /// termination partially fails) keeps its pending boundary. Verification
    /// debt is preserved; only the terminated-session block is released.
    async fn observe_terminated_exec_sessions(&self, before: Vec<String>) {
        if before.is_empty() {
            return;
        }
        let remaining: HashSet<String> = self
            .exec_sessions
            .list_sessions()
            .await
            .into_iter()
            .map(|session| session.id.as_str().to_owned())
            .collect();
        let terminated: Vec<String> = before.into_iter().filter(|id| !remaining.contains(id)).collect();
        if !terminated.is_empty() {
            self.observe_completion_exec_sessions_terminated(&terminated);
        }
    }

    /// Set the active PTY sessions counter for tracking
    pub fn set_active_pty_sessions(&self, counter: Arc<std::sync::atomic::AtomicUsize>) {
        self.exec_sessions.set_foreground_pty_counter(Arc::clone(&counter));
        if let Ok(mut guard) = self.active_pty_sessions.write() {
            *guard = Some(counter);
        }
    }

    /// Get the current active PTY sessions count
    pub fn active_pty_sessions_count(&self) -> usize {
        self.active_pty_sessions
            .read()
            .ok()
            .and_then(|g| g.as_ref().map(|c| c.load(std::sync::atomic::Ordering::Relaxed)))
            .unwrap_or(0)
    }
}
