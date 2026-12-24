//! Session setup for the unified agent loop.
//!
//! Builds every loop-lived value: thread/archive bootstrap, the static-first
//! shell, UI setup, registry completion, runtime construction, and the
//! interaction-loop state (queues, guards, trackers, placeholders). Fields
//! stay in declaration order so guard drop order matches the inline setup.
//!
//! [`SetupFlow::Break`] ends the iteration before the loop starts (init was
//! cancelled or exited); [`SetupFlow::Proceed`] hands ownership to the loop.

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU64};
use std::time::{Duration, Instant};

use anyhow::Result;
use hashbrown::HashMap;
use tokio::sync::{Notify, RwLock, broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use vtcode_commons::TaskGuard;
use vtcode_config::core::agent::AgentHarnessConfig;
use vtcode_config::loader::SimpleConfigWatcher;
use vtcode_core::acp::ToolPermissionCache;
use vtcode_core::config::PermissionsConfig;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::error_recovery::ErrorRecoveryState;
use vtcode_core::core::agent::runtime::AgentRuntime;
use vtcode_core::core::agent::snapshots::SnapshotManager;
use vtcode_core::core::decision_tracker::DecisionTracker;
use vtcode_core::core::telemetry::TelemetryManager;
use vtcode_core::core::threads::ThreadRuntimeHandle;
use vtcode_core::core::trajectory::TrajectoryLogger;
use vtcode_core::hooks::{LifecycleHookEngine, SessionEndReason};
use vtcode_core::llm::provider::{LLMProvider, ToolDefinition};
use vtcode_core::primary_agent::ActivePrimaryAgentState;
use vtcode_core::skills::types::Skill;
use vtcode_core::subagents::BackgroundCompletionEvent;
use vtcode_core::tools::adaptive_rate_limiter::AdaptiveRateLimiter;
use vtcode_core::tools::autonomous_executor::AutonomousExecutor;
use vtcode_core::tools::circuit_breaker::CircuitBreaker;
use vtcode_core::tools::exec_session::{ExecSessionCompletionEvent, ExecSessionManager};
use vtcode_core::tools::health::ToolHealthTracker;
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_core::tools::{ApprovalRecorder, ToolResultCache};
use vtcode_core::utils::session_archive::SessionArchive;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
use vtcode_ui::tui::app::{InlineHandle, InlineHeaderContext, InlineSession};

use super::*;
use crate::agent::runloop::git::FileStat;
use crate::agent::runloop::mcp_events::McpPanelState;
use crate::agent::runloop::model_picker::ModelPickerState;
use crate::agent::runloop::unified::async_mcp_manager::AsyncMcpManager;
use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::QueuedInput;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::palettes::ActivePalette;
use crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState;
use crate::agent::runloop::unified::run_loop_context::TurnRunId;
use crate::agent::runloop::unified::session_settings::{SessionSettingsControl, SharedSettingsSnapshot};
use crate::agent::runloop::unified::session_setup::{
    EditorOpenDispatcher, EditorOpenRequestSender, active_deferred_tool_policy, prepare_goal_runtime,
    refresh_tool_snapshot,
};
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::tool_call_safety::ToolCallSafetyValidator;
use crate::agent::runloop::unified::tool_catalog::ToolCatalogState;
use crate::agent::runloop::unified::webmcp::ActiveWebmcpBridge;
use crate::agent::runloop::unified::workspace_links::LinkedDirectory;
use crate::agent::runloop::welcome::SessionBootstrap;
use crate::updater::StartupUpdateNotice;

// `planning_resume.rs` and `state.rs` read this module's imports through
// `use super::*`, so the types they name stay imported here even when only
// a child uses them.
mod planning_resume;
mod stages;
mod state;

use planning_resume::{PlanningResumeContext, restore_planning_on_resume};
pub(super) use state::Setup;

/// How the session iteration proceeds after setup.
pub(super) enum SetupFlow<'a> {
    Break,
    Proceed(Box<Setup<'a>>),
}

/// Run critical session setup: thread, shell, UI, registry, runtime, and loop state.
pub(super) async fn run_session_setup<'a>(state: SessionLoopState<'a>) -> Result<SetupFlow<'a>> {
    let SessionLoopState {
        config,
        session_skip_confirmations,
        resume_state,
        config_watcher,
        vt_cfg,
        pending_session_start_trigger,
        next_session_primary_agent,
        steering_receiver,
        host_session,
        event_sender,
        stop_slot,
        terminal_enabled,
        skip_confirmations,
        full_auto,
        primary_agent_explicitly_configured,
        planning_entry_source,
    } = state;

    // Goal steering also runs in the regular CLI, where no host stop slot is
    // provided. Keep a session-local publication slot in both modes.
    let goal_slot = stop_slot
        .clone()
        .unwrap_or_else(crate::agent::runloop::unified::stop_requests::new_stop_handle_slot);
    let session_started_at = Instant::now();
    let resume_request = resume_state.take();
    let resume_ref = resume_request.as_ref();
    let session_trigger = pending_session_start_trigger.take().unwrap_or_else(|| {
        if resume_ref.is_some() {
            SessionStartTrigger::Resume
        } else {
            SessionStartTrigger::Startup
        }
    });
    let active_thread_label = resume_ref.map_or_else(|| "main".to_owned(), |request| request.thread_label().to_owned());

    let stages::ThreadBootstrapParts {
        start_code_changes,
        thread_handle,
        session_archive,
        resumed_route_switch,
    } = stages::bootstrap_thread(config, vt_cfg.as_ref(), resume_ref).await?;
    let session_setup_phase = vtcode_commons::startup_trace::phase_started();
    let session_primary_agent_override = next_session_primary_agent.take();
    let stages::ShellFlow::Proceed(shell_parts) = stages::launch_shell_and_critical(
        config,
        vt_cfg.as_ref(),
        full_auto,
        skip_confirmations,
        primary_agent_explicitly_configured,
        resume_ref,
        thread_handle.thread_id().as_str(),
        session_primary_agent_override.as_deref(),
        steering_receiver,
        &stop_slot,
        &goal_slot,
        host_session,
        session_started_at,
    )
    .await?
    else {
        return Ok(SetupFlow::Break);
    };
    let stages::ShellParts {
        shell,
        mut session_state,
        settings_sender,
        settings_receiver,
    } = *shell_parts;
    let stages::UiFlow::Proceed(ui_parts) = stages::initialize_ui_and_registry(
        config,
        vt_cfg.as_ref(),
        full_auto,
        skip_confirmations,
        primary_agent_explicitly_configured,
        &thread_handle,
        session_trigger,
        resume_ref,
        session_archive,
        &mut session_state,
        shell,
        session_primary_agent_override.as_deref(),
        session_started_at,
        session_setup_phase,
        &settings_sender,
        event_sender,
    )
    .await?
    else {
        return Ok(SetupFlow::Break);
    };
    let stages::UiParts {
        ui_setup,
        harness_config,
        turn_run_id,
        harness_emitter,
    } = *ui_parts;
    let stages::RuntimeParts {
        mut renderer,
        mut session,
        handle,
        mut header_context,
        ctrl_c_state,
        ctrl_c_notify,
        settings_snapshot,
        input_activity_counter,
        checkpoint_manager,
        session_archive,
        lifecycle_hooks,
        context_manager,
        default_placeholder,
        follow_up_placeholder,
        next_checkpoint_turn,
        mut session_end_reason,
        _file_palette_task_guard,
        _background_subprocess_task_guard,
        _startup_update_task_guard,
        _editor_open_coordinator_task_guard,
        _settings_task_guard,
        editor_open_sender,
        editor_open_dispatcher,
        startup_update_notice_rx,
        startup_update_cached_notice,
        session_bootstrap,
        provider_client,
        mut tool_registry,
        tools,
        tool_catalog,
        async_mcp_manager,
        mcp_panel_state,
        loaded_skills,
        mut active_primary_agent,
        decision_ledger,
        traj,
        telemetry,
        error_recovery,
        mut runtime,
        tool_result_cache,
        tool_permission_cache,
        permissions_state,
        approval_recorder,
        safety_validator,
        circuit_breaker,
        tool_health_tracker,
        rate_limiter,
        autonomous_executor,
        cancel_token,
        _cancel_guard,
        _signal_handler,
        mut session_stats,
    } = stages::build_runtime_parts(
        ui_setup,
        session_state,
        config,
        vt_cfg.as_ref(),
        resume_ref,
        &harness_emitter,
        &thread_handle,
        steering_receiver,
        terminal_enabled,
    )
    .await?;
    let mut plan_session = PlanningWorkflowSessionState::default();
    let entry_source = stages::enter_startup_planning(
        &mut session_stats,
        &mut plan_session,
        &mut active_primary_agent,
        &mut header_context,
        &handle,
        &mut session,
        &mut renderer,
        &tool_registry,
        &ctrl_c_state,
        &ctrl_c_notify,
        config,
        vt_cfg.as_ref(),
        resume_ref,
        planning_entry_source,
        &harness_emitter,
    )
    .await?;

    let linked_directories: Vec<LinkedDirectory> = Vec::with_capacity(4);
    let model_picker_state: Option<ModelPickerState> = None;
    let palette_state: Option<ActivePalette> = None;
    let last_forced_redraw = Instant::now();
    let input_status_state = InputStatusState::default();
    let dismissed_memory_cleanup_fingerprint: Option<(usize, usize)> = None;
    let prefer_latest_queued_input_once = false;
    let queue_paused_after_interrupt = false;
    restore_planning_on_resume(PlanningResumeContext {
        resuming: resume_ref.is_some(),
        entry_source,
        tool_registry: &tool_registry,
        plan_session: &mut plan_session,
        runtime: &mut runtime,
        harness_emitter: harness_emitter.as_ref(),
        thread_id: thread_handle.thread_id().as_str(),
        provider_name: provider_client.name(),
        model: &config.model,
        renderer: &mut renderer,
    })
    .await?;

    let queued_inputs: VecDeque<QueuedInput> = VecDeque::with_capacity(8);
    let background_completion_receiver = tool_registry
        .subagent_controller()
        .map(|controller| controller.subscribe_parent_background_completions());
    let _matrix_interrupt_guard =
        stages::spawn_matrix_interrupt_guard(&tool_registry, &harness_emitter, &ctrl_c_state).await?;
    let exec_session_manager = tool_registry.exec_session_manager();
    let exec_completion_receiver = Some(exec_session_manager.subscribe_completion());
    let exec_completion_notify = Some(exec_session_manager.completion_notify());
    let pending_background_completions = PendingBackgroundCompletions::default();
    let pending_matrix_note: Option<String> = None;
    let pending_monitor_note: Option<String> = None;
    let displayed_matrix_revision: Option<(String, u64)> = None;
    let (webmcp_prompt_sender, webmcp_prompt_receiver) = crate::agent::runloop::unified::webmcp::prompt_channel();
    let webmcp_prompt_receiver = Some(webmcp_prompt_receiver);
    let webmcp_bridge = None;
    let agent_touched_paths = BTreeSet::new();
    let ctrl_c_notice_displayed = false;
    let inline_prompt_cost_notice_shown = false;
    let mcp_catalog_initialized = tool_registry.mcp_client().is_some();
    let last_known_mcp_tools: Vec<String> = Vec::with_capacity(16);
    let pending_mcp_refresh = false;
    let last_mcp_refresh = Instant::now();
    let startup_update_requested_restart = stages::run_startup_update_prompt(
        &startup_update_cached_notice,
        &handle,
        &mut header_context,
        &mut renderer,
        &mut session,
        &ctrl_c_state,
        &ctrl_c_notify,
        config.workspace.as_path(),
        &harness_emitter,
    )
    .await?;

    if startup_update_requested_restart {
        session_end_reason = SessionEndReason::Completed;
    }

    // Show release notes on the first launch after an update. Only a real
    // terminal renders the transcript banner: a host session (desktop app)
    // discards terminal output and shows its own inline release-notes banner,
    // so printing here would mark the release seen without anyone seeing it.
    // The bootstrap snapshot is re-resolved live: the preflight fetch often
    // lands between hydration and this display point (first launch after an
    // external update), and serving it now beats deferring to a second launch.
    if terminal_enabled
        && !startup_update_requested_restart
        && let Some((ref version, ref highlights)) =
            crate::updater::resolve_release_notes_for_display(session_bootstrap.release_highlights.clone())
    {
        crate::updater::display_release_notes(&handle, version, highlights);
        crate::updater::record_current_version_seen();
    }
    // Terminal sessions need it too: a quit confirmed mid-turn lists live work.
    crate::agent::runloop::unified::stop_requests::publish_exec_registry(&goal_slot, &tool_registry);
    if let Some(slot) = stop_slot.as_ref() {
        // The exec-session handle lets a host escalation kill owned processes
        // directly when the runloop is wedged; sessions cannot predate the
        // registry, so publishing at the ready-mark covers every turn. The
        // registry clone shares session and verification state, so host-side
        // direct kills retire the same bookkeeping as the runloop's own
        // teardown instead of stranding it.
        crate::agent::runloop::unified::stop_requests::publish_exec_sessions(slot, &exec_session_manager);
        crate::agent::runloop::unified::stop_requests::mark_host_turns_ready(slot);
    }
    let goal_tracker = finalize_harness_on_err(
        harness_emitter.as_ref(),
        prepare_goal_runtime(
            vtcode_memory::session_directory(&config.workspace, thread_handle.thread_id().as_str()),
            &mut session_stats,
            &mut tool_registry,
            harness_emitter.clone(),
            Some(&goal_slot),
            crate::agent::runloop::unified::turn::tool_outcomes::helpers::goal_cross_turn_turns(vt_cfg.as_ref()),
            stop_slot.is_none().then(|| handle.clone()),
        )
        .await,
    )
    .await?;
    // Interactive CLI only: host sessions (desktop) already render the
    // tracker in their Tasks panel from the same `TrackerUpdated` event.
    if stop_slot.is_none() {
        if let Some(emitter) = harness_emitter.as_ref() {
            emitter.attach_task_tracker_handle(handle.clone())?;
        }
    }
    {
        let tool_documentation_mode = vt_cfg.as_ref().map(|cfg| cfg.agent.tool_documentation_mode).unwrap_or_default();
        let deferred_tool_policy = active_deferred_tool_policy(config, vt_cfg.as_ref(), &*provider_client);
        refresh_tool_snapshot(
            &tool_registry,
            &tools,
            &tool_catalog,
            config,
            vt_cfg.as_ref(),
            tool_documentation_mode,
            &deferred_tool_policy,
        )
        .await;
    }
    session_stats.resumed_route_switch =
        resumed_route_switch.map(|switch| switch.with_saved_messages(runtime.state.messages.len()));
    Ok(SetupFlow::Proceed(Box::new(Setup {
        config,
        session_skip_confirmations,
        resume_state,
        config_watcher,
        vt_cfg,
        pending_session_start_trigger,
        next_session_primary_agent,
        terminal_enabled,
        full_auto,
        session_started_at,
        active_thread_label,
        start_code_changes,
        thread_handle,
        harness_config,
        turn_run_id,
        harness_emitter,
        renderer,
        session,
        handle,
        header_context,
        ctrl_c_state,
        ctrl_c_notify,
        settings_snapshot,
        input_activity_counter,
        checkpoint_manager,
        session_archive,
        lifecycle_hooks,
        context_manager,
        default_placeholder,
        follow_up_placeholder,
        next_checkpoint_turn,
        session_end_reason,
        _file_palette_task_guard,
        _background_subprocess_task_guard,
        _startup_update_task_guard,
        _editor_open_coordinator_task_guard,
        _settings_task_guard,
        editor_open_sender,
        editor_open_dispatcher,
        startup_update_notice_rx,
        settings_receiver,
        session_bootstrap,
        provider_client,
        tool_registry,
        tools,
        tool_catalog,
        async_mcp_manager,
        mcp_panel_state,
        loaded_skills,
        active_primary_agent,
        decision_ledger,
        traj,
        telemetry,
        error_recovery,
        runtime,
        tool_result_cache,
        tool_permission_cache,
        permissions_state,
        approval_recorder,
        safety_validator,
        circuit_breaker,
        tool_health_tracker,
        rate_limiter,
        autonomous_executor,
        cancel_token,
        _cancel_guard,
        _signal_handler,
        session_stats,
        plan_session,
        goal_tracker,
        linked_directories,
        model_picker_state,
        palette_state,
        last_forced_redraw,
        input_status_state,
        dismissed_memory_cleanup_fingerprint,
        prefer_latest_queued_input_once,
        queue_paused_after_interrupt,
        queued_inputs,
        background_completion_receiver,
        _matrix_interrupt_guard,
        exec_session_manager,
        exec_completion_receiver,
        exec_completion_notify,
        pending_background_completions,
        pending_matrix_note,
        pending_monitor_note,
        displayed_matrix_revision,
        webmcp_prompt_sender,
        webmcp_prompt_receiver,
        webmcp_bridge,
        agent_touched_paths,
        ctrl_c_notice_displayed,
        inline_prompt_cost_notice_shown,
        mcp_catalog_initialized,
        last_known_mcp_tools,
        pending_mcp_refresh,
        last_mcp_refresh,
        startup_update_requested_restart,
    })))
}
