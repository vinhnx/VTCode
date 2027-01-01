//! Session setup: thread and archive, the static-first shell, UI, registry,
//! runtime, and startup planning.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use anyhow::Result;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use vtcode_commons::TaskGuard;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::runtime::AgentRuntime;
use vtcode_core::core::threads::ThreadRuntimeHandle;
use vtcode_core::utils::session_archive::SessionArchive;

use super::*;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::model_switch_compaction::ResumedRouteSwitch;
use crate::agent::runloop::unified::planning_workflow_state::{PLAN_PRIMARY_AGENT_NAME, PlanningWorkflowSessionState};
use crate::agent::runloop::unified::run_loop_context::CrossTurnTracker;
use crate::agent::runloop::unified::session_settings::SessionSettingsControl;
use crate::agent::runloop::unified::session_setup::{
    SessionShell, SessionUiLaunchOptions, active_deferred_tool_policy, initialize_session_shell, prepare_goal_runtime,
    refresh_tool_snapshot,
};
use crate::agent::runloop::unified::stop_requests::{self, InitializationExitContext, StopHandleSlot};
use crate::agent::runloop::unified::turn::tool_outcomes::helpers::goal_cross_turn_turns;

mod planning_resume;

use planning_resume::{PlanningResumeContext, restore_planning_on_resume};

struct ThreadBootstrapParts {
    start_code_changes: Option<hashbrown::HashMap<std::path::PathBuf, crate::agent::runloop::git::FileStat>>,
    thread_handle: ThreadRuntimeHandle,
    session_archive: Option<SessionArchive>,
    resumed_route_switch: Option<ResumedRouteSwitch>,
}

async fn bootstrap_thread(
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    resume: Option<&ResumeSession>,
) -> Result<ThreadBootstrapParts> {
    let archive_metadata = vtcode_core::core::threads::build_thread_archive_metadata(
        &config.workspace,
        &config.model,
        &config.provider,
        &config.theme,
        config.reasoning_effort.as_str(),
    )
    .with_debug_log_path(crate::main_helpers::runtime_debug_log_path().map(|path| path.to_string_lossy().to_string()));
    // Overlap the `git diff` start snapshot with archive/thread prep: both are
    // independent blocking I/O and would otherwise add up (about 120ms snapshot
    // + 10-100ms archive reserve) on the `/new` fresh-prompt path.
    let (start_code_changes, thread) = tokio::join!(
        capture_code_change_snapshot(&config.workspace, "start"),
        session_bootstrap::prepare_session_thread(
            config,
            vt_cfg,
            resume,
            archive_metadata,
            crate::main_helpers::runtime_archive_session_id(),
            session_archive::history_persistence_enabled(),
        )
    );
    let session_bootstrap::SessionThreadBootstrap { thread_id, bootstrap, mut session_archive } = thread?;
    let resumed_route_switch = ResumedRouteSwitch::detect(resume, config, &mut session_archive);
    let thread_handle =
        vtcode_core::core::threads::ThreadManager::new().start_thread_with_identifier(thread_id, bootstrap);
    crate::main_helpers::set_runtime_archive_session_id(Some(thread_handle.thread_id().to_string()));
    if let Some(archive) = session_archive.as_ref()
        && let Err(error) = checkpoint_session_archive_start(archive, &thread_handle).await
    {
        tracing::warn!("Failed to checkpoint session archive at startup: {error}");
    }
    Ok(ThreadBootstrapParts {
        start_code_changes,
        thread_handle,
        session_archive,
        resumed_route_switch,
    })
}

/// A session that can paint and take input, before its harness is open.
struct StartingSession {
    started_at: Instant,
    setup_phase: Option<Instant>,
    goal_slot: StopHandleSlot,
    resume: Option<ResumeSession>,
    trigger: SessionStartTrigger,
    thread: ThreadBootstrapParts,
    shell: SessionShell,
    session_state: SessionState,
    settings_sender: mpsc::UnboundedSender<SessionSettingsControl>,
    settings_receiver: mpsc::UnboundedReceiver<SessionSettingsControl>,
}

