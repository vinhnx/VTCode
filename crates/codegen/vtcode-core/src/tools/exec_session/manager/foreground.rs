//! Foreground/background coordination: background slot accounting,
//! foreground PTY counting, promotion requests, and completion watchers.

use super::*;

impl ExecSessionManager {
    /// Return the number of currently live background process reservations.
    #[must_use]
    pub fn active_background_processes(&self) -> usize {
        self.active_background_processes.load(Ordering::Acquire)
    }

    /// Request that the current foreground session be promoted to background.
    ///
    /// The request is synchronous because it is called by the TUI key-event
    /// callback. The execution wait loop consumes the request asynchronously
    /// and performs the metadata transition without killing the process.
    pub fn request_foreground_background(&self) -> Option<BackgroundShortcutResult> {
        let mut request = self.background_request.lock();
        if request.is_some() {
            *self.background_shortcut_result.lock() = Some(BackgroundShortcutResult::Requested);
            return Some(BackgroundShortcutResult::Requested);
        }

        // Take the foreground lock after `background_request`. Completion and
        // close paths use the same order when clearing a pending promotion;
        // holding both here prevents a completed session from being observed
        // between the foreground lookup and request reservation.
        let Some(session_id) = self.foreground_session.lock().clone() else {
            *self.background_shortcut_result.lock() = None;
            return None;
        };

        let result = match self.reserve_background_slot() {
            Ok(_) => {
                *request = Some(session_id);
                BackgroundShortcutResult::Requested
            }
            Err(_) => BackgroundShortcutResult::AtCapacity,
        };
        *self.background_shortcut_result.lock() = Some(result);
        Some(result)
    }

    /// Consume the result associated with the queued Ctrl+B event.
    pub fn take_background_shortcut_result(&self) -> Option<BackgroundShortcutResult> {
        self.background_shortcut_result.lock().take()
    }

    /// Apply a pending Ctrl+B promotion to the specified session.
    pub(crate) async fn promote_requested_session(&self, session_id: &str) -> Result<bool> {
        let _lifecycle_guard = self.create_lock.lock().await;
        if !self.take_foreground_promotion_request(session_id) {
            return Ok(false);
        }

        let record = match self.session_record(session_id).await {
            Ok(record) => record,
            Err(error) => {
                self.release_reserved_background_slot(true);
                return Err(error);
            }
        };
        if record.background.load(Ordering::Acquire) {
            self.release_reserved_background_slot(true);
            self.clear_foreground_session(session_id);
            return Ok(false);
        }
        match self.is_session_completed(session_id).await {
            Ok(Some(_)) => {
                self.release_reserved_background_slot(true);
                self.clear_foreground_session(session_id);
                return Ok(false);
            }
            Ok(None) => {}
            Err(error) => {
                self.release_reserved_background_slot(true);
                self.set_foreground_session(ExecSessionId::new(session_id));
                return Err(error);
            }
        }

        record.background_slot_reserved.store(true, Ordering::Release);
        self.release_foreground_pty_count(&record);
        record.background.store(true, Ordering::Release);
        record.detached_observation.store(true, Ordering::Release);
        record.show_in_background_drawer.store(true, Ordering::Release);
        self.clear_foreground_session(session_id);
        let promotion_marker = Arc::clone(&record);
        self.start_background_watcher(record, session_id.to_string());
        promotion_marker
            .background_promoted_from_foreground
            .store(true, Ordering::Release);
        Ok(true)
    }

    pub(crate) async fn take_foreground_promotion(&self, session_id: &str) -> Result<bool> {
        let record = self.session_record(session_id).await?;
        Ok(record.background_promoted_from_foreground.swap(false, Ordering::AcqRel))
    }

    pub(super) fn reserve_background_slot(&self) -> Result<bool> {
        let mut current = self.active_background_processes.load(Ordering::Acquire);
        loop {
            if current >= MAX_BACKGROUND_PROCESSES {
                bail!(
                    "maximum background process limit reached ({MAX_BACKGROUND_PROCESSES}); wait for or close an existing background session before starting another"
                );
            }
            match self.active_background_processes.compare_exchange(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(true),
                Err(observed) => current = observed,
            }
        }
    }

