//! Exec session lifecycle: terminate, force-terminate, close (bounded
//! backend close), prune, and bulk terminate/cancel across sessions.

use super::*;

impl ExecSessionManager {
    pub async fn terminate_session(&self, session_id: &str) -> Result<()> {
        let record = self.session_record(session_id).await?;
        self.clear_focused_session_if_matches(session_id);
        record.termination_requested.store(true, Ordering::Release);
        let result = match record.backend {
            ExecSessionBackend::Pipe => self.pipe_sessions.terminate_session(session_id).await,
            ExecSessionBackend::Pty => {
                let manager = self.pty_sessions.manager().clone();
                let id = session_id.to_string();
                tokio::task::spawn_blocking(move || manager.terminate_session(&id))
                    .await
                    .map_err(|join_error| anyhow!("exec session terminate task failed: {join_error}"))?
            }
        };
        if result.is_err() {
            record.termination_requested.store(false, Ordering::Release);
        }
        result
    }

    pub async fn force_terminate_session(&self, session_id: &str) -> Result<()> {
        let record = self.session_record(session_id).await?;
        self.clear_focused_session_if_matches(session_id);
        record.termination_requested.store(true, Ordering::Release);
        let result = match record.backend {
            ExecSessionBackend::Pipe => self.pipe_sessions.force_terminate_session(session_id).await,
            ExecSessionBackend::Pty => {
                // PTY terminate performs a bounded child reap that sleeps;
                // keep it off the async worker so ForceCancel over N sessions
                // cannot stall the runloop.
                let manager = self.pty_sessions.manager().clone();
                let id = session_id.to_string();
                tokio::task::spawn_blocking(move || manager.force_terminate_session(&id))
                    .await
                    .map_err(|join_error| anyhow!("exec session force-terminate task failed: {join_error}"))?
            }
        };
        if result.is_err() {
            record.termination_requested.store(false, Ordering::Release);
        }
        result
    }

    pub async fn close_session(&self, session_id: &str) -> Result<VTCodeExecSession> {
        self.close_session_with_mode(session_id, PtyCloseMode::Graceful).await
    }

    /// Close with an explicit termination mode. `Immediate` is reserved for
    /// exit-driven teardown: it skips the `exit\n` courtesy and the SIGTERM
    /// grace window so a live PTY child cannot cost ~600 ms of shell-return
    /// latency per session. The OS reaps survivors at process exit.
    pub async fn close_session_with_mode(&self, session_id: &str, mode: PtyCloseMode) -> Result<VTCodeExecSession> {
        // Serialize removal with Ctrl+B promotion and new session creation so
        // a promotion cannot reserve a slot on a record that close has already
        // detached from the unified session map.
        let (record, pending_background_request) = {
            let _lifecycle_guard = self.create_lock.lock().await;
            let record = {
                let mut sessions = self.sessions.write().await;
                sessions
                    .remove(session_id)
                    .ok_or_else(|| missing_exec_session_error(session_id))?
            };

            let pending_background_request = self.clear_foreground_and_take_pending_request(session_id);
            self.clear_focused_session_if_matches(session_id);
            self.progress_updates.lock().remove(session_id);
            (record, pending_background_request)
        };

        // Capacity release must happen even if backend close times out: the
        // record is already detached, so leaving counters elevated pins
        // `Running PTY command...` and the composer lock forever.
        let close_result = self.close_session_backend_bounded(session_id, &record, mode).await;

        self.release_foreground_pty_count(&record);
        if pending_background_request {
            self.release_reserved_background_slot(true);
        } else {
            self.release_background_slot(&record);
        }

        let mut metadata = close_result?;
        metadata.background = record.background.load(Ordering::Acquire);
        Ok(metadata)
    }

