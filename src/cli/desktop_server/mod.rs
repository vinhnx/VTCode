mod browser_link;
mod command_output;
mod composer_resources;
mod computer_preview;
mod config_settings;
mod diagnostics;
mod live_config;
mod mcp_app;
mod session_options;
mod session_preferences;
mod shared_preferences;
mod theme_preferences;
mod workspace_trust;

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, Notify, mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::timeout;
use vtcode_config::VTCodeConfig;
use vtcode_config::models::{ModelId, model_catalog_entry};
use vtcode_core::core::threads::ArchivedSessionIntent;
use vtcode_core::tools::SpooledOutputReference;
use vtcode_core::utils::session_archive::{
    SessionListing, find_session_by_identifier, generate_session_archive_identifier, history_persistence_enabled,
    list_recent_session_summaries_in_workspace, reserve_session_archive_identifier, session_listing_matches_workspace,
};
use vtcode_desktop_protocol as protocol;
use vtcode_desktop_protocol::{
    ConfigurationSnapshot, InteractionChoice, InteractionKind, InteractionRegistry, InteractionRequest,
    InteractionStep, ModelCapabilities, ModelInfo, ModelSelectParams, Request, RequestId, SessionSummary,
    ThreadEventNotification,
};
use vtcode_ui::tui::app::{
    ContentPart, HostCommandReceiver, HostInteraction, InlineCommand, InlineEvent, TransientHotkeyAction,
    host_interaction_from_command, host_interaction_hotkey_response, host_interaction_response, new_host_session,
};
use vtcode_webmcp::runtime::{
    AppliedChange, CheckResult, FileSnapshot, PatchProposal, RuntimeAdapter, RuntimeStatus, TurnResult, WorkspaceFile,
};
use vtcode_webmcp::{FileChange, FilesystemWorkspace};

use crate::agent::agents::{ResumeSession, load_resume_session};
use crate::agent::runloop::unified::QueuedInput;
use crate::agent::runloop::unified::stop_requests::StopHandleSlot;
use crate::agent::runloop::unified::turn::run_single_agent_loop_unified_with_host;
use crate::agent::runloop::unified::webmcp::{WebmcpListener, browser_workspace, configured_origins};
use crate::startup::StartupContext;

mod cancel;
#[cfg(test)]
use cancel::{CANCEL_ESCALATION, EscalationWaits};
use cancel::{escalation_waits_for_force, spawn_cancel_refire, spawn_cancel_watchdog, spawn_late_stop_signal};
use live_config::LiveConfig;
mod catalog;
mod dispatch;
use dispatch::{
    ensure_no_active_turn, handle_request, join_host_command_bridge, parse_params, protocol_interaction_kind,
    send_notification, shutdown_current_session,
};
mod goal;
mod interaction_respond;
use interaction_respond::dispatch_interaction_response;
mod pump;
mod recent_prompts;
#[cfg(test)]
use pump::{publish_interaction, sanitize_primary_agent_display};
#[cfg(test)]
use pump::{publish_primary_agent_changed, publish_thread_event};
use pump::{respond_to_interaction, runtime_notification, spawn_session_pump};
mod turn_queue;
use turn_queue::{EnqueueMode, dispatch_drained_turn, enqueue_turn, publish_queue_status_sync};
mod turn_undo;
mod update_install;
use update_install::install_state;
mod webmcp;
#[cfg(test)]
use webmcp::install_session_runtime;
use webmcp::{DesktopWebmcpRuntime, ensure_session_not_held_elsewhere, start_session};
mod restore;
mod secret_store;
mod storage;
mod subagents;
mod tasks;
use catalog::{
    active_agent_config, catalog_models, configuration_snapshot, deferred_external_preset_error,
    effective_speed_config, sanitize_public_error, update_status_snapshot, workspace_label,
};
use restore::{RestoredInspectorHistory, read_restored_spool_page, restored_history_page, restored_inspector_history};
#[cfg(test)]
use restore::{read_restored_spool_text, restore_spooled_tool_output};

