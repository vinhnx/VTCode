use super::super::PtyCloseMode;
use super::super::manager_utils::exit_status_code;
use super::super::session::{CommandEchoState, PtySessionHandle};
use super::PtyManager;
use crate::tools::types::VTCodePtySession;
use anyhow::{Context, Result, anyhow};
use portable_pty::PtySize;
use std::io::Write;
use std::sync::Arc;
use tracing::warn;

impl PtyManager {
    pub fn list_sessions(&self) -> Vec<VTCodePtySession> {
        let sessions = self.inner.sessions.lock();
        sessions.values().map(|handle| handle.snapshot_metadata()).collect()
    }

    pub fn snapshot_session(&self, session_id: &str) -> Result<VTCodePtySession> {
        let handle = self.session_handle(session_id)?;
        Ok(handle.snapshot_metadata())
    }

    pub fn read_session_output(&self, session_id: &str, drain: bool) -> Result<Option<String>> {
        let handle = self.session_handle(session_id)?;
        Ok(handle.read_output(drain))
    }

    pub(crate) fn output_stats(&self, session_id: &str) -> Result<Option<super::super::PtyOutputStats>> {
        let handle = self.session_handle(session_id)?;
        let scrollback_truncated = handle.scrollback.lock().output_truncated();
        let spool_ready = handle.output_spool_ready.load(std::sync::atomic::Ordering::Acquire);
        let spool_finished = handle.output_spool_finished.load(std::sync::atomic::Ordering::Acquire);
        let spool_failed = handle.output_spool_failed.load(std::sync::atomic::Ordering::Acquire);
        Ok(Some(super::super::PtyOutputStats {
            total_bytes: handle.output_total_bytes.load(std::sync::atomic::Ordering::Relaxed),
            truncated: scrollback_truncated || spool_failed,
            spool_path: handle.output_spool_path.clone(),
            spool_available: spool_ready && !spool_failed,
            spool_complete: spool_ready && spool_finished && !spool_failed,
            spool_integrity: handle.output_spool_integrity.lock().clone(),
        }))
    }

    /// Check if all output from this PTY session has been consumed.
    pub fn is_output_drained(&self, session_id: &str) -> Result<bool> {
        let handle = self.session_handle(session_id)?;
        Ok(handle.is_output_drained())
    }

    pub fn send_input_to_session(&self, session_id: &str, data: &[u8], append_newline: bool) -> Result<usize> {
        let handle = self.session_handle(session_id)?;

        // Acquire last_input lock once and update conditionally
        {
            let mut last_input = handle.last_input.lock();
            *last_input = if let Ok(input_text) = std::str::from_utf8(data) {
                CommandEchoState::new(input_text, append_newline)
            } else {
                None
            };
        }

        // Acquire writer lock once for all write operations
        {
            let mut writer_guard = handle.writer.lock();
            let writer = writer_guard
                .as_mut()
                .ok_or_else(|| anyhow!("PTY session '{session_id}' is no longer writable"))?;

            writer.write_all(data).context("failed to write input to PTY session")?;

            if append_newline {
                writer.write_all(b"\n").context("failed to write newline to PTY session")?;
            }

            writer.flush().context("failed to flush PTY session input")?;
        }

        let written = data.len() + if append_newline { 1 } else { 0 };
        Ok(written)
    }

    pub fn resize_session(&self, session_id: &str, size: PtySize) -> Result<VTCodePtySession> {
        let handle = self.session_handle(session_id)?;

        {
            let master = handle.master.lock();
            master.resize(size).context("failed to resize PTY session")?;
        }

        {
            let mut screen_state = handle.screen_state.lock();
            screen_state.resize(size);
        }

        Ok(handle.snapshot_metadata())
    }

    pub fn is_session_completed(&self, session_id: &str) -> Result<Option<i32>> {
        let handle = self.session_handle(session_id)?;
        let mut child = handle.child.lock();
        child
            .try_wait()
            .context("failed to poll PTY session status")
            .map(|opt| opt.map(exit_status_code))
    }

    pub fn terminate_session(&self, session_id: &str) -> Result<()> {
        let handle = self.session_handle(session_id)?;

        {
            let mut writer_guard = handle.writer.lock();
            if let Some(mut writer) = writer_guard.take() {
                let _ = writer.write_all(b"exit\n");
                let _ = writer.flush();
            }
        }

        handle.graceful_terminate();
        Ok(())
    }

    pub fn force_terminate_session(&self, session_id: &str) -> Result<()> {
        let handle = self.session_handle(session_id)?;
        if !handle.force_terminate() {
            return Err(anyhow!("PTY session '{session_id}' child exit was not confirmed"));
        }
        Ok(())
    }

    pub fn close_session(&self, session_id: &str) -> Result<VTCodePtySession> {
        self.close_session_with_mode(session_id, PtyCloseMode::Graceful)
    }

    pub fn close_session_with_mode(&self, session_id: &str, mode: PtyCloseMode) -> Result<VTCodePtySession> {
        // Remove session from global map first
        let handle = {
            let mut sessions = self.inner.sessions.lock();
            sessions
                .remove(session_id)
                .ok_or_else(|| anyhow!("PTY session '{session_id}' not found"))?
        };

        // Lock order: writer -> child -> reader_thread (follow documented order)

        // 1. Close writer. The `exit\n` courtesy is skipped on Immediate: a
        // user-initiated exit kills the group right after, so the write would
        // only race the SIGKILL.
        if mode == PtyCloseMode::Graceful {
            let mut writer_guard = handle.writer.lock();
            if let Some(mut writer) = writer_guard.take() {
                let _ = writer.write_all(b"exit\n");
                let _ = writer.flush();
            }
        } else {
            drop(handle.writer.lock().take());
        }

        // 2. Terminate child process. Graceful uses SIGTERM first, then SIGKILL
        // after a grace period; Immediate signals SIGKILL to the group without
        // waiting for a grace window.
        match mode {
            PtyCloseMode::Graceful => handle.graceful_terminate(),
            PtyCloseMode::Immediate => {
                let _ = handle.force_terminate();
            }
        }

        // 3. Join reader thread with the same bounded helper Drop uses.
        // An unbounded join here blocked the async runloop whenever the PTY
        // reader stayed stuck on `read`, freezing stop/close and the composer.
        {
            let mut thread_guard = handle.reader_thread.lock();
            if let Some(reader_thread) = thread_guard.take() {
                super::super::session::join_reader_thread_bounded(reader_thread);
            }
        }

        // Snapshot metadata acquires the PTY master plus screen and scrollback state.
        Ok(handle.snapshot_metadata())
    }

    pub fn terminate_all_sessions(&self) {
        self.terminate_all_sessions_with_mode(PtyCloseMode::Graceful);
    }

    pub fn terminate_all_sessions_with_mode(&self, mode: PtyCloseMode) {
        let session_ids: Vec<String> = {
            let sessions = self.inner.sessions.lock();
            sessions.keys().cloned().collect()
        };
        for id in session_ids {
            if let Err(e) = self.close_session_with_mode(&id, mode) {
                warn!("Failed to close PTY session {}: {}", id, e);
            }
        }
    }

    fn session_handle(&self, session_id: &str) -> Result<Arc<PtySessionHandle>> {
        let sessions = self.inner.sessions.lock();
        sessions
            .get(session_id)
            .cloned()
            .ok_or_else(|| anyhow!("PTY session '{session_id}' not found"))
    }
}