    pub(super) fn release_reserved_background_slot(&self, reserved: bool) {
        if reserved {
            self.active_background_processes.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub(super) fn release_background_slot(&self, record: &ExecSessionRecord) {
        if record.background_slot_reserved.swap(false, Ordering::AcqRel) {
            self.active_background_processes.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub(super) fn count_foreground_pty_session(&self, record: &ExecSessionRecord) {
        let Some(counter) = self.foreground_pty_counter.lock().as_ref().map(Arc::clone) else {
            return;
        };
        counter.fetch_add(1, Ordering::Relaxed);
        *record.foreground_pty_counter.lock() = Some(counter);
    }

    pub(super) fn release_foreground_pty_count(&self, record: &ExecSessionRecord) {
        let Some(counter) = record.foreground_pty_counter.lock().take() else {
            return;
        };
        let _ = counter.try_update(Ordering::AcqRel, Ordering::Acquire, |current| current.checked_sub(1));
    }

    pub(super) fn clear_foreground_and_take_pending_request(&self, session_id: &str) -> bool {
        let mut request = self.background_request.lock();
        let taken = request.as_deref() == Some(session_id) && request.take().is_some();
        let mut foreground = self.foreground_session.lock();
        if foreground.as_deref() == Some(session_id) {
            *foreground = None;
        }
        drop(foreground);
        if taken {
            *self.background_shortcut_result.lock() = None;
        }
        taken
    }

    pub(super) fn take_foreground_promotion_request(&self, session_id: &str) -> bool {
        let mut request = self.background_request.lock();
        if request.as_deref() != Some(session_id) || request.take().is_none() {
            return false;
        }
        let mut foreground = self.foreground_session.lock();
        if foreground.as_deref() == Some(session_id) {
            *foreground = None;
        }
        drop(foreground);
        *self.background_shortcut_result.lock() = None;
        true
    }

    pub(super) fn release_pending_background_request(&self, session_id: &str) {
        if self.clear_foreground_and_take_pending_request(session_id) {
            self.release_reserved_background_slot(true);
        }
    }

    /// Hand a running session over to asynchronous progress and exit
    /// observation after a foreground tool call yields without an exit code.
    ///
    /// Race-safe: if the child exited between the yield loop returning and
    /// this handoff, completion is captured and published immediately through
    /// the same at-most-once guard the watchers use.
    pub(crate) async fn enable_detached_observation(&self, session_id: &str) {
        let Ok(record) = self.session_record(session_id).await else {
            return;
        };
        record.seed_progress_fingerprint(EXEC_SESSION_DETACHED_PREVIEW_MAX_BYTES);
        record.detached_observation.store(true, Ordering::Release);
        if let Ok(Some(exit_code)) = self.is_session_completed(session_id).await {
            self.publish_completion_once(&record, session_id, exit_code).await;
        }
    }

    pub(super) async fn publish_completion_once(
        &self,
        record: &Arc<ExecSessionRecord>,
        session_id: &str,
        exit_code: i32,
    ) {
        record.completed_at.lock().get_or_insert_with(Utc::now);
        self.capture_background_completion_output(session_id).await;
        self.progress_updates.lock().remove(session_id);
        if record
            .background_completion_published
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let background = record.background.load(Ordering::Acquire);
            let managed_background = background && !record.show_in_background_drawer.load(Ordering::Acquire);
            let command = bounded_completion_command(&record.metadata.command_label());
            let output_preview = sanitize_detached_preview(&record.preview(), EXEC_SESSION_DETACHED_PREVIEW_MAX_BYTES);
            let spool_path = self
                .output_stats(session_id)
                .await
                .ok()
                .flatten()
                .and_then(|stats| (stats.spool_available && stats.spool_complete).then_some(stats.spool_path));
            let _ = self.completion_tx.send(ExecSessionCompletionEvent {
                session_id: ExecSessionId::new(session_id.to_owned()),
                command,
                background,
                managed_background,
                termination_requested: record.termination_requested.load(Ordering::Acquire),
                exit_code,
                output_preview,
                spool_path,
            });
            // Keep one wake permit when the idle loop has not entered its wait
            // yet; the broadcast receiver drains every completion that
            // accumulated behind the single permit.
            self.completion_notify.notify_one();
        }
        self.release_background_slot(record);
    }

    pub(super) async fn maybe_publish_detached_progress(
        &self,
        record: &Arc<ExecSessionRecord>,
        session_id: &str,
        last_published_at: &mut Option<tokio::time::Instant>,
    ) {
        if !record.detached_observation.load(Ordering::Acquire)
            || record.background_completion_published.load(Ordering::Acquire)
        {
            return;
        }
        let now = tokio::time::Instant::now();
        if last_published_at
            .is_some_and(|previous| now.saturating_duration_since(previous) < EXEC_SESSION_DETACHED_PROGRESS_THROTTLE)
        {
            return;
        }
        // Non-draining peek updates `record.preview()` without consuming bytes
        // that a later `write_stdin` poll or wait still owns.
        let _ = self.read_session_output(session_id, false).await;
        if let Some(preview) = record.take_changed_progress_preview(EXEC_SESSION_DETACHED_PREVIEW_MAX_BYTES) {
            if record.background_completion_published.load(Ordering::Acquire) {
                return;
            }
            self.progress_updates.lock().insert(record.metadata.id.clone(), preview);
            self.completion_notify.notify_one();
            *last_published_at = Some(now);
        }
    }

    pub(super) fn start_background_watcher(&self, record: Arc<ExecSessionRecord>, session_id: String) {
        let manager = self.clone();
        let record_for_task = Arc::clone(&record);
        let task = tokio::spawn(async move {
            let mut activity_rx = manager.activity_receiver(session_id.as_str()).await.ok().flatten();
            let mut last_progress_at = None;
            loop {
                let observed_activity = activity_rx.as_mut().map(|rx| *rx.borrow_and_update());
                match manager.is_session_completed(session_id.as_str()).await {
                    Ok(Some(exit_code)) => {
                        manager
                            .publish_completion_once(&record_for_task, session_id.as_str(), exit_code)
                            .await;
                        break;
                    }
                    Ok(None) => {
                        if record_for_task.show_in_background_drawer.load(Ordering::Acquire) {
                            manager
                                .maybe_publish_detached_progress(
                                    &record_for_task,
                                    session_id.as_str(),
                                    &mut last_progress_at,
                                )
                                .await;
                        }
                        wait_for_watcher_tick(&mut activity_rx, observed_activity).await;
                    }
                    Err(_) => {
                        // A transient status error must not release the live
                        // background reservation. Only a removed session ends
                        // this watcher without a confirmed process exit; its
                        // close path owns the reservation release.
                        if manager.session_record(session_id.as_str()).await.is_err() {
                            break;
                        }
                        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                    }
                }
            }
        });
        if let Some(previous) = record.background_watch.lock().replace(task) {
            previous.abort();
        }
    }

    pub(super) async fn capture_background_completion_output(&self, session_id: &str) {
        let deadline = tokio::time::Instant::now() + EXEC_SESSION_COMPLETION_DRAIN_TIMEOUT;
        loop {
            let _ = self.read_session_output(session_id, false).await;
            if self.is_output_drained(session_id).await.unwrap_or(false) || tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(EXEC_SESSION_COMPLETION_DRAIN_POLL).await;
        }
        // Capture bytes that raced with the final drain-state observation.
        let _ = self.read_session_output(session_id, false).await;
    }

    pub(super) fn start_foreground_watcher(&self, record: Arc<ExecSessionRecord>, session_id: String) {
        let manager = self.clone();
        let record_for_task = Arc::clone(&record);
        let task = tokio::spawn(async move {
            let mut activity_rx = manager.activity_receiver(session_id.as_str()).await.ok().flatten();
            let mut last_progress_at = None;
            loop {
                let observed_activity = activity_rx.as_mut().map(|rx| *rx.borrow_and_update());
                if manager.promote_requested_session(session_id.as_str()).await.unwrap_or(false) {
                    break;
                }
                if record_for_task.background.load(Ordering::Acquire) {
                    break;
                }
                match manager.is_session_completed(session_id.as_str()).await {
                    Ok(Some(exit_code)) => {
                        manager.release_foreground_pty_count(&record_for_task);
                        manager.release_pending_background_request(session_id.as_str());
                        if record_for_task.detached_observation.load(Ordering::Acquire) {
                            manager
                                .publish_completion_once(&record_for_task, session_id.as_str(), exit_code)
                                .await;
                        }
                        break;
                    }
                    Ok(None) => {
                        if record_for_task.detached_observation.load(Ordering::Acquire) {
                            manager
                                .maybe_publish_detached_progress(
                                    &record_for_task,
                                    session_id.as_str(),
                                    &mut last_progress_at,
                                )
                                .await;
                        }
                        wait_for_watcher_tick(&mut activity_rx, observed_activity).await;
                    }
                    Err(_) => {
                        if manager.session_record(session_id.as_str()).await.is_err() {
                            break;
                        }
                        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                    }
                }
            }
        });
        if let Some(previous) = record.foreground_watch.lock().replace(task) {
            previous.abort();
        }
    }

    pub(super) fn set_foreground_session(&self, session_id: ExecSessionId) {
        *self.foreground_session.lock() = Some(session_id);
    }

    pub(super) fn clear_foreground_session(&self, session_id: &str) {
        let mut foreground = self.foreground_session.lock();
        if foreground.as_deref() == Some(session_id) {
            *foreground = None;
        }
    }

    pub(super) fn clear_focused_session_if_matches(&self, session_id: &str) {
        let mut focused = self.focused_session.lock();
        if focused.as_deref().is_some_and(|id| id == session_id) {
            *focused = None;
        }
    }
}

async fn wait_for_watcher_tick(activity_rx: &mut Option<watch::Receiver<u64>>, observed_activity: Option<u64>) {
    let poll_interval = tokio::time::Duration::from_millis(50);
    if let (Some(rx), Some(observed)) = (activity_rx.as_mut(), observed_activity) {
        if *rx.borrow() != observed {
            return;
        }
        tokio::select! {
            _ = rx.changed() => {}
            _ = tokio::time::sleep(poll_interval) => {}
        }
    } else {
        tokio::time::sleep(poll_interval).await;
    }
}
