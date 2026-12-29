//! Stopping managed subprocesses: `close` for the parent agent and the desktop,
//! and the graceful and forced stops of the `/subprocesses` commands.

use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use chrono::Utc;

use super::*;

/// How long a stop waits for its process to end, and how often it looks.
const BACKGROUND_STOP_TIMEOUT: Duration = Duration::from_secs(4);
const BACKGROUND_STOP_POLL_INTERVAL: Duration = Duration::from_millis(20);

impl SubagentController {
    /// Stop a managed subprocess and wait until its process has ended.
    ///
    /// A run that already ended keeps its own outcome. Records come from a file
    /// that every session of the workspace shares, so a process that another
    /// session started is refused instead of being marked stopped, unless its
    /// process is gone.
    pub async fn close_background(&self, target: &str) -> Result<BackgroundSubprocessEntry> {
        let sessions = &self.config.exec_sessions;
        loop {
            let entry = self.background_status_for(target).await?;
            let run = entry.exec_session_id.as_str();
            let ended = match sessions.is_session_completed(run).await {
                Ok(None) => break,
                Ok(Some(_)) => sessions.snapshot_session(run).await.ok(),
                Err(_) if !entry.status.is_active() => None,
                Err(_) => match entry.pid {
                    // Its session ended without stopping it, for example in a crash.
                    Some(pid) if !vtcode_bash_runner::process_group::is_process_running(pid) => None,
                    Some(_) => bail!("this agent was started by another session and can only be stopped there"),
                    None => bail!("this agent is still starting, or another session started it; try again"),
                },
            };
            if let Some(entry) = self.close_ended_run(target, run, ended.as_ref()).await? {
                self.save_background_state().await?;
                return Ok(entry);
            }
            // It restarted in the meantime: close the new run.
        }
        let stopped = self.graceful_stop_background(target).await?;
        tokio::time::timeout(BACKGROUND_STOP_TIMEOUT, async {
            // An error means that the ended process was already taken off the list.
            while matches!(sessions.is_session_completed(&stopped.exec_session_id).await, Ok(None)) {
                tokio::time::sleep(BACKGROUND_STOP_POLL_INTERVAL).await;
            }
        })
        .await
        .map_err(|_elapsed| anyhow!("the process of {target} has not ended yet; try again"))?;
        Ok(stopped)
    }

    /// Record how `run` ended and keep it from starting again. Returns `None`
    /// when `target` is on another run by now.
    async fn close_ended_run(
        &self,
        target: &str,
        run: &str,
        ended: Option<&crate::tools::types::VTCodeExecSession>,
    ) -> Result<Option<BackgroundSubprocessEntry>> {
        let mut state = self.state.write().await;
        let record = state
            .background_children
            .get_mut(target)
            .ok_or_else(|| anyhow!("Unknown background subprocess {target}"))?;
        if record.exec_session_id != run {
            return Ok(None);
        }
        if record.status.is_active() {
            if let Some(session) = ended {
                record.exit_code = session.exit_code;
                Self::mark_background_record_stopped_or_error(record, session, &self.config);
            } else {
                record.status = BackgroundSubprocessStatus::Error;
                record.summary = None;
                record.error = Some("Background subprocess is not running".to_string());
            }
            record.updated_at = Utc::now();
            record.ended_at.get_or_insert(Utc::now());
        }
        record.desired_enabled = false;
        Ok(Some(record.build_status_entry()))
    }

    /// Gracefully stops a background subprocess by setting its desired state to disabled.
    pub async fn graceful_stop_background(&self, target: &str) -> Result<BackgroundSubprocessEntry> {
        let (agent_name, exec_session_id) = {
            let mut state = self.state.write().await;
            let record = state
                .background_children
                .get_mut(target)
                .ok_or_else(|| anyhow!("Unknown background subprocess {target}"))?;
            record.termination_requested = true;
            record.desired_enabled = false;
            record.status = BackgroundSubprocessStatus::Stopped;
            record.summary = Some("Background subprocess stopped".to_string());
            record.error = None;
            record.updated_at = Utc::now();
            record.ended_at = Some(Utc::now());
            (record.agent_name.clone(), record.exec_session_id.clone())
        };

        tracing::info!(
            agent_name = agent_name.as_str(),
            record_id = target,
            exec_session_id = exec_session_id.as_str(),
            "Gracefully stopping background subagent subprocess"
        );

        if !exec_session_id.is_empty() {
            let _ = self.config.exec_sessions.terminate_session(&exec_session_id).await;
            let _ = self.config.exec_sessions.prune_exited_session(&exec_session_id).await;
        }

        self.refresh_background_archive_metadata(target).await?;
        self.save_background_state().await?;
        // The monitor cannot report a session that was pruned before it looked.
        // Publication is deduplicated per run, so either order reports once.
        self.publish_terminal_background_completion(target, &exec_session_id, None)
            .await?;
        self.background_status_for(target).await
    }

    /// Force-cancels a background subprocess, closing its exec session immediately.
    pub async fn force_cancel_background(&self, target: &str) -> Result<BackgroundSubprocessEntry> {
        let (agent_name, exec_session_id) = {
            let mut state = self.state.write().await;
            let record = state
                .background_children
                .get_mut(target)
                .ok_or_else(|| anyhow!("Unknown background subprocess {target}"))?;
            record.termination_requested = true;
            record.desired_enabled = false;
            record.status = BackgroundSubprocessStatus::Stopped;
            record.summary = Some("Background subprocess stopped".to_string());
            record.error = None;
            record.updated_at = Utc::now();
            record.ended_at = Some(Utc::now());
            (record.agent_name.clone(), record.exec_session_id.clone())
        };

        tracing::info!(
            agent_name = agent_name.as_str(),
            record_id = target,
            exec_session_id = exec_session_id.as_str(),
            "Force cancelling background subagent subprocess"
        );

        if !exec_session_id.is_empty() {
            let _ = self.config.exec_sessions.close_session(&exec_session_id).await;
        }

        self.refresh_background_archive_metadata(target).await?;
        self.save_background_state().await?;
        self.publish_terminal_background_completion(target, &exec_session_id, None)
            .await?;
        self.background_status_for(target).await
    }
}