const MAX_RESTORED_MESSAGES: usize = protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES;
const MAX_RESTORED_MESSAGE_BYTES: usize = 4 * 1024;
const MAX_RESTORED_HISTORY_BYTES: usize = 700 * 1024;
const MAX_RESTORED_SPOOLED_OUTPUT_BYTES: usize = protocol::MAX_SESSION_OUTPUT_PAGE_BYTES;
const RESTORED_OUTPUT_TRUNCATION_SUFFIX: &str = protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX;
const INTERNAL_RUNTIME_GENERATION: &str = "_vtcodeRuntimeGeneration";
const SESSION_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(8);
const RUNLOOP_EXIT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
#[error("resolve the pending startup interaction before submitting a turn")]
struct StartupInteractionPending;

#[derive(Default)]
struct ServerState {
    initialized: bool,
    /// Version negotiated with the client; `None` before the handshake.
    client_protocol: Option<protocol::ProtocolVersion>,
    /// Open while the running version's release notes are being fetched.
    release_notes_warm: Option<watch::Receiver<()>>,
    session_id: Option<String>,
    runtime: Option<RuntimeSession>,
    /// Identity of the installed runtime, distinct from the durable session id.
    runtime_generation: Option<uuid::Uuid>,
    active_turn_id: Option<String>,
    /// Turn that `turn.failed` just released. The `turn.blocked` that follows
    /// it belongs to this turn, not to a queued one dispatched in between.
    failed_turn_id: Option<String>,
    session_transitioning: bool,
    cancel_requested_turn: Option<String>,
    /// Test-only escalation bounds so cancel-watchdog regressions run with
    /// short deterministic waits instead of the production grace periods.
    #[cfg(test)]
    escalation_waits: Option<EscalationWaits>,
    /// Prompts queued behind the active turn; drained FIFO on terminal events
    /// with CLI batching semantics. Desktop agent switches require an idle
    /// session, so every entry carries `primary_agent: None`.
    queue: VecDeque<QueuedInput>,
    /// Set when a stop interrupts a turn with prompts queued behind it. FIFO
    /// drain waits for an explicit resume or the next submission. Read it
    /// through `queue_is_paused`, which ignores it once the queue is empty.
    queue_paused: bool,
    /// Queue entry awaiting a live steering receipt. FIFO drain waits for its outcome.
    queued_steer_entry_id: Option<String>,
    /// Total oldest queued prompts discarded by the soft cap.
    queue_dropped_total: usize,
    pending_interactions: std::collections::HashMap<String, PendingInteraction>,
    interaction_registry: InteractionRegistry,
    browser_calls: browser_link::BrowserCalls,
    /// Provider/model override applied to every session started after a
    /// `config/select`; the session restarts so the runtime rebuilds cleanly.
    model_override: Option<ModelSelectParams>,
    /// Credentials resolved for `model_override` at select time. Always `Some`
    /// once an override is active; `OverrideAuth::error` records a failed
    /// resolution so the snapshot reports `authenticated: false`.
    model_override_auth: Option<catalog::OverrideAuth>,
    /// Route restored from the selected archived session. It outranks
    /// `model_override` until a new session, another load, or `config/select`.
    restored_route: Option<catalog::RestoredRoute>,
    /// Credentials saved via `config/secret/store` for the boot provider,
    /// re-resolved at save time so in-app key saves apply without a restart.
    secret_store_auth: Option<catalog::StoredSecretAuth>,
    session_options: protocol::SessionOptionsSelectParams,
    permission_before_full_access: Option<protocol::PermissionMode>,
    /// Recent Desktop changes layered over the process-start CLI config until restart.
    fast_mode_overrides: std::collections::HashMap<String, bool>,
    /// Canonical spool paths for the selected session's paged historical outputs.
    /// Paths stay inside the service and are revalidated before each bounded read.
    restored_output_spools: std::collections::HashMap<String, String>,
    /// Completed live output references, scoped to the runtime that emitted them.
    live_output_spools: std::collections::HashMap<String, LiveOutputSpool>,
    theme_override: Option<String>,
    webmcp_event_hub: Option<vtcode_webmcp::WebmcpEventHub>,
}