/// Static-first paint: a typeable shell before ToolRegistry and discovery.
async fn launch_shell(state: &mut SessionLoopState<'_>) -> Result<Option<StartingSession>> {
    let started_at = Instant::now();
    // Goal steering also runs in the regular CLI, where no host stop slot is
    // provided. Keep a session-local publication slot in both modes.
    let goal_slot = state.stop_slot.clone().unwrap_or_else(stop_requests::new_stop_handle_slot);
    let resume = state.resume_state.take();
    let trigger = state.pending_session_start_trigger.take().unwrap_or(match resume {
        Some(_) => SessionStartTrigger::Resume,
        None => SessionStartTrigger::Startup,
    });
    let (config, vt_cfg) = (&*state.config, state.vt_cfg.as_ref());
    let thread = bootstrap_thread(config, vt_cfg, resume.as_ref()).await?;
    let setup_phase = vtcode_commons::startup_trace::phase_started();

    let steering_sender = state.steering_receiver.is_none().then(|| {
        let (sender, receiver) = mpsc::unbounded_channel();
        *state.steering_receiver = Some(receiver);
        if let Some(slot) = state.stop_slot.as_ref() {
            stop_requests::publish_steering_sender(slot, &sender);
        }
        sender
    });
    let (settings_sender, settings_receiver) = mpsc::unbounded_channel();
    let critical_phase = vtcode_commons::startup_trace::phase_started();
    let (mut shell, critical) = {
        let shell = initialize_session_shell(
            config,
            vt_cfg,
            SessionUiLaunchOptions {
                session_archive: None,
                full_auto: state.full_auto,
                skip_confirmations: state.skip_confirmations,
                steering_sender,
                stop_slot: Some(goal_slot.clone()),
                settings_sender: settings_sender.clone(),
                host_session: state.host_session.take(),
            },
        );
        let critical = initialize_session_critical(config, vt_cfg, resume.as_ref());
        tokio::pin!(shell, critical);
        tokio::select! {
            result = &mut critical => (shell.await?, Some(result)),
            shell = &mut shell => {
                let shell = shell?;
                let result =
                    stop_requests::await_initialization(&shell.ctrl_c_state, &shell.ctrl_c_notify, critical).await;
                (shell, result)
            }
        }
    };
    // Host adapters (desktop service) cancel running turns out-of-band: the
    // session event queue is not polled mid-turn, so publish the stop handles
    // as soon as the shell owns them.
    if let Some(slot) = state.stop_slot.as_ref() {
        stop_requests::publish_stop_handles(slot, &shell.ctrl_c_state, &shell.ctrl_c_notify);
    }
    let Some(session_state) = critical else {
        stop_requests::finish_initialization_exit(
            &shell.handle,
            &mut shell.session,
            &shell.ctrl_c_state,
            InitializationExitContext {
                emitter: None,
                session_id: thread.thread_handle.thread_id().as_str(),
                config,
                full_auto: state.full_auto,
                terminal_enabled: shell.terminal_enabled,
                started: started_at,
            },
        )
        .await;
        return Ok(None);
    };
    let session_state = session_state?;
    vtcode_commons::startup_trace::record_phase("session_setup_critical", critical_phase);
    Ok(Some(StartingSession {
        started_at,
        setup_phase,
        goal_slot,
        resume,
        trigger,
        thread,
        shell,
        session_state,
        settings_sender,
        settings_receiver,
    }))
}

