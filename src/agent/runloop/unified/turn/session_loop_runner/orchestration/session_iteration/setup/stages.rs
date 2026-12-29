//! Stages of `run_session_setup`, extracted from the setup orchestrator.
//! The orchestrator in `setup.rs` keeps the phase order and the final
//! `Setup` assembly (field order encodes guard drop order).

use super::*;
use crate::agent::runloop::unified::model_switch_compaction::ResumedRouteSwitch;
use crate::agent::runloop::unified::planning_workflow_state::PLAN_PRIMARY_AGENT_NAME;
use crate::agent::runloop::unified::session_setup::{SessionShell, SessionUISetup};

/// Products of the thread-bootstrap stage.
pub(super) struct ThreadBootstrapParts {
    pub(super) start_code_changes: Option<HashMap<PathBuf, FileStat>>,
    pub(super) thread_handle: ThreadRuntimeHandle,
    pub(super) session_archive: Option<SessionArchive>,
    pub(super) resumed_route_switch: Option<ResumedRouteSwitch>,
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins config, resume, and thread bootstrap inputs"
)]
pub(super) async fn bootstrap_thread(
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    resume_ref: Option<&ResumeSession>,
) -> Result<ThreadBootstrapParts> {
    let archive_metadata = vtcode_core::core::threads::build_thread_archive_metadata(
        &config.workspace,
        &config.model,
        &config.provider,
        &config.theme,
        config.reasoning_effort.as_str(),
    )
    .with_debug_log_path(crate::main_helpers::runtime_debug_log_path().map(|path| path.to_string_lossy().to_string()));
    let reserved_archive_id = crate::main_helpers::runtime_archive_session_id();
    let history_enabled = session_archive::history_persistence_enabled();
    // Overlap the `git diff` start snapshot with archive/thread prep:
    // both are independent blocking I/O and previously summed
    // (≈120ms snapshot + 10-100ms archive reserve) on the `/new`
    // fresh-prompt path.
    let (start_code_changes, thread_bootstrap) = tokio::join!(
        capture_code_change_snapshot(&config.workspace, "start"),
        session_bootstrap::prepare_session_thread(
            config,
            vt_cfg,
            resume_ref,
            archive_metadata,
            reserved_archive_id,
            history_enabled,
        )
    );
    let session_bootstrap::SessionThreadBootstrap { thread_id, bootstrap, mut session_archive } = thread_bootstrap?;
    let resumed_route_switch = ResumedRouteSwitch::detect(resume_ref, config, &mut session_archive);
    let thread_handle =
        vtcode_core::core::threads::ThreadManager::new().start_thread_with_identifier(thread_id, bootstrap);
    crate::main_helpers::set_runtime_archive_session_id(Some(thread_handle.thread_id().to_string()));
    if let Some(archive) = session_archive.as_ref()
        && let Err(err) = checkpoint_session_archive_start(archive, &thread_handle).await
    {
        tracing::warn!("Failed to checkpoint session archive at startup: {}", err);
    }
    Ok(ThreadBootstrapParts {
        start_code_changes,
        thread_handle,
        session_archive,
        resumed_route_switch,
    })
}

/// Products of the shell+critical stage.
pub(super) struct ShellParts {
    pub(super) shell: SessionShell,
    pub(super) session_state: SessionState,
    pub(super) settings_sender: mpsc::UnboundedSender<SessionSettingsControl>,
    pub(super) settings_receiver: mpsc::UnboundedReceiver<SessionSettingsControl>,
}

