//! A session that continues on another route than the one it was saved on.
//!
//! The model picker compacts when the route changes inside a running session.
//! A desktop model change restarts the session, `--model` can change the route
//! of a resumed one, and a saved route may be unavailable here. Those get the
//! same step, but only once a turn runs: opening a session to read it must
//! neither send its history anywhere nor change what is saved.
//!
//! Until then the archive keeps the saved route. It is the only record of which
//! route the reasoning items in the history belong to.

use std::path::PathBuf;

use anyhow::Result;
use chrono::{DateTime, Utc};
use tokio::sync::Notify;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::threads::ArchivedSessionIntent;
use vtcode_core::hooks::LifecycleHookEngine;
use vtcode_core::llm::provider::{LLMProvider, Message, MessageRole};
use vtcode_core::utils::session_archive::{SessionArchive, SessionArchiveMetadata, SessionListing, SessionSnapshot};
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
use vtcode_ui::tui::app::InlineHandle;

use super::{ModelRouteSwitch, ModelSwitchCompactionTargets, apply_model_switch_compaction, is_real_model_switch};
use crate::agent::runloop::ResumeSession;
use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::stop_requests::await_with_stop;

/// The switch a resumed session still owes, kept until its first turn.
#[derive(Debug)]
pub(crate) struct ResumedRouteSwitch {
    saved_provider: String,
    saved_model: String,
    opened_provider: String,
    opened_model: String,
    /// Messages the session was opened with. Later ones, such as the prompt and
    /// what hooks add to it, belong to the new route.
    saved_messages: usize,
    archive: Option<ArchiveRoute>,
}

/// What the archive records once the switch is made.
#[derive(Debug)]
struct ArchiveRoute {
    started_at: DateTime<Utc>,
    reasoning_effort: String,
    prompt_cache_lineage_id: Option<String>,
}

impl ResumedRouteSwitch {
    /// Detect a changed route and put the saved one back into `archive`.
    pub(crate) fn detect(
        resume: Option<&ResumeSession>,
        config: &CoreAgentConfig,
        archive: &mut Option<SessionArchive>,
    ) -> Option<Self> {
        let resume = resume?;
        let snapshot = resume.snapshot();
        let saved = &snapshot.metadata;
        if saved.provider.is_empty()
            || saved.model.is_empty()
            || !is_real_model_switch(&saved.provider, &saved.model, &config.provider, &config.model)
        {
            return None;
        }
        let archive = archive.as_mut().map(|archive| {
            let mut metadata = archive.metadata().clone();
            let route = ArchiveRoute {
                started_at: match resume.intent() {
                    ArchivedSessionIntent::ResumeInPlace => snapshot.started_at,
                    ArchivedSessionIntent::ForkNewArchive { .. } => Utc::now(),
                },
                reasoning_effort: std::mem::take(&mut metadata.reasoning_effort),
                prompt_cache_lineage_id: metadata.prompt_cache_lineage_id.take(),
            };
            metadata.provider.clone_from(&saved.provider);
            metadata.model.clone_from(&saved.model);
            metadata.reasoning_effort.clone_from(&saved.reasoning_effort);
            metadata.prompt_cache_lineage_id.clone_from(&saved.prompt_cache_lineage_id);
            *archive = reopen(archive.path().to_path_buf(), route.started_at, metadata);
            route
        });
        Some(Self {
            saved_provider: saved.provider.clone(),
            saved_model: saved.model.clone(),
            opened_provider: config.provider.clone(),
            opened_model: config.model.clone(),
            saved_messages: usize::MAX,
            archive,
        })
    }

    /// Record how many messages the session was opened with.
    pub(crate) fn with_saved_messages(mut self, count: usize) -> Self {
        self.saved_messages = count;
        self
    }
}

/// The same archive file with other metadata.
fn reopen(path: PathBuf, started_at: DateTime<Utc>, metadata: SessionArchiveMetadata) -> SessionArchive {
    let snapshot = SessionSnapshot {
        metadata: metadata.clone(),
        started_at,
        ended_at: started_at,
        total_messages: 0,
        distinct_tools: Vec::new(),
        transcript: Vec::new(),
        messages: Vec::new(),
        progress: None,
        error_logs: Vec::new(),
    };
    SessionArchive::resume_from_listing(&SessionListing { path, snapshot }, metadata)
}