/// Build the session, or `None` when the user left before it was ready.
pub(super) async fn run_session_setup(mut state: SessionLoopState<'_>) -> Result<Option<Box<Session<'_>>>> {
    let Some(mut starting) = launch_shell(&mut state).await? else {
        return Ok(None);
    };
    // Persist the active primary agent ("mode") so a future resume restores it
    // instead of falling back to the config default.
    persist_primary_agent(&mut starting.thread.session_archive, &starting.session_state.active_primary_agent);
    let turn_run_id = TurnRunId(starting.thread.thread_handle.thread_id().to_string());
    let emitter = harness::initialize_harness(
        &state.config.workspace,
        state.vt_cfg.as_ref(),
        &state.config.model,
        &turn_run_id,
        state.event_sender.take(),
    )
    .await?;
    let built = build_session(state, starting, turn_run_id, emitter.clone()).await;
    finish_on_error(emitter.as_ref(), built).await
}

async fn build_session<'a>(
    state: SessionLoopState<'a>,
    starting: StartingSession,
    turn_run_id: TurnRunId,
    harness_emitter: Option<HarnessEventEmitter>,
) -> Result<Option<Box<Session<'a>>>> {
    let SessionLoopState {
        config,
        session_skip_confirmations,
        resume_state,
        config_watcher,
        vt_cfg,
        pending_session_start_trigger,
        next_session_primary_agent,
        steering_receiver,
        stop_slot,
        terminal_enabled,
        skip_confirmations,
        full_auto,
        primary_agent_explicitly_configured,
        planning_entry_source,
        host_session: _,
        event_sender: _,
    } = state;
    let StartingSession {
        started_at,
        setup_phase,
        goal_slot,
        resume,
        trigger,
        thread,
        shell,
        mut session_state,
        settings_sender,
        settings_receiver,
    } = starting;
    let resume = resume.as_ref();
    let ui_phase = vtcode_commons::startup_trace::phase_started();
    let session_id = turn_run_id.0.as_str();
    let shell_terminal_enabled = shell.terminal_enabled;
    let Some(mut ui) = initialize_session_ui(
        config,
        vt_cfg.as_ref(),
        session_id,
        &mut session_state,
        trigger,
        resume,
        shell,
        InitializationExitContext {
            emitter: harness_emitter.as_ref(),
            session_id,
            config,
            full_auto,
            terminal_enabled: shell_terminal_enabled,
            started: started_at,
        },
        SessionUiLaunchOptions {
            session_archive: thread.session_archive,
            full_auto,
            skip_confirmations,
            steering_sender: None,
            stop_slot: None,
            settings_sender,
            host_session: None,
        },
    )
    .await?
    else {
        return Ok(None);
    };
    let progress = ui
        .handle
        .resume_progress(vtcode_commons::ui_protocol::ProgressPhase::Initializing);
    vtcode_commons::startup_trace::record_phase("session_setup_ui", ui_phase);
    let initialized = initialization::complete_session_initialization(
        &mut session_state,
        &mut ui,
        initialization::SessionInitializationContext {
            config,
            vt_cfg: vt_cfg.as_ref(),
            full_auto,
            primary_agent_explicitly_configured,
            resume_ref: resume,
            session_id,
            session_primary_agent_override: next_session_primary_agent.take().as_deref(),
            session_trigger: trigger,
            harness_emitter: harness_emitter.as_ref(),
            terminal_enabled: shell_terminal_enabled,
            session_started_at: started_at,
        },
    )
    .await?;
    if initialized.is_break() {
        return Ok(None);
    }
    drop(progress);
    vtcode_commons::startup_trace::record_phase("session_setup", setup_phase);
    if matches!(trigger, SessionStartTrigger::NewSession) {
        tracing::info!(
            bootstrap_elapsed_ms = started_at.elapsed().as_millis() as u64,
            "new session bootstrap completed"
        );
    }

    // Load archived prompts from recent sessions into the history picker. Runs
    // in the background so the TUI starts immediately.
    {
        let (handle, workspace) = (ui.handle.clone(), config.workspace.clone());
        tokio::spawn(async move { load_archived_prompts_for_history(&handle, &workspace).await });
    }
    // OSC 7577: advertise this session's resume command (re-sent on every /new,
    // fork, or resume switch since each iteration owns a new archive).
    crate::agent::runloop::unified::program_resume::advertise_program_resume(
        &ui.handle,
        ui.session_archive.as_ref(),
        &config.workspace,
    );
    if resume.is_some()
        && let Some(emitter) = harness_emitter.as_ref()
    {
        for diagnostic in emitter.diagnostics().await? {
            ui.renderer.restore_diagnostic(&diagnostic)?;
        }
    }
    // `complete_session_registry` already ran after first paint; the
    // interaction loop requires the concrete registry.
    let Some(mut tool_registry) = session_state.tool_registry.take() else {
        anyhow::bail!("tool registry was not completed before interaction");
    };
    // `initialize_session_ui` may move the archive through setup. Persist again
    // after extracting the live state so every subsequent switch is anchored to
    // the same archive metadata instance.
    persist_primary_agent(&mut ui.session_archive, &session_state.active_primary_agent);

    let effective_model = crate::agent::runloop::unified::turn::turn_processing::resolve_effective_request_model(
        &config.model,
        session_state.active_primary_agent.active(),
    );
    let max_context_tokens = vtcode_core::compaction::effective_context_budget(
        vt_cfg.as_ref(),
        session_state.provider_client.as_ref(),
        &effective_model,
    );
    let mut runtime = AgentRuntime::new(
        AgentSessionState::new(config.max_conversation_turns, max_context_tokens),
        None,
        steering_receiver.take(),
    );
    runtime.state.messages = session_state.conversation_history.into();
    tool_registry.begin_tracker_request(
        crate::agent::runloop::unified::turn::context::tracker_continuation_adoption_allowed(&runtime.state.messages),
    );
    tool_registry.restore_completion_verification_from_history(&runtime.state.messages);
    resume::restore_session_follow_ups(
        &mut runtime,
        &tool_registry,
        resume::FollowUpRestoreContext {
            workspace_root: &config.workspace,
            vt_cfg: vt_cfg.as_ref(),
            resumed: resume.is_some(),
            ctrl_c_state: &ui.ctrl_c_state,
            renderer: &mut ui.renderer,
        },
    )
    .await?;

    let cancel_token = CancellationToken::new();
    let signal_handler = spawn_signal_handler(
        ui.ctrl_c_state.clone(),
        ui.ctrl_c_notify.clone(),
        session_state.async_mcp_manager.clone(),
        cancel_token.clone(),
        terminal_enabled,
    );
    let mut session_stats = SessionStats::default();
    session_stats.circuit_breaker = session_state.execution.circuit_breaker.clone();
    session_stats.tool_health_tracker = session_state.execution.tool_health_tracker.clone();
    session_stats.resumed_route_switch = thread
        .resumed_route_switch
        .map(|switch| switch.with_saved_messages(runtime.state.messages.len()));
    if let Some(metadata) = thread.thread_handle.snapshot().metadata.as_ref() {
        session_stats.set_prompt_cache_lineage_id(metadata.prompt_cache_lineage_id.clone());
        session_stats.set_prompt_cache_profile(
            metadata
                .budget_limit_continuation()
                .map(|_| vtcode_core::llm::provider::PromptCacheProfile::BudgetContinuation),
        );
    }
    // Terminal sessions need it too: a quit confirmed mid-turn lists live work.
    stop_requests::publish_exec_registry(&goal_slot, &tool_registry);
    let goal_tracker = prepare_goal_runtime(
        vtcode_memory::session_directory(&config.workspace, session_id),
        &mut session_stats,
        &mut tool_registry,
        harness_emitter.clone(),
        Some(&goal_slot),
        goal_cross_turn_turns(vt_cfg.as_ref()),
        stop_slot.is_none().then(|| ui.handle.clone()),
    )
    .await?;
    let exec_sessions = tool_registry.exec_session_manager();
    let (webmcp_prompt_sender, webmcp_prompt_receiver) = crate::agent::runloop::unified::webmcp::prompt_channel();

    let mut task_guards = vec![
        signal_handler,
        ui.live_action_task_guard,
        ui.settings_task_guard,
        ui.editor_open_coordinator_task_guard,
        ui.file_palette_task_guard,
    ];
    task_guards.extend(ui.startup_update_task_guard);
    task_guards.extend(ui.background_subprocess_task_guard);

    let mut session = Box::new(Session {
        _task_guards: task_guards,
        _cancel_guard: cancel_token.drop_guard(),
        turn_id: turn_run_id.0.clone(),
        cross_turn_tracker: CrossTurnTracker::new(),
        approved_plan_execution_turn: false,
        pending_approved_plan_execution_input: false,
        pending_goal_continuation: None,
        last_approved_plan_summary_status: None,
        last_turn_result: None,
        last_turn_response_was_fallback: false,
        last_turn_diagnostics: None,
        resumed_config: None,
        next_checkpoint_turn: ui.next_checkpoint_turn,
        session_end_reason: ui.session_end_reason,
        queue: Default::default(),
        input_status_state: InputStatusState::default(),
        model_picker_state: None,
        palette_state: None,
        dismissed_memory_cleanup_fingerprint: None,
        ctrl_c_notice_displayed: false,
        inline_prompt_cost_notice_shown: false,
        default_placeholder: ui.default_placeholder,
        follow_up_placeholder: ui.follow_up_placeholder,
        background_completion_receiver: tool_registry
            .subagent_controller()
            .map(|controller| controller.subscribe_parent_background_completions()),
        exec_completion_receiver: Some(exec_sessions.subscribe_completion()),
        exec_completion_notify: Some(exec_sessions.completion_notify()),
        pending_background_completions: PendingBackgroundCompletions::default(),
        pending_matrix_note: None,
        pending_monitor_note: None,
        displayed_matrix_revision: None,
        webmcp_prompt_sender,
        webmcp_prompt_receiver: Some(webmcp_prompt_receiver),
        webmcp_bridge: None,
        startup_update_notice_rx: ui.startup_update_notice_rx,
        startup_update_requested_restart: false,
        editor_open_dispatcher: ui.editor_open_dispatcher,
        settings_receiver,
        plan_session: PlanningWorkflowSessionState::default(),
        goal_tracker,
        linked_directories: Vec::new(),
        agent_touched_paths: BTreeSet::new(),
        session_stats,
        execution: session_state.execution,
        runtime,
        error_recovery: session_state.metadata.error_recovery,
        traj: session_state.metadata.trajectory,
        active_primary_agent: session_state.active_primary_agent,
        loaded_skills: session_state.loaded_skills,
        mcp_panel_state: session_state.mcp_panel_state,
        mcp_catalog_initialized: tool_registry.mcp_client().is_some(),
        last_known_mcp_tools: Vec::new(),
        pending_mcp_refresh: false,
        last_mcp_refresh: Instant::now(),
        async_mcp_manager: session_state.async_mcp_manager,
        tool_catalog: session_state.tool_catalog,
        tools: session_state.tools,
        tool_registry,
        provider_client: session_state.provider_client,
        session_bootstrap: session_state.session_bootstrap,
        context_manager: ui.context_manager,
        lifecycle_hooks: ui.lifecycle_hooks,
        session_archive: ui.session_archive,
        checkpoint_manager: ui.checkpoint_manager,
        input_activity_counter: ui.input_activity_counter,
        settings_snapshot: ui.settings_snapshot,
        ctrl_c_notify: ui.ctrl_c_notify,
        ctrl_c_state: ui.ctrl_c_state,
        header_context: ui.header_context,
        handle: ui.handle,
        session: ui.session,
        renderer: ui.renderer,
        harness_emitter,
        turn_run_id,
        harness_config: vt_cfg.as_ref().map(|cfg| cfg.agent.harness.clone()).unwrap_or_default(),
        thread_handle: thread.thread_handle,
        start_code_changes: thread.start_code_changes,
        active_thread_label: resume.map_or("main", |request| request.thread_label()).to_owned(),
        session_started_at: started_at,
        full_auto,
        terminal_enabled,
        next_session_primary_agent,
        pending_session_start_trigger,
        vt_cfg,
        config_watcher,
        resume_state,
        session_skip_confirmations,
        config,
    });
    let s = &mut *session;

    let entry_source = enter_startup_planning(s, planning_entry_source, resume.is_some()).await?;
    restore_planning_on_resume(PlanningResumeContext {
        resuming: resume.is_some(),
        entry_source,
        tool_registry: &s.tool_registry,
        plan_session: &mut s.plan_session,
        runtime: &mut s.runtime,
        harness_emitter: s.harness_emitter.as_ref(),
        thread_id: &s.turn_run_id.0,
        provider_name: s.provider_client.name(),
        model: &s.config.model,
        renderer: &mut s.renderer,
    })
    .await?;
    watch_matrix_interrupts(s).await?;

    if let Some(notice) = ui.startup_update_cached_notice.as_ref() {
        display_update_notice(&s.handle, &mut s.header_context, notice);
        let outcome = run_inline_update_prompt(
            &mut s.renderer,
            &s.handle,
            &mut s.session,
            &s.ctrl_c_state,
            &s.ctrl_c_notify,
            &s.config.workspace,
            notice,
        )
        .await?;
        if matches!(outcome, InlineUpdateOutcome::RestartRequested) {
            s.startup_update_requested_restart = true;
            s.session_end_reason = SessionEndReason::Completed;
        }
    }
    // Show release notes on the first launch after an update. Only a real
    // terminal renders the transcript banner: a host session (desktop app)
    // discards terminal output and shows its own inline release-notes banner,
    // so printing here would mark the release seen without anyone seeing it.
    // The bootstrap snapshot is re-resolved live: the preflight fetch often
    // lands between hydration and this display point (first launch after an
    // external update), and serving it now beats deferring to a second launch.
    if terminal_enabled
        && !s.startup_update_requested_restart
        && let Some((version, highlights)) =
            crate::updater::resolve_release_notes_for_display(s.session_bootstrap.release_highlights.clone())
    {
        crate::updater::display_release_notes(&s.handle, &version, &highlights);
        crate::updater::record_current_version_seen();
    }
    if let Some(slot) = stop_slot.as_ref() {
        // The exec-session handle lets a host escalation kill owned processes
        // directly when the runloop is wedged; sessions cannot predate the
        // registry, so publishing at the ready-mark covers every turn. The
        // registry clone shares session and verification state, so host-side
        // direct kills retire the same bookkeeping as the runloop's own
        // teardown instead of stranding it.
        stop_requests::publish_exec_sessions(slot, &exec_sessions);
        stop_requests::mark_host_turns_ready(slot);
    } else if let Some(emitter) = s.harness_emitter.as_ref() {
        // Interactive CLI only: host sessions (desktop) already render the
        // tracker in their Tasks panel from the same `TrackerUpdated` event.
        emitter.attach_task_tracker_handle(s.handle.clone())?;
    }
    refresh_tool_snapshot(
        &s.tool_registry,
        &s.tools,
        &s.tool_catalog,
        s.config,
        s.vt_cfg.as_ref(),
        s.vt_cfg
            .as_ref()
            .map(|cfg| cfg.agent.tool_documentation_mode)
            .unwrap_or_default(),
        &active_deferred_tool_policy(s.config, s.vt_cfg.as_ref(), s.provider_client.as_ref()),
    )
    .await;
    Ok(Some(session))
}