struct LiveOutputSpool {
    session_id: String,
    generation: uuid::Uuid,
    path: String,
}

struct RuntimeSession {
    session_id: String,
    input: mpsc::UnboundedSender<InlineEvent>,
    /// Out-of-band stop handles published by the runloop after shell setup.
    /// Firing these is what actually stops a running turn; the queued
    /// `InlineEvent::Cancel` only dismisses overlay waits.
    stop: StopHandleSlot,
    exit: oneshot::Receiver<std::result::Result<(), String>>,
    abort: AbortHandle,
    command_forwarder: std::thread::JoinHandle<()>,
}

#[derive(Clone)]
struct PendingInteraction {
    session_id: String,
    turn_id: String,
    view: HostInteraction,
}

/// One queued outbound frame. Streamed events ride the hot path, so
/// they travel pre-serialized (one typed pass at publish, zero DOM work at
/// write time); every other notification keeps the `Value` payload.
enum OutboundNotification {
    Value(protocol::Notification),
    Frame {
        #[cfg_attr(not(test), expect(dead_code, reason = "the frame bytes already carry the method"))]
        method: &'static str,
        frame: Vec<u8>,
        generation: Option<uuid::Uuid>,
    },
}

impl OutboundNotification {
    #[cfg(test)]
    fn method(&self) -> &str {
        match self {
            Self::Value(notification) => &notification.method,
            Self::Frame { method, .. } => method,
        }
    }

    #[cfg(test)]
    fn params(&self) -> Value {
        match self {
            Self::Value(notification) => notification.params.clone(),
            Self::Frame { frame, .. } => serde_json::from_slice::<Value>(frame)
                .ok()
                .and_then(|value| value.get("params").cloned())
                .unwrap_or(Value::Null),
        }
    }
}

struct ServiceContext {
    startup: StartupContext,
    /// Current workspace configuration. `startup.config` is the boot snapshot.
    live: LiveConfig,
    workspace: PathBuf,
    state: std::sync::Arc<Mutex<ServerState>>,
    notifications: mpsc::Sender<OutboundNotification>,
    turn_finished: std::sync::Arc<Notify>,
    webmcp: Mutex<Option<WebmcpListener>>,
}

pub(crate) async fn handle_desktop_server_command(startup: &StartupContext) -> Result<()> {
    // The desktop frontend maps interaction and turn events to its own in-app
    // toasts and OS banners. Other backend notifications remain enabled.
    vtcode_core::notifications::set_global_frontend_notification_ownership(true);
    let workspace = vtcode_commons::paths::canonicalize(&startup.workspace)
        .with_context(|| format!("failed to resolve workspace {}", startup.workspace.display()))?;
    let (notifications, mut notification_rx) = mpsc::channel(protocol::DEFAULT_QUEUE_CAPACITY);
    let context = ServiceContext {
        live: LiveConfig::new(startup.config.clone(), true),
        startup: startup.clone(),
        workspace,
        state: std::sync::Arc::new(Mutex::new(ServerState::default())),
        notifications,
        turn_finished: std::sync::Arc::new(Notify::new()),
        webmcp: Mutex::new(None),
    };
    context.state.lock().await.release_notes_warm = Some(spawn_release_notes_warm());
    context.live.seed_models().await;
    live_config::refresh_discovered_models(&context);
    crate::startup::spawn_system_prompt_size_check(startup.config.clone(), startup.workspace.clone());
    // An in-app install keeps the superseded bundle aside so the service that
    // performed the swap is not running from a directory being deleted. Now
    // that this launch runs from the replacement, clear that backup. Purely
    // best-effort: startup must never fail on stale disk state.
    crate::updater::cleanup_previous_desktop_bundle();

    let stdin = tokio::io::stdin();
    let mut reader = protocol::FrameReader::new(BufReader::new(stdin));
    let mut stdout = tokio::io::stdout();
    let mut keep_running = true;

    while keep_running {
        tokio::select! {
            frame = reader.read() => {
                match frame {
                    Ok(Some(frame)) => {
                        keep_running = process_frame(&context, &mut stdout, &mut notification_rx, &frame).await?;
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(target: "vtcode.desktop", error = %error, "rejected desktop protocol frame");
                        let response = protocol::error_response(None, -32700, "invalid or oversized JSON-RPC frame");
                        protocol::write_frame(&mut stdout, &response).await?;
                    }
                }
            }
            notification = notification_rx.recv() => {
                if let Some(notification) = notification {
                    write_runtime_checked_notification(&context, &mut stdout, notification).await?;
                }
            }
        }
    }

    shutdown_current_session(&context, true).await?;
    stop_webmcp_bridge(&context).await;
    let _ = stdout.flush().await;
    Ok(())
}