/// How the shell+critical stage ends.
pub(super) enum ShellFlow {
    Break,
    Proceed(Box<ShellParts>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins shell launch, critical init, and stop-handle inputs"
)]
pub(super) async fn launch_shell_and_critical(
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    full_auto: bool,
    skip_confirmations: bool,
    primary_agent_explicitly_configured: bool,
    resume_ref: Option<&ResumeSession>,
    thread_id: &str,
    session_primary_agent_override: Option<&str>,
    steering_receiver: &mut Option<mpsc::UnboundedReceiver<SteeringMessage>>,
    stop_slot: &Option<crate::agent::runloop::unified::stop_requests::StopHandleSlot>,
    goal_slot: &crate::agent::runloop::unified::stop_requests::StopHandleSlot,
    host_session: &mut Option<InlineSession>,
    session_started_at: Instant,
) -> Result<ShellFlow> {
    // Static-first paint: typeable shell before ToolRegistry/discovery.
    let steering_sender_for_shell = if steering_receiver.is_none() {
        let (sender, receiver) = mpsc::unbounded_channel();
        *steering_receiver = Some(receiver);
        if let Some(slot) = stop_slot.as_ref() {
            crate::agent::runloop::unified::stop_requests::publish_steering_sender(slot, &sender);
        }
        Some(sender)
    } else {
        None
    };
    let (settings_sender, shell_settings_receiver) = mpsc::unbounded_channel();
    let session_critical_phase = vtcode_commons::startup_trace::phase_started();
    let (mut shell, critical_result) = {
        let shell_future = crate::agent::runloop::unified::session_setup::initialize_session_shell(
            config,
            vt_cfg,
            crate::agent::runloop::unified::session_setup::SessionUiLaunchOptions {
                session_archive: None,
                full_auto,
                skip_confirmations,
                steering_sender: steering_sender_for_shell,
                stop_slot: Some(goal_slot.clone()),
                settings_sender: settings_sender.clone(),
                host_session: host_session.take(),
            },
        );
        let critical = initialize_session_critical(
            config,
            vt_cfg,
            full_auto,
            primary_agent_explicitly_configured,
            resume_ref,
            thread_id,
            session_primary_agent_override,
        );
        tokio::pin!(shell_future, critical);
        let (shell, ready) = tokio::select! {
            result = &mut critical => (shell_future.await?, Some(result)),
            result = &mut shell_future => (result?, None),
        };
        let result = match ready {
            Some(result) => Some(result),
            None => {
                crate::agent::runloop::unified::stop_requests::await_initialization(
                    &shell.ctrl_c_state,
                    &shell.ctrl_c_notify,
                    critical,
                )
                .await
            }
        };
        (shell, result)
    };
    // Host adapters (desktop service) cancel running turns out-of-band: the
    // session event queue is not polled mid-turn, so publish the stop handles
    // as soon as the shell owns them.
    if let Some(slot) = stop_slot.as_ref() {
        crate::agent::runloop::unified::stop_requests::publish_stop_handles(
            slot,
            &shell.ctrl_c_state,
            &shell.ctrl_c_notify,
        );
    }
    let Some(critical_result) = critical_result else {
        crate::agent::runloop::unified::stop_requests::finish_initialization_exit(
            &shell.handle,
            &mut shell.session,
            &shell.ctrl_c_state,
            crate::agent::runloop::unified::stop_requests::InitializationExitContext {
                emitter: None,
                session_id: thread_id,
                config,
                full_auto,
                terminal_enabled: shell.terminal_enabled,
                started: session_started_at,
            },
        )
        .await;
        return Ok(ShellFlow::Break);
    };
    let session_state = critical_result?;
    vtcode_commons::startup_trace::record_phase("session_setup_critical", session_critical_phase);
    Ok(ShellFlow::Proceed(Box::new(ShellParts {
        shell,
        session_state,
        settings_sender,
        settings_receiver: shell_settings_receiver,
    })))
}

/// Products of the UI+registry stage.
pub(super) struct UiParts {
    pub(super) ui_setup: SessionUISetup,
    pub(super) harness_config: AgentHarnessConfig,
    pub(super) turn_run_id: TurnRunId,
    pub(super) harness_emitter: Option<HarnessEventEmitter>,
}