/// How a session that is starting treats the planning workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupPlanning {
    Enter(PlanningEntrySource),
    Ask,
    Stay,
}

/// CLI-flag entry is automatic; config-default entry asks first on fresh
/// sessions. A session that starts on the plan agent, whether it was picked,
/// configured, or resumed, plans like one that switches to it: without the
/// workflow its plan could be neither saved nor approved.
fn startup_planning(source: PlanningEntrySource, resuming: bool, plan_agent_active: bool) -> StartupPlanning {
    if source.should_auto_enter() {
        StartupPlanning::Enter(source)
    } else if source.requires_startup_prompt() && !resuming {
        StartupPlanning::Ask
    } else if plan_agent_active {
        StartupPlanning::Enter(PlanningEntrySource::AgentSelection)
    } else {
        StartupPlanning::Stay
    }
}

/// Enter planning when the session starts in it. Returns why it did.
async fn enter_startup_planning(
    s: &mut Session<'_>,
    source: PlanningEntrySource,
    resuming: bool,
) -> Result<Option<PlanningEntrySource>> {
    let agent = s.active_primary_agent.active();
    let plan_agent_active = agent.identity.name.eq_ignore_ascii_case(PLAN_PRIMARY_AGENT_NAME);
    let previous_agent = agent.name().to_string();
    let source = match startup_planning(source, resuming, plan_agent_active) {
        StartupPlanning::Enter(source) => source,
        StartupPlanning::Ask
            if prompt_startup_planning_workflow(&s.handle, &mut s.session, &s.ctrl_c_state, &s.ctrl_c_notify)
                .await? =>
        {
            source
        }
        StartupPlanning::Ask | StartupPlanning::Stay => return Ok(None),
    };
    transition_to_planning_workflow(
        &s.tool_registry,
        &mut s.session_stats,
        &mut s.plan_session,
        &s.handle,
        source,
        Some(previous_agent),
        s.vt_cfg.as_ref().map(|cfg| cfg.default_primary_agent.clone()),
        true,
        true,
    )
    .await;
    apply_startup_plan_agent_selection(
        &mut s.active_primary_agent,
        &s.tool_registry,
        s.config,
        &s.handle,
        &mut s.header_context,
    )
    .await;
    // Picking the plan agent shows no hint, here or in the agent picker. No
    // researching indicator either: startup entry has no request yet.
    if source != PlanningEntrySource::AgentSelection {
        render_planning_workflow_next_step_hint(&mut s.renderer)?;
    }
    Ok(Some(source))
}