    /// Abort lifecycle watchers and close the backend under a hard timeout.
    ///
    /// Watcher abort and the blocking PTY close are themselves the hang sites
    /// (unbounded `join`/`wait`, or a watcher stuck in a sync section), so
    /// this entire unit is time-bounded and the PTY close runs on
    /// `spawn_blocking` to keep the async worker responsive. Pipe close stays
    /// on the runtime (already async and internally timed).
    pub(super) async fn close_session_backend_bounded(
        &self,
        session_id: &str,
        record: &Arc<ExecSessionRecord>,
        mode: PtyCloseMode,
    ) -> Result<VTCodeExecSession> {
        let background_watch = record.background_watch.lock().take();
        if let Some(watch) = background_watch {
            watch.abort();
            if tokio::time::timeout(EXEC_SESSION_WATCH_ABORT_TIMEOUT, watch).await.is_err() {
                tracing::warn!(%session_id, "background watcher did not stop within abort timeout");
            }
        }
        let foreground_watch = record.foreground_watch.lock().take();
        if let Some(watch) = foreground_watch {
            watch.abort();
            if tokio::time::timeout(EXEC_SESSION_WATCH_ABORT_TIMEOUT, watch).await.is_err() {
                tracing::warn!(%session_id, "foreground watcher did not stop within abort timeout");
            }
        }

        // Do not close the backend while an output peek/drain is still using
        // it. The unified record has already been removed, so this lock only
        // waits for in-flight readers acquired before close. The acquire is
        // itself time-bounded: an abandoned peek holding the lock must not
        // make close (and the runloop) wait forever.
        let _output_read_guard =
            match tokio::time::timeout(EXEC_SESSION_OUTPUT_READ_LOCK_TIMEOUT, record.output_read_lock.lock()).await {
                Ok(guard) => Some(guard),
                Err(_elapsed) => {
                    tracing::warn!(
                        %session_id,
                        "output read lock not available within timeout; closing session anyway"
                    );
                    None
                }
            };
        let metadata = match record.backend {
            ExecSessionBackend::Pipe => {
                let pipe_sessions = self.pipe_sessions.clone();
                let session_id_owned = session_id.to_string();
                tokio::time::timeout(EXEC_SESSION_CLOSE_TIMEOUT, async move {
                    pipe_sessions.close_session(&session_id_owned).await
                })
                .await
            }
            ExecSessionBackend::Pty => {
                let pty_manager = self.pty_sessions.manager().clone();
                let session_id_owned = session_id.to_string();
                tokio::time::timeout(EXEC_SESSION_CLOSE_TIMEOUT, async move {
                    tokio::task::spawn_blocking(move || {
                        pty_manager
                            .close_session_with_mode(&session_id_owned, mode)
                            .map(VTCodeExecSession::from)
                    })
                    .await
                    .map_err(|join_error| anyhow!("exec session close task failed: {join_error}"))?
                })
                .await
            }
        };

        match metadata {
            Ok(result) => result,
            Err(_elapsed) => Err(anyhow!(
                "exec session '{session_id}' close timed out after {}s; record detached and counters released",
                EXEC_SESSION_CLOSE_TIMEOUT.as_secs()
            )),
        }
    }

    /// Force-stop an active session, or close it when it has already exited.
    /// Returns `true` when the session was already complete and was closed.
    pub async fn force_terminate_or_close(&self, session_id: &str) -> Result<bool> {
        let completed = self.is_session_completed(session_id).await?.is_some();
        // A completed pipe wait can represent an error rather than an
        // observed exit; confirm before either retaining or closing it.
        self.force_terminate_session(session_id).await?;
        if completed {
            self.close_session(session_id).await?;
        }
        Ok(completed)
    }

    /// Focus a running background session so subsequent submitted lines are
    /// written to its stdin instead of becoming a model prompt.
    pub async fn focus_background_session(&self, session_id: &str) -> Result<()> {
        let record = self.session_record(session_id).await?;
        if !record.background.load(Ordering::Acquire) {
            bail!("exec session '{session_id}' is a foreground session and cannot be focused from the drawer");
        }
        if self.is_session_completed(session_id).await?.is_some() {
            bail!("exec session '{session_id}' has already exited and cannot receive input");
        }
        *self.focused_session.lock() = Some(record.metadata.id.clone());
        Ok(())
    }

    /// Return the focused background session, if any.
    #[must_use]
    pub fn focused_session_id(&self) -> Option<String> {
        self.focused_session.lock().as_ref().map(|id| id.as_str().to_string())
    }

    pub fn clear_focused_session(&self) {
        *self.focused_session.lock() = None;
    }

    pub(crate) async fn prune_exited_session(&self, session_id: &str) -> Result<Option<VTCodeExecSession>> {
        let record = self.session_record(session_id).await?;
        if self.is_session_completed(session_id).await?.is_some() {
            // Background completion owns the final output capture and parent
            // notification. A synchronous wait/stop can observe process exit
            // first; pruning here would abort that watcher and lose the
            // terminal event. Retain the session until the watcher has
            // finished, after which a later prune may close it safely.
            let completion_pending = record.background.load(Ordering::Acquire)
                && record
                    .background_watch
                    .lock()
                    .as_ref()
                    .is_some_and(|watch| !watch.is_finished());
            if completion_pending {
                return Ok(None);
            }
            return self.close_session(session_id).await.map(Some);
        }
        Ok(None)
    }

    pub(crate) async fn terminate_all_sessions_async(&self) -> Result<()> {
        self.terminate_all_sessions_with_mode_async(PtyCloseMode::Graceful).await
    }

    /// Exit-path terminator: closes every session in `Immediate` mode so a
    /// live PTY child is group-SIGKILLed instead of waiting out the SIGTERM
    /// grace window. Callers still bound this with an outer timeout; the OS
    /// reaps any remainder at process exit.
    pub(crate) async fn terminate_all_sessions_for_exit_async(&self) -> Result<()> {
        self.terminate_all_sessions_with_mode_async(PtyCloseMode::Immediate).await
    }