/// How the UI+registry stage ends.
pub(super) enum UiFlow {
    Break,
    Proceed(Box<UiParts>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins UI launch, registry completion, and harness inputs"
)]
pub(super) async fn initialize_ui_and_registry(
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    full_auto: bool,
    skip_confirmations: bool,
    primary_agent_explicitly_configured: bool,
    thread_handle: &ThreadRuntimeHandle,
    session_trigger: SessionStartTrigger,
    resume_ref: Option<&ResumeSession>,
    mut session_archive: Option<SessionArchive>,
    session_state: &mut SessionState,
    shell: SessionShell,
    session_primary_agent_override: Option<&str>,
    session_started_at: Instant,
    session_setup_phase: Option<Instant>,
    settings_sender: &mpsc::UnboundedSender<SessionSettingsControl>,
    event_sender: Option<vtcode_desktop_protocol::LiveEventSender>,
) -> Result<UiFlow> {
    // Persist the active primary agent ("mode") so a future resume restores
    // it instead of falling back to the config default.
    persist_primary_agent(&mut session_archive, &session_state.active_primary_agent);
    let harness_config = vt_cfg.map(|cfg| cfg.agent.harness.clone()).unwrap_or_default();
    let turn_run_id = TurnRunId(thread_handle.thread_id().to_string());
    let terminal_enabled = shell.terminal_enabled;
    let harness_emitter =
        harness::initialize_harness(&config.workspace, vt_cfg, &config.model, &turn_run_id, event_sender).await?;

    // Once canonical persistence is open, every fallible operation below goes
    // through `finalize_harness_on_err` so early error exits still emit the
    // terminal events and drain the canonical sink.
    let session_ui_phase = vtcode_commons::startup_trace::phase_started();
    let ui_setup = initialize_session_ui(
        config,
        vt_cfg,
        thread_handle.thread_id().as_str(),
        session_state,
        session_trigger,
        resume_ref,
        shell,
        crate::agent::runloop::unified::stop_requests::InitializationExitContext {
            emitter: harness_emitter.as_ref(),
            session_id: thread_handle.thread_id().as_str(),
            config,
            full_auto,
            terminal_enabled,
            started: session_started_at,
        },
        crate::agent::runloop::unified::session_setup::SessionUiLaunchOptions {
            session_archive,
            full_auto,
            skip_confirmations,
            steering_sender: None,
            stop_slot: None,
            settings_sender: settings_sender.clone(),
            host_session: None,
        },
    )
    .await;
    let Some(mut ui_setup) = finalize_harness_on_err(harness_emitter.as_ref(), ui_setup).await? else {
        return Ok(UiFlow::Break);
    };
    let initialization_progress = ui_setup
        .handle
        .resume_progress(vtcode_commons::ui_protocol::ProgressPhase::Initializing);
    vtcode_commons::startup_trace::record_phase("session_setup_ui", session_ui_phase);

    if let ControlFlow::Break(()) = finalize_harness_on_err(
        harness_emitter.as_ref(),
        initialization::complete_session_initialization(
            session_state,
            &mut ui_setup,
            initialization::SessionInitializationContext {
                config,
                vt_cfg,
                full_auto,
                primary_agent_explicitly_configured,
                resume_ref,
                session_id: thread_handle.thread_id().as_str(),
                session_primary_agent_override,
                session_trigger,
                harness_emitter: harness_emitter.as_ref(),
                terminal_enabled,
                session_started_at,
            },
        )
        .await,
    )
    .await?
    {
        return Ok(UiFlow::Break);
    }

    drop(initialization_progress);
    vtcode_commons::startup_trace::record_phase("session_setup", session_setup_phase);
    if matches!(session_trigger, SessionStartTrigger::NewSession) {
        tracing::info!(
            bootstrap_elapsed_ms = session_started_at.elapsed().as_millis() as u64,
            "new session bootstrap completed"
        );
    }
    Ok(UiFlow::Proceed(Box::new(UiParts {
        ui_setup,
        harness_config,
        turn_run_id,
        harness_emitter,
    })))
}