/// Fetch the running version's release notes when the cache lacks them.
///
/// The desktop service never runs the CLI's interactive preflight, so a cold
/// or stale cache would leave `update/status` with no current-release notes
/// and the "what's new" banner would never arm. The client is already waiting
/// for `desktop/initialize`, so only `update/status` waits for this fetch. The
/// receiver closes when the fetch ends, and the bound covers an offline launch.
fn spawn_release_notes_warm() -> watch::Receiver<()> {
    let (done, warm) = watch::channel(());
    tokio::spawn(async move {
        if let Err(error) = timeout(Duration::from_secs(1), crate::updater::backfill_current_release_notes(1)).await {
            tracing::debug!(target: "vtcode.desktop", %error, "release notes warm skipped");
        }
        drop(done);
    });
    warm
}

/// Answer `update/status` once `warm` closes, without holding up the request
/// loop. The client matches responses by id, so a late one is fine.
fn spawn_update_status_response(
    id: RequestId,
    mut warm: watch::Receiver<()>,
    notifications: mpsc::Sender<OutboundNotification>,
) {
    let status = async move {
        while warm.changed().await.is_ok() {}
        Ok(serde_json::to_value(update_status_snapshot()?)?)
    };
    spawn_response(id, protocol::method::UPDATE_STATUS, status, notifications);
}

/// Whether `composer/resources` can be answered beside the request loop. The
/// loop answers it otherwise, with the reason.
async fn may_read_resources(context: &ServiceContext) -> bool {
    context.state.lock().await.initialized && ensure_no_active_turn(context).await.is_ok()
}

/// Answer a request from its own task, for work that must not hold up the
/// requests behind it.
fn spawn_response(
    id: RequestId,
    method: &'static str,
    result: impl Future<Output = Result<Value>> + Send + 'static,
    notifications: mpsc::Sender<OutboundNotification>,
) {
    tokio::spawn(async move {
        let encoded = result
            .await
            .and_then(|value| Ok(protocol::success_response(id.clone(), value)?))
            .map_or_else(
                |error| {
                    let message = sanitize_public_error(&error.to_string());
                    serde_json::to_vec(&protocol::error_response(Some(id), -32000, message))
                },
                |response| serde_json::to_vec(&response),
            );
        match encoded {
            Ok(frame) => {
                let _disconnected = notifications
                    .send(OutboundNotification::Frame { method, frame, generation: None })
                    .await;
            }
            Err(error) => tracing::warn!(target: "vtcode.desktop", method, %error, "failed to encode a response"),
        }
    });
}