    pub(super) async fn terminate_all_sessions_with_mode_async(&self, mode: PtyCloseMode) -> Result<()> {
        let ids = {
            let sessions = self.sessions.read().await;
            sessions.keys().cloned().collect::<Vec<_>>()
        };

        // Parallel close: sequential closes sum per-session timeouts (12s
        // inner cap each) into a multi-second exit tail. Concurrent closes
        // overlap as max instead of sum; the caller's outer timeout
        // (EXIT_BACKGROUND_SHUTDOWN_TIMEOUT) still bounds the total.
        // Early return when empty avoids even the pipe-manager lock.
        if ids.is_empty() {
            return self.pipe_sessions.terminate_all_sessions().await;
        }

        let results = futures::future::join_all(ids.into_iter().map(|session_id| async move {
            self.close_session_with_mode(&session_id, mode)
                .await
                .map_err(|err| format!("{session_id}: {err}"))
        }))
        .await;

        let mut failures: Vec<String> = results.into_iter().filter_map(|r| r.err()).collect();

        if let Err(err) = self.pipe_sessions.terminate_all_sessions().await {
            failures.push(err.to_string());
        }

        if failures.is_empty() {
            Ok(())
        } else {
            Err(anyhow!("failed to terminate all exec sessions: {}", failures.join("; ")))
        }
    }

    pub(crate) async fn terminate_active_sessions_async(&self) -> Result<()> {
        self.terminate_active_sessions_with_mode_async(PtyCloseMode::Graceful).await
    }

    /// Exit-path variant of [`Self::terminate_active_sessions_async`] using
    /// `Immediate` PTY termination (see [`Self::terminate_all_sessions_for_exit_async`]).
    pub(crate) async fn terminate_active_sessions_for_exit_async(&self) -> Result<()> {
        self.terminate_active_sessions_with_mode_async(PtyCloseMode::Immediate).await
    }

    pub(super) async fn terminate_active_sessions_with_mode_async(&self, mode: PtyCloseMode) -> Result<()> {
        let ids = {
            let sessions = self.sessions.read().await;
            sessions
                .values()
                .filter(|record| !record.background.load(Ordering::Acquire))
                .map(|record| record.metadata.id.clone())
                .collect::<Vec<_>>()
        };

        if ids.is_empty() {
            return Ok(());
        }

        // Parallel close for the same reason as terminate_all: avoid summing
        // per-session timeouts on the exit path.
        let results: Vec<Result<(), String>> =
            futures::future::join_all(ids.into_iter().map(|session_id| async move {
                let should_close = self
                    .session_record(session_id.as_str())
                    .await
                    .map(|record| !record.background.load(Ordering::Acquire))
                    .unwrap_or(false);
                if !should_close {
                    return Ok(());
                }
                self.close_session_with_mode(&session_id, mode)
                    .await
                    .map(|_| ())
                    .map_err(|err| format!("{session_id}: {err}"))
            }))
            .await;

        let failures: Vec<String> = results.into_iter().filter_map(|r| r.err()).collect();

        if failures.is_empty() {
            Ok(())
        } else {
            Err(anyhow!("failed to terminate active exec sessions: {}", failures.join("; ")))
        }
    }

    /// Force-stop every foreground exec session and close it (the TUI
    /// ForceCancel escape hatch). Closing after the kill is intentional:
    /// `force_terminate_or_close` alone leaves live sessions attached, which
    /// would keep the foreground counter elevated. Background sessions are
    /// user-owned and are left alone. Returns `(stopped, closed, failed)` counts.
    pub async fn force_cancel_foreground_sessions(&self) -> (usize, usize, usize) {
        self.force_cancel_sessions_matching(|background| !background).await
    }

    /// Force-stop every exec session, background ones included: a forced stop
    /// is "stop means stop" — the stop ending the turn also ends the work
    /// background sessions carry. Only the forced teardown reaches this.
    pub async fn force_cancel_all_sessions(&self) -> (usize, usize, usize) {
        self.force_cancel_sessions_matching(|_| true).await
    }

    /// Kill each selected session's process group, then close it so it cannot
    /// linger attached. Sessions are killed concurrently: one wedged
    /// session's bounded close (up to [`EXEC_SESSION_CLOSE_TIMEOUT`]) must
    /// not starve the terminate signals owed to the remaining sessions under
    /// the escalation's 5s budget. Returns `(stopped, closed, failed)` counts.
    pub(super) async fn force_cancel_sessions_matching(&self, keep: impl Fn(bool) -> bool) -> (usize, usize, usize) {
        let sessions = self.sessions.read().await;
        let ids: Vec<_> = sessions
            .values()
            .filter(|record| keep(record.background.load(Ordering::Acquire)))
            .map(|record| record.metadata.id.clone())
            .collect();
        drop(sessions);
        let outcomes = futures::future::join_all(ids.into_iter().map(|session_id| async move {
            // Even an apparently completed pipe may have a failed wait; ask
            // the backend to confirm its direct child before detaching it.
            let was_running = self.is_session_completed(&session_id).await.ok().flatten().is_none();
            if let Err(error) = self.force_terminate_session(&session_id).await {
                tracing::warn!(%session_id, %error, "force-cancel terminate failed");
                return (0, 0, 1);
            }
            match self.close_session(&session_id).await {
                Ok(_) if was_running => (1, 0, 0),
                Ok(_) => (0, 1, 0),
                Err(error) => {
                    tracing::warn!(%session_id, %error, "force-cancel close failed");
                    (0, 0, 1)
                }
            }
        }))
        .await;
        outcomes.into_iter().fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2))
    }
}
