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

pub(super) fn sanitize_component(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

pub(super) async fn load_session_listing(
    path: &std::path::Path,
) -> Result<crate::utils::session_archive::SessionListing> {
    use anyhow::Context;
    let raw = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("Failed to read session archive {}", path.display()))?;
    let snapshot: crate::utils::session_archive::SessionSnapshot =
        serde_json::from_str(&raw).with_context(|| format!("Failed to parse session archive {}", path.display()))?;
    Ok(crate::utils::session_archive::SessionListing { path: path.to_path_buf(), snapshot })
}

pub(super) async fn checkpoint_subagent_archive_start(archive: &SessionArchive, messages: &[Message]) -> Result<()> {
    persist_subagent_progress(archive, messages, 1).await
}

/// Write `messages` as an in-progress snapshot. `turn_number` must grow across
/// calls on one archive: the archive skips a checkpoint that does not advance it.
async fn persist_subagent_progress(archive: &SessionArchive, messages: &[Message], turn_number: usize) -> Result<()> {
    use crate::utils::session_archive::SessionMessage;
    let stored: Vec<SessionMessage> = messages.iter().map(SessionMessage::from).collect();
    // The progress tail is a bounded preview; repeating the full history there
    // would double every checkpoint write of a long run.
    let recent_messages = stored
        .iter()
        .skip(stored.len().saturating_sub(SUBAGENT_PROGRESS_RECENT_MESSAGES))
        .cloned()
        .collect::<Vec<_>>();
    archive
        .persist_progress_async(crate::utils::session_archive::SessionProgressArgs {
            total_messages: stored.len(),
            distinct_tools: Vec::new(),
            messages: stored,
            recent_messages,
            turn_number,
            token_usage: None,
            max_context_tokens: None,
            loaded_skills: Some(Vec::new()),
            turn_diagnostics: None,
        })
        .await?;
    Ok(())
}

/// Drive a child run while checkpointing its transcript every `interval`
/// whenever the runner published new history, so archive readers (the
/// desktop viewer) follow the run instead of waiting for it to end.
///
/// Checkpoints run on the caller's task and stop when `run` completes, so
/// none can land after, and overwrite, the run's final archive write. A
/// failed checkpoint is logged and the run continues: the final write still
/// records the full transcript.
pub(super) async fn run_with_progress_checkpoints<F>(
    mut run: F,
    archive: &SessionArchive,
    thread: &ThreadRuntimeHandle,
    interval: std::time::Duration,
) -> F::Output
where
    F: Future + Unpin,
{
    let mut revision = thread.messages_revision();
    // The start checkpoint used turn 1.
    let mut turn_number = 1usize;
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            output = &mut run => return output,
            _ = ticker.tick() => {
                let Some((next_revision, messages)) = thread.messages_since(revision) else {
                    continue;
                };
                revision = next_revision;
                turn_number = turn_number.saturating_add(1);
                if let Err(error) = persist_subagent_progress(archive, &messages, turn_number).await {
                    tracing::warn!(%error, "Failed to checkpoint subagent transcript");
                }
            }
        }
    }
}

pub(super) async fn persist_child_archive(
    archive: &SessionArchive,
    messages: &[Message],
    agent_name: &str,
) -> Result<Option<PathBuf>> {
    use crate::utils::session_archive::SessionMessage;
    let transcript = messages
        .iter()
        .filter_map(transcript_line_from_message)
        .take(SUBAGENT_TRANSCRIPT_LINE_LIMIT)
        .collect::<Vec<_>>();
    let stored_messages = messages.iter().map(SessionMessage::from).collect::<Vec<_>>();
    let path = archive.finalize(transcript, stored_messages.len(), vec![agent_name.to_string()], stored_messages)?;
    Ok(Some(path))
}

fn transcript_line_from_message(message: &Message) -> Option<String> {
    let role = message.role.to_string();
    let content = message.content.trim();
    if content.is_empty() {
        return None;
    }
    Some(format!("{role}: {content}"))
}