async fn process_frame<W>(
    context: &ServiceContext,
    stdout: &mut W,
    notifications: &mut mpsc::Receiver<OutboundNotification>,
    frame: &[u8],
) -> Result<bool>
where
    W: AsyncWrite + Unpin,
{
    let value = match serde_json::from_slice::<Value>(frame) {
        Ok(value) => value,
        Err(_) => {
            protocol::write_frame(stdout, &protocol::error_response(None, -32700, "invalid JSON-RPC message")).await?;
            return Ok(true);
        }
    };

    let Some(raw_id) = value.get("id") else {
        // Notifications carry no response id. The v1 desktop client uses
        // requests for state-changing commands so they can observe failures.
        return Ok(true);
    };
    let request_id = serde_json::from_value::<RequestId>(raw_id.clone()).ok();
    let request = match serde_json::from_value::<Request>(value) {
        Ok(request) if request.jsonrpc == "2.0" && !request.method.trim().is_empty() => request,
        _ => {
            let response = protocol::error_response(request_id, -32600, "invalid JSON-RPC request");
            protocol::write_frame(stdout, &response).await?;
            return Ok(true);
        }
    };

    if request.method == protocol::method::UPDATE_STATUS {
        let warm = {
            let state = context.state.lock().await;
            state.release_notes_warm.clone().filter(|_| state.initialized)
        };
        if let Some(warm) = warm.filter(|warm| warm.has_changed().is_ok()) {
            spawn_update_status_response(request.id, warm, context.notifications.clone());
            return Ok(true);
        }
    }

    // Reading every skill and plugin takes a while on a cold disk. It needs no
    // session, so the requests behind it, such as a prompt, go first.
    if request.method == protocol::method::COMPOSER_RESOURCES && may_read_resources(context).await {
        let workspace = context.workspace.clone();
        spawn_response(
            request.id,
            protocol::method::COMPOSER_RESOURCES,
            async move { Ok(serde_json::to_value(composer_resources::discover_bounded(workspace).await?)?) },
            context.notifications.clone(),
        );
        return Ok(true);
    }

    let response = if request.method == protocol::method::SHUTDOWN {
        // Shutdown can wait for the event pump, which itself may be blocked on
        // this bounded queue. Keep draining until the request is complete.
        let request_future = handle_request(context, &request);
        tokio::pin!(request_future);
        loop {
            tokio::select! {
                result = &mut request_future => break result,
                Some(notification) = notifications.recv() => {
                    write_runtime_checked_notification(context, stdout, notification).await?;
                }
            }
        }
    } else {
        handle_request(context, &request).await
    };
    if request.method == protocol::method::SHUTDOWN {
        // The pump can finish just after queueing its final event. Flush the
        // bounded backlog before sending the shutdown response and exiting.
        for _ in 0..protocol::DEFAULT_QUEUE_CAPACITY {
            let Ok(notification) = notifications.try_recv() else {
                break;
            };
            write_runtime_checked_notification(context, stdout, notification).await?;
        }
    }
    match response {
        Ok((result, should_stop)) => {
            let response = protocol::success_response(request.id, result)?;
            protocol::write_frame(stdout, &response).await?;
            Ok(!should_stop)
        }
        Err(error) => {
            tracing::warn!(target: "vtcode.desktop", method = %request.method, error = %sanitize_public_error(&error.to_string()), "desktop request failed");
            let code = if error.downcast_ref::<StartupInteractionPending>().is_some() {
                protocol::STARTUP_INTERACTION_PENDING_ERROR
            } else {
                -32000
            };
            let response = protocol::error_response(Some(request.id), code, sanitize_public_error(&error.to_string()));
            protocol::write_frame(stdout, &response).await?;
            Ok(true)
        }
    }
}