pub(crate) struct ResumedRouteContext<'a> {
    pub(crate) config: &'a CoreAgentConfig,
    pub(crate) vt_cfg: Option<&'a VTCodeConfig>,
    pub(crate) provider: &'a dyn LLMProvider,
    pub(crate) renderer: &'a mut AnsiRenderer,
    pub(crate) handle: &'a InlineHandle,
    pub(crate) ctrl_c_state: &'a CtrlCState,
    pub(crate) ctrl_c_notify: &'a Notify,
    pub(crate) history: &'a mut Vec<Message>,
    pub(crate) session_stats: &'a mut SessionStats,
    pub(crate) context_manager: &'a mut ContextManager,
    pub(crate) session_archive: &'a mut Option<SessionArchive>,
    pub(crate) session_id: &'a str,
    pub(crate) thread_id: &'a str,
    pub(crate) lifecycle_hooks: Option<&'a LifecycleHookEngine>,
    pub(crate) harness_emitter: Option<&'a HarnessEventEmitter>,
}

/// Make the switch a resumed session still owes, before its first turn.
///
/// `prompt_index` is where the turn's prompt sits in the history, if known.
/// Returns where it sits afterwards. A stop leaves the switch for the next turn.
pub(crate) async fn settle_resumed_route(
    context: ResumedRouteContext<'_>,
    prompt_index: Option<usize>,
) -> Result<Option<usize>> {
    let ResumedRouteContext {
        config,
        vt_cfg,
        provider,
        renderer,
        handle,
        ctrl_c_state,
        ctrl_c_notify,
        history,
        session_stats,
        context_manager,
        session_archive,
        session_id,
        thread_id,
        lifecycle_hooks,
        harness_emitter,
    } = context;
    let Some(pending) = session_stats.resumed_route_switch.take() else {
        return Ok(prompt_index);
    };

    // `/compact` or `/clear` can leave fewer messages than were opened, so the
    // prompt bounds the saved part too. A queued follow-up reports no index but
    // is the last message.
    let before_prompt = prompt_index.unwrap_or_else(|| match history.last() {
        Some(message) if message.role == MessageRole::User => history.len() - 1,
        _ => history.len(),
    });
    let boundary = pending.saved_messages.min(before_prompt).min(history.len());
    let mut prompt_index = prompt_index;
    // Another pick in the running session has already converted the history.
    let still_on_opened_route =
        !is_real_model_switch(&pending.opened_provider, &pending.opened_model, &config.provider, &config.model);
    if still_on_opened_route && boundary > 0 {
        // Work on a copy: a stop drops the future and must not lose messages.
        let mut saved = history[..boundary].to_vec();
        let switched = await_with_stop(
            ctrl_c_state,
            ctrl_c_notify,
            apply_model_switch_compaction(
                renderer,
                handle,
                ModelRouteSwitch {
                    prev_provider: pending.saved_provider.clone(),
                    prev_model: pending.saved_model.clone(),
                    new_provider: config.provider.clone(),
                    new_model: config.model.clone(),
                },
                true,
                provider,
                &config.workspace,
                vt_cfg,
                &mut ModelSwitchCompactionTargets {
                    history: &mut saved,
                    session_stats: &mut *session_stats,
                    context_manager,
                    session_id,
                    thread_id,
                    lifecycle_hooks,
                    harness_emitter,
                },
            ),
        )
        .await;
        let Some(switched) = switched else {
            session_stats.resumed_route_switch = Some(pending);
            return Ok(prompt_index);
        };
        switched?;
        prompt_index = prompt_index.map(|index| index - boundary + saved.len());
        history.splice(..boundary, saved);
    }

    if let (Some(archive), Some(route)) = (session_archive.as_mut(), pending.archive) {
        let mut metadata = archive.metadata().clone();
        metadata.provider.clone_from(&config.provider);
        metadata.model.clone_from(&config.model);
        metadata.reasoning_effort = route.reasoning_effort;
        metadata.prompt_cache_lineage_id = route.prompt_cache_lineage_id;
        *archive = reopen(archive.path().to_path_buf(), route.started_at, metadata);
    }
    Ok(prompt_index)
}

#[cfg(test)]
mod tests;
