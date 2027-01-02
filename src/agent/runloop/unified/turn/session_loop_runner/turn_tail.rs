//! Shared turn-persistence tail: metrics, session checkpoint, and memory
//! envelope refresh.
//!
//! The interactive turn loop ends every real turn with this tail. Every path
//! that abandons an iteration after history may have changed must call
//! [`persist_turn_tail`] first, or the just-finished turn has no checkpoint.

use std::time::Duration;

use vtcode_core::core::agent::snapshots::SnapshotTurnDiagnostics;
use vtcode_core::utils::session_archive::{SessionAttention, SessionMessage, SessionProgressArgs};

use super::super::RECENT_MESSAGE_LIMIT;
use super::blocked_handoff::{SessionCheckpointOutcome, persist_session_checkpoint};
use super::metrics::{TurnExecutionMetrics, emit_turn_execution_metrics};
use super::orchestration::Session;
use crate::agent::runloop::unified::turn::compaction::refresh_session_memory_envelope;
use crate::agent::runloop::unified::turn::context::TurnLoopResult;

/// The turn whose history the tail persists.
pub(super) struct FinishedTurn<'a> {
    pub result: &'a TurnLoopResult,
    pub history_snapshot_bytes: usize,
    pub elapsed: Duration,
    /// `None` when the iteration never reached request execution.
    pub diagnostics: Option<SnapshotTurnDiagnostics>,
}

impl FinishedTurn<'static> {
    /// An iteration that was abandoned before it ran a request.
    pub(super) fn not_run() -> Self {
        Self {
            result: &TurnLoopResult::Aborted,
            history_snapshot_bytes: 0,
            elapsed: Duration::ZERO,
            diagnostics: None,
        }
    }
}

/// Emit turn metrics, persist the session checkpoint, and refresh the memory
/// envelope for whatever history the runtime holds.
pub(super) async fn persist_turn_tail(s: &mut Session<'_>, turn: FinishedTurn<'_>) -> SessionCheckpointOutcome {
    // The desktop session list badges a session that needs the user.
    let (outcome, attention) = match turn.result {
        TurnLoopResult::Completed { .. } => ("completed", None),
        TurnLoopResult::Cancelled => ("cancelled", None),
        TurnLoopResult::Exit => ("exit", None),
        TurnLoopResult::Aborted => ("aborted", Some(SessionAttention::Failed)),
        TurnLoopResult::Blocked { .. } => ("blocked", Some(SessionAttention::Blocked)),
    };
    let blocked = matches!(turn.result, TurnLoopResult::Blocked { .. });
    emit_turn_execution_metrics(TurnExecutionMetrics {
        attempts_made: 1,
        retry_count: 0,
        history_snapshot_bytes: turn.history_snapshot_bytes,
        timeout_secs: s.harness_config.max_tool_wall_clock_secs,
        elapsed_ms: turn.elapsed.as_millis(),
        outcome,
    });

    let mut checkpoint = SessionCheckpointOutcome::without_archive(blocked);
    if let Some(archive) = s.session_archive.as_mut() {
        archive.set_attention(attention);
        let messages: Vec<SessionMessage> = s.runtime.state.messages.iter().map(SessionMessage::from).collect();
        let recent_messages = messages[messages.len().saturating_sub(RECENT_MESSAGE_LIMIT)..].to_vec();
        let args = SessionProgressArgs {
            total_messages: messages.len(),
            distinct_tools: s.session_stats.sorted_tools(),
            messages,
            recent_messages,
            turn_number: s.next_checkpoint_turn.saturating_sub(1).max(1),
            token_usage: None,
            max_context_tokens: None,
            loaded_skills: Some(s.loaded_skills.read().await.keys().cloned().collect()),
            turn_diagnostics: turn.diagnostics,
        };
        checkpoint = persist_session_checkpoint(archive, args, blocked).await;
    }

    let (_, steering) = s.runtime.split_mut();
    if checkpoint.history_checkpoint_succeeded() {
        steering.acknowledge_durable_follow_up_intents();
    } else if s.session_archive.is_none() || checkpoint.history_persistence_disabled() {
        steering.release_in_flight_follow_up_intents_without_persistence();
    }
    let steering_update = vtcode_core::compaction::memory_envelope::SessionMemoryEnvelopeUpdate {
        pending_intents: Some(steering.pending_follow_up_intents_snapshot()),
        applied_intent_ids: steering.applied_follow_up_intent_ids().iter().cloned().collect(),
        ..Default::default()
    };
    let session_id = s.harness_session_id();
    if let Err(error) = refresh_session_memory_envelope(
        &s.config.workspace,
        &session_id,
        s.vt_cfg.as_ref(),
        &s.runtime.state.messages,
        &s.session_stats,
        Some(&steering_update),
    )
    .await
    {
        tracing::warn!(%error, %session_id, "Failed to refresh session memory envelope after turn");
    }
    checkpoint
}