/// Runtime-originated notifications can remain buffered across a restart.
/// The tag is internal to this service and is removed before protocol output.
async fn write_runtime_checked_notification<W>(
    context: &ServiceContext,
    stdout: &mut W,
    notification: OutboundNotification,
) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    match notification {
        OutboundNotification::Value(mut notification) => {
            if let Some(tag) = notification
                .params
                .as_object_mut()
                .and_then(|params| params.remove(INTERNAL_RUNTIME_GENERATION))
            {
                let generation = tag.as_str().and_then(|value| uuid::Uuid::parse_str(value).ok());
                let state = context.state.lock().await;
                if generation.is_none() || generation != state.runtime_generation {
                    return Ok(());
                }
            }
            protocol::write_frame(stdout, &notification).await?;
        }
        OutboundNotification::Frame { mut frame, generation, .. } => {
            // Same stale-generation drop as the tagged `Value` path; the
            // frame bytes were size-checked at publish.
            if generation.is_some() {
                let state = context.state.lock().await;
                if generation != state.runtime_generation {
                    return Ok(());
                }
            }
            frame.push(b'\n');
            stdout.write_all(&frame).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

async fn webmcp_status(context: &ServiceContext) -> protocol::WebmcpBridgeStatus {
    reap_stopped_webmcp_bridge(context).await;
    let (session_id, turns_available) = {
        let state = context.state.lock().await;
        let session_id = state.session_id.clone();
        let turns_available = !state.session_transitioning
            && state.pending_interactions.is_empty()
            && state.active_turn_id.is_none()
            && state.runtime.as_ref().is_some_and(|runtime| {
                Some(runtime.session_id.as_str()) == session_id.as_deref() && !runtime.input.is_closed()
            });
        (session_id, turns_available)
    };
    let endpoint = context
        .webmcp
        .lock()
        .await
        .as_ref()
        .filter(|bridge| bridge.is_running())
        .map(|bridge| bridge.endpoint().to_owned());
    protocol::WebmcpBridgeStatus {
        running: endpoint.is_some(),
        endpoint,
        allowed_origins: context.live.get().webmcp.allowed_origins.clone(),
        session_id,
        turns_available,
        workspace: context.workspace.to_string_lossy().into_owned(),
    }
}

async fn pair_webmcp(
    context: &ServiceContext,
    params: protocol::WebmcpPairParams,
) -> Result<protocol::WebmcpPairResult> {
    reap_stopped_webmcp_bridge(context).await;
    let settings = &context.live.get().webmcp;
    let origin = params.origin.trim();
    if origin != params.origin || !vtcode_commons::validation::is_valid_origin(origin) {
        bail!("enter an exact browser origin, such as https://example.test");
    }
    let allowed_origins = configured_origins(settings, origin)?;

    let mut bridge_slot = context.webmcp.lock().await;
    let bridge = match bridge_slot.as_ref() {
        Some(bridge) => bridge,
        None => {
            let adapter = DesktopWebmcpRuntime {
                workspace: browser_workspace(&context.workspace).await?,
                state: std::sync::Arc::clone(&context.state),
                notifications: context.notifications.clone(),
            };
            let bridge = WebmcpListener::start(adapter, settings, allowed_origins).await?;
            context.state.lock().await.webmcp_event_hub = Some(bridge.event_hub());
            bridge_slot.insert(bridge)
        }
    };
    let pairing = bridge.pair(origin, params.replace)?;
    Ok(protocol::WebmcpPairResult {
        endpoint: bridge.endpoint().to_owned(),
        origin: origin.to_string(),
        pairing_code: pairing.code().to_string(),
        expires_in_secs: pairing.expires_in().as_secs(),
    })
}

async fn stop_webmcp_bridge(context: &ServiceContext) {
    let bridge = context.webmcp.lock().await.take();
    context.state.lock().await.webmcp_event_hub = None;
    if let Some(bridge) = bridge {
        bridge.stop().await;
    }
}

async fn reap_stopped_webmcp_bridge(context: &ServiceContext) {
    let bridge = {
        let mut slot = context.webmcp.lock().await;
        if slot.as_ref().is_some_and(|bridge| !bridge.is_running()) {
            slot.take()
        } else {
            None
        }
    };
    if let Some(bridge) = bridge {
        context.state.lock().await.webmcp_event_hub = None;
        bridge.stop().await;
    }
}

#[cfg(test)]
mod tests;