/// Cancel the subagent matrix when the user interrupts, until the session ends.
async fn watch_matrix_interrupts(s: &mut Session<'_>) -> Result<()> {
    let Some(controller) = s.tool_registry.subagent_controller() else {
        return Ok(());
    };
    if let Some(persistence) = s.harness_emitter.as_ref().and_then(|emitter| emitter.matrix_persistence()) {
        controller.set_matrix_persistence(persistence).await?;
    }
    let ctrl_c_state = s.ctrl_c_state.clone();
    s._task_guards.push(TaskGuard::with_label(
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;
                if (ctrl_c_state.is_cancel_requested() || ctrl_c_state.is_exit_requested())
                    && let Err(error) = controller.cancel_matrix().await
                {
                    tracing::warn!(%error, "matrix interruption persistence failed");
                }
            }
        }),
        "matrix-interrupt",
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_on_the_plan_agent_starts_in_the_planning_workflow() {
        use PlanningEntrySource::{AgentSelection, CliFlag, ConfigDefault, None as Unset};
        for (source, resuming, plan_agent, expected) in [
            // The desktop picks the agent before the session exists.
            (AgentSelection, false, true, StartupPlanning::Enter(AgentSelection)),
            // `default_primary_agent = "plan"`, and a resumed plan session.
            (Unset, false, true, StartupPlanning::Enter(AgentSelection)),
            (Unset, true, true, StartupPlanning::Enter(AgentSelection)),
            (Unset, false, false, StartupPlanning::Stay),
            (Unset, true, false, StartupPlanning::Stay),
            // The mode was picked, but a resumed session kept its own agent.
            (AgentSelection, true, false, StartupPlanning::Stay),
            (CliFlag, false, false, StartupPlanning::Enter(CliFlag)),
            (CliFlag, true, true, StartupPlanning::Enter(CliFlag)),
            (ConfigDefault, false, true, StartupPlanning::Ask),
            (ConfigDefault, true, false, StartupPlanning::Stay),
        ] {
            assert_eq!(startup_planning(source, resuming, plan_agent), expected, "{source:?} {resuming} {plan_agent}");
        }
    }
}