/// Products of the runtime-construction stage.
pub(super) struct RuntimeParts {
    pub(super) renderer: AnsiRenderer,
    pub(super) session: InlineSession,
    pub(super) handle: InlineHandle,
    pub(super) header_context: InlineHeaderContext,
    pub(super) ctrl_c_state: Arc<CtrlCState>,
    pub(super) ctrl_c_notify: Arc<Notify>,
    pub(super) settings_snapshot: SharedSettingsSnapshot,
    pub(super) input_activity_counter: Arc<AtomicU64>,
    pub(super) checkpoint_manager: Option<SnapshotManager>,
    pub(super) session_archive: Option<SessionArchive>,
    pub(super) lifecycle_hooks: Option<LifecycleHookEngine>,
    pub(super) context_manager: ContextManager,
    pub(super) default_placeholder: Option<String>,
    pub(super) follow_up_placeholder: Option<String>,
    pub(super) next_checkpoint_turn: usize,
    pub(super) session_end_reason: SessionEndReason,
    pub(super) _file_palette_task_guard: TaskGuard,
    pub(super) _background_subprocess_task_guard: Option<TaskGuard>,
    pub(super) _startup_update_task_guard: Option<TaskGuard>,
    pub(super) _editor_open_coordinator_task_guard: TaskGuard,
    pub(super) _settings_task_guard: TaskGuard,
    pub(super) _live_action_task_guard: TaskGuard,
    pub(super) editor_open_dispatcher: Arc<EditorOpenDispatcher>,
    pub(super) startup_update_notice_rx: Option<mpsc::UnboundedReceiver<StartupUpdateNotice>>,
    pub(super) startup_update_cached_notice: Option<StartupUpdateNotice>,
    pub(super) session_bootstrap: SessionBootstrap,
    pub(super) provider_client: Box<dyn LLMProvider>,
    pub(super) tool_registry: ToolRegistry,
    pub(super) tools: Arc<RwLock<Vec<ToolDefinition>>>,
    pub(super) tool_catalog: Arc<ToolCatalogState>,
    pub(super) async_mcp_manager: Option<Arc<AsyncMcpManager>>,
    pub(super) mcp_panel_state: McpPanelState,
    pub(super) loaded_skills: Arc<RwLock<HashMap<String, Skill>>>,
    pub(super) active_primary_agent: ActivePrimaryAgentState,
    pub(super) decision_ledger: Arc<RwLock<DecisionTracker>>,
    pub(super) traj: TrajectoryLogger,
    pub(super) telemetry: Arc<TelemetryManager>,
    pub(super) error_recovery: Arc<RwLock<ErrorRecoveryState>>,
    pub(super) runtime: AgentRuntime,
    pub(super) tool_result_cache: Arc<RwLock<ToolResultCache>>,
    pub(super) tool_permission_cache: Arc<RwLock<ToolPermissionCache>>,
    pub(super) permissions_state: Arc<RwLock<PermissionsConfig>>,
    pub(super) approval_recorder: Arc<ApprovalRecorder>,
    pub(super) safety_validator: Arc<ToolCallSafetyValidator>,
    pub(super) circuit_breaker: Arc<CircuitBreaker>,
    pub(super) tool_health_tracker: Arc<ToolHealthTracker>,
    pub(super) rate_limiter: Arc<AdaptiveRateLimiter>,
    pub(super) autonomous_executor: Arc<AutonomousExecutor>,
    pub(super) cancel_token: CancellationToken,
    pub(super) _cancel_guard: CancelGuard,
    pub(super) _signal_handler: TaskGuard,
    pub(super) session_stats: SessionStats,
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins UI setup, session state, and runtime construction inputs"
)]
pub(super) async fn build_runtime_parts(
    ui_setup: SessionUISetup,
    session_state: SessionState,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    resume_ref: Option<&ResumeSession>,
    harness_emitter: &Option<HarnessEventEmitter>,
    thread_handle: &ThreadRuntimeHandle,
    steering_receiver: &mut Option<mpsc::UnboundedReceiver<SteeringMessage>>,
    terminal_enabled: bool,
) -> Result<RuntimeParts> {
    let mut renderer = ui_setup.renderer;
    let session = ui_setup.session;
    let handle = ui_setup.handle;

    // Load archived prompts from recent sessions into the history picker.
    // Runs in the background so the TUI starts immediately.
    {
        let handle = handle.clone();
        let workspace = config.workspace.clone();
        tokio::spawn(async move {
            load_archived_prompts_for_history(&handle, &workspace).await;
        });
    }

    let header_context = ui_setup.header_context;
    let ctrl_c_state = ui_setup.ctrl_c_state;
    let ctrl_c_notify = ui_setup.ctrl_c_notify;
    let settings_snapshot = ui_setup.settings_snapshot;
    let input_activity_counter = ui_setup.input_activity_counter;
    let checkpoint_manager = ui_setup.checkpoint_manager;
    let mut session_archive = ui_setup.session_archive;
    // OSC 7577: advertise this session's resume command (re-sent on every
    // /new, fork, or resume switch since each iteration owns a new archive).
    crate::agent::runloop::unified::program_resume::advertise_program_resume(
        &handle,
        session_archive.as_ref(),
        &config.workspace,
    );
    let lifecycle_hooks = ui_setup.lifecycle_hooks;
    let context_manager = ui_setup.context_manager;
    let default_placeholder = ui_setup.default_placeholder;
    let follow_up_placeholder = ui_setup.follow_up_placeholder;
    let next_checkpoint_turn = ui_setup.next_checkpoint_turn;
    if resume_ref.is_some()
        && let Some(emitter) = harness_emitter.as_ref()
    {
        let diagnostics = finalize_harness_on_err(harness_emitter.as_ref(), emitter.diagnostics().await).await?;
        for diagnostic in diagnostics {
            finalize_harness_on_err(harness_emitter.as_ref(), renderer.restore_diagnostic(&diagnostic)).await?;
        }
    }
    let session_end_reason = ui_setup.session_end_reason;
    let _file_palette_task_guard = ui_setup.file_palette_task_guard;
    let _background_subprocess_task_guard = ui_setup.background_subprocess_task_guard;
    let _startup_update_task_guard = ui_setup.startup_update_task_guard;
    let _editor_open_coordinator_task_guard = ui_setup.editor_open_coordinator_task_guard;
    let _settings_task_guard = ui_setup.settings_task_guard;
    let _live_action_task_guard = ui_setup.live_action_task_guard;
    let editor_open_dispatcher = ui_setup.editor_open_dispatcher;
    let startup_update_cached_notice = ui_setup.startup_update_cached_notice;
    let startup_update_notice_rx = ui_setup.startup_update_notice_rx;
    let SessionState {
        session_bootstrap,
        provider_client,
        tool_registry: tool_registry_opt,
        tools,
        tool_catalog,
        conversation_history,
        execution,
        metadata,
        async_mcp_manager,
        mcp_panel_state,
        loaded_skills,
        active_primary_agent,
        ..
    } = session_state;
    // `complete_session_registry` already ran after first paint; the
    // interaction loop requires the concrete registry.
    let Some(tool_registry) = tool_registry_opt else {
        anyhow::bail!("tool registry was not completed before interaction");
    };
    // `initialize_session_ui` may move the archive through setup. Persist
    // again after extracting the live state so every subsequent switch is
    // anchored to the same archive metadata instance.
    persist_primary_agent(&mut session_archive, &active_primary_agent);
    let decision_ledger = metadata.decision_ledger;
    let traj = metadata.trajectory;
    let telemetry = metadata.telemetry;
    let error_recovery = metadata.error_recovery;
    let effective_model = crate::agent::runloop::unified::turn::turn_processing::resolve_effective_request_model(
        &config.model,
        active_primary_agent.active(),
    );
    let max_context_tokens =
        vtcode_core::compaction::effective_context_budget(vt_cfg, provider_client.as_ref(), &effective_model);
    let mut runtime = AgentRuntime::new(
        AgentSessionState::new(SessionId::generate().into_inner(), config.max_conversation_turns, max_context_tokens),
        None,
        steering_receiver.take(),
    );
    runtime.state.messages = conversation_history.into();
    tool_registry.begin_tracker_request(
        crate::agent::runloop::unified::turn::context::tracker_continuation_adoption_allowed(&runtime.state.messages),
    );
    tool_registry.restore_completion_verification_from_history(&runtime.state.messages);
    finalize_harness_on_err(
        harness_emitter.as_ref(),
        resume::restore_session_follow_ups(
            &mut runtime,
            &tool_registry,
            resume::FollowUpRestoreContext {
                workspace_root: config.workspace.as_path(),
                vt_cfg,
                resumed: resume_ref.is_some(),
                ctrl_c_state: &ctrl_c_state,
                renderer: &mut renderer,
            },
        )
        .await,
    )
    .await?;
    let tool_result_cache = execution.tool_result_cache;
    let tool_permission_cache = execution.tool_permission_cache;
    let permissions_state = execution.permissions_state;
    let approval_recorder = execution.approval_recorder;
    let safety_validator = execution.safety_validator;
    let circuit_breaker = execution.circuit_breaker;
    let tool_health_tracker = execution.tool_health_tracker;
    let rate_limiter = execution.rate_limiter;
    let validation_cache = execution.validation_cache;
    let autonomous_executor = execution.autonomous_executor;
    let cancel_token = CancellationToken::new();
    let _cancel_guard = CancelGuard(cancel_token.clone());
    let _signal_handler = spawn_signal_handler(
        ctrl_c_state.clone(),
        ctrl_c_notify.clone(),
        async_mcp_manager.clone(),
        cancel_token.clone(),
        terminal_enabled,
    );
    let mut session_stats = SessionStats::default();
    session_stats.circuit_breaker = circuit_breaker.clone();
    session_stats.tool_health_tracker = tool_health_tracker.clone();
    session_stats.rate_limiter = rate_limiter.clone();
    session_stats.validation_cache = validation_cache.clone();
    session_stats.set_prompt_cache_lineage_id(
        thread_handle
            .snapshot()
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.prompt_cache_lineage_id.clone()),
    );
    session_stats.set_prompt_cache_profile(
        thread_handle
            .snapshot()
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.budget_limit_continuation())
            .map(|_| vtcode_core::llm::provider::PromptCacheProfile::BudgetContinuation),
    );
    Ok(RuntimeParts {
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
        startup_update_cached_notice,
        session_end_reason,
        _file_palette_task_guard,
        _background_subprocess_task_guard,
        _startup_update_task_guard,
        _editor_open_coordinator_task_guard,
        _settings_task_guard,
        _live_action_task_guard,
        editor_open_dispatcher,
        startup_update_notice_rx,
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
    })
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

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins planning entry state mutated in place"
)]
pub(super) async fn enter_startup_planning(
    session_stats: &mut SessionStats,
    plan_session: &mut PlanningWorkflowSessionState,
    active_primary_agent: &mut ActivePrimaryAgentState,
    header_context: &mut InlineHeaderContext,
    handle: &InlineHandle,
    session: &mut InlineSession,
    renderer: &mut AnsiRenderer,
    tool_registry: &ToolRegistry,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    resume_ref: Option<&ResumeSession>,
    planning_entry_source: PlanningEntrySource,
    harness_emitter: &Option<HarnessEventEmitter>,
) -> Result<Option<PlanningEntrySource>> {
    let plan_agent_active = active_primary_agent
        .active()
        .identity
        .name
        .eq_ignore_ascii_case(PLAN_PRIMARY_AGENT_NAME);
    let entry_source = match startup_planning(planning_entry_source, resume_ref.is_some(), plan_agent_active) {
        StartupPlanning::Enter(source) => Some(source),
        StartupPlanning::Ask => finalize_harness_on_err(
            harness_emitter.as_ref(),
            prompt_startup_planning_workflow(handle, session, ctrl_c_state, ctrl_c_notify).await,
        )
        .await?
        .then_some(planning_entry_source),
        StartupPlanning::Stay => None,
    };
    if let Some(entry_source) = entry_source {
        transition_to_planning_workflow(
            tool_registry,
            session_stats,
            plan_session,
            handle,
            entry_source,
            Some(active_primary_agent.active().name().to_string()),
            vt_cfg.map(|cfg| cfg.default_primary_agent.clone()),
            true,
            true,
        )
        .await;
        let header = header_context;
        apply_startup_plan_agent_selection(active_primary_agent, tool_registry, config, handle, header).await;
        // Picking the plan agent shows no hint, here or in the agent picker.
        if entry_source != PlanningEntrySource::AgentSelection {
            finalize_harness_on_err(harness_emitter.as_ref(), render_planning_workflow_next_step_hint(renderer))
                .await?;
        }
        // No researching indicator here: startup entry has no request yet.
    }
    Ok(entry_source)
}

pub(super) async fn spawn_matrix_interrupt_guard(
    tool_registry: &ToolRegistry,
    harness_emitter: &Option<HarnessEventEmitter>,
    ctrl_c_state: &Arc<CtrlCState>,
) -> Result<Option<TaskGuard>> {
    Ok(if let Some(controller) = tool_registry.subagent_controller() {
        if let Some(persistence) = harness_emitter.as_ref().and_then(|emitter| emitter.matrix_persistence()) {
            finalize_harness_on_err(harness_emitter.as_ref(), controller.set_matrix_persistence(persistence).await)
                .await?;
        }
        let interrupt_state = Arc::clone(ctrl_c_state);
        // Abort the interrupt poller when this scope ends.
        let interrupt_guard = TaskGuard::with_label(
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if interrupt_state.is_cancel_requested() || interrupt_state.is_exit_requested() {
                        if let Err(error) = controller.cancel_matrix().await {
                            tracing::warn!(%error, "matrix interruption persistence failed");
                        }
                    }
                }
            }),
            "matrix-interrupt",
        );
        Some(interrupt_guard)
    } else {
        None
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins startup-update prompt state mutated in place"
)]
pub(super) async fn run_startup_update_prompt(
    startup_update_cached_notice: &Option<StartupUpdateNotice>,
    handle: &InlineHandle,
    header_context: &mut InlineHeaderContext,
    renderer: &mut AnsiRenderer,
    session: &mut InlineSession,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    workspace: &std::path::Path,
    harness_emitter: &Option<HarnessEventEmitter>,
) -> Result<bool> {
    Ok(if let Some(notice) = startup_update_cached_notice.as_ref() {
        display_update_notice(handle, header_context, notice);
        let update_outcome = finalize_harness_on_err(
            harness_emitter.as_ref(),
            run_inline_update_prompt(renderer, handle, session, ctrl_c_state, ctrl_c_notify, workspace, notice).await,
        )
        .await?;
        matches!(update_outcome, InlineUpdateOutcome::RestartRequested)
    } else {
        false
    })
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
