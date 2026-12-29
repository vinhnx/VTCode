//! Stages of `initialize_session_ui`, extracted from the UI bootstrap
//! orchestrator in `ui.rs`. The old `ui_wait!` macro (which returned from
//! the enclosing fn) is now [`UiWaiter::wait`] returning `Option` values.

use super::*;

use std::future::Future;

use vtcode_ui::tui::app::InlineHeaderContext;

/// Stop-aware waiter replacing the old `ui_wait!` macro: on stop it runs
/// the initialization-exit path and reports `None` to the caller.
pub(super) struct UiWaiter<'a> {
    pub(super) ctrl_c_state: &'a Arc<crate::agent::runloop::unified::state::CtrlCState>,
    pub(super) ctrl_c_notify: &'a Arc<tokio::sync::Notify>,
    pub(super) handle: &'a InlineHandle,
    pub(super) exit_context: crate::agent::runloop::unified::stop_requests::InitializationExitContext<'a>,
}

impl<'a> UiWaiter<'a> {
    pub(super) fn new(
        ctrl_c_state: &'a Arc<crate::agent::runloop::unified::state::CtrlCState>,
        ctrl_c_notify: &'a Arc<tokio::sync::Notify>,
        handle: &'a InlineHandle,
        exit_context: crate::agent::runloop::unified::stop_requests::InitializationExitContext<'a>,
    ) -> Self {
        Self { ctrl_c_state, ctrl_c_notify, handle, exit_context }
    }

    pub(super) async fn wait<T>(&mut self, session: &mut InlineSession, future: impl Future<Output = T>) -> Option<T> {
        match crate::agent::runloop::unified::stop_requests::await_initialization(
            self.ctrl_c_state,
            self.ctrl_c_notify,
            future,
        )
        .await
        {
            Some(value) => Some(value),
            None => {
                let exit_context = crate::agent::runloop::unified::stop_requests::InitializationExitContext {
                    emitter: self.exit_context.emitter,
                    session_id: self.exit_context.session_id,
                    config: self.exit_context.config,
                    full_auto: self.exit_context.full_auto,
                    terminal_enabled: self.exit_context.terminal_enabled,
                    started: self.exit_context.started,
                };
                crate::agent::runloop::unified::stop_requests::finish_initialization_exit(
                    self.handle,
                    session,
                    self.ctrl_c_state,
                    exit_context,
                )
                .await;
                None
            }
        }
    }
}

/// Products of the lifecycle/context stage.
pub(super) struct LifecycleContextParts {
    pub(super) lifecycle_hooks: Option<LifecycleHookEngine>,
    pub(super) context_manager: context_manager::ContextManager,
    pub(super) default_placeholder: Option<String>,
    pub(super) follow_up_placeholder: Option<String>,
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins hook engine and context manager inputs"
)]
pub(super) fn build_lifecycle_and_context(
    session_state: &SessionState,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    session_trigger: SessionStartTrigger,
    session_id: &str,
    shell_default_placeholder: Option<String>,
) -> Result<LifecycleContextParts> {
    let lifecycle_hooks = if let Some(vt) = vt_cfg {
        let hooks = build_primary_agent_hook_config(&vt.hooks, session_state.active_primary_agent.active());
        let workspace_gated = vt.workspace_lifecycle_hooks.as_ref().is_some_and(|hooks| !hooks.is_empty())
            || session_state
                .active_primary_agent
                .active()
                .contributes_workspace_controlled_hooks();
        LifecycleHookEngine::new_with_session_gated(
            config.workspace.clone(),
            &hooks,
            session_trigger,
            session_id,
            workspace_gated,
        )?
    } else {
        None
    };
    set_global_notification_hook_engine(lifecycle_hooks.clone());

    let mut context_manager = context_manager::ContextManager::new(
        session_state.base_system_prompt.clone(),
        (),
        session_state.loaded_skills.clone(),
        vt_cfg.map(|cfg| cfg.agent.clone()),
    );
    context_manager.set_workspace_root(config.workspace.as_path());

    let default_placeholder = session_state
        .session_bootstrap
        .placeholder
        .clone()
        .or(shell_default_placeholder);
    let follow_up_placeholder = if session_state.session_bootstrap.placeholder.is_none() {
        Some(ui::CHAT_INPUT_PLACEHOLDER_FOLLOW_UP.to_string())
    } else {
        None
    };
    if let Some(vt_cfg) = vt_cfg {
        crate::startup::defer_system_prompt_size_check(vt_cfg, &config.workspace);
    }
    Ok(LifecycleContextParts {
        lifecycle_hooks,
        context_manager,
        default_placeholder,
        follow_up_placeholder,
    })
}

/// Products of the terminal/task-configuration stage.
pub(super) struct TerminalSetupParts {
    pub(super) renderer: AnsiRenderer,
    pub(super) settings_task_guard: BackgroundTaskGuard,
    pub(super) live_action_task_guard: BackgroundTaskGuard,
    pub(super) editor_open_coordinator_task_guard: BackgroundTaskGuard,
    pub(super) file_palette_task_guard: BackgroundTaskGuard,
    pub(super) background_subprocess_task_guard: Option<BackgroundTaskGuard>,
}

/// How the terminal/task-configuration stage ends.
pub(super) enum TerminalSetupFlow {
    Exit,
    Proceed(Box<TerminalSetupParts>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins shell channels, renderer, and background tasks"
)]
pub(super) async fn configure_terminal_and_tasks(
    waiter: &mut UiWaiter<'_>,
    session: &mut InlineSession,
    terminal_enabled: bool,
    skip_confirmations: bool,
    goal_handle_slot: Option<crate::agent::runloop::unified::stop_requests::StopHandleSlot>,
    steering_sender: Option<UnboundedSender<SteeringMessage>>,
    settings_event_receiver: tokio::sync::mpsc::UnboundedReceiver<vtcode_ui::tui::app::InlineEvent>,
    live_action_receiver: tokio::sync::mpsc::UnboundedReceiver<LiveAction>,
    settings_sender: UnboundedSender<crate::agent::runloop::unified::session_settings::SessionSettingsControl>,
    handle: &InlineHandle,
    config: &CoreAgentConfig,
    settings_snapshot: &crate::agent::runloop::unified::session_settings::SharedSettingsSnapshot,
    editor_open_dispatcher: &Arc<crate::agent::runloop::unified::session_setup::EditorOpenDispatcher>,
    background_watch: &BackgroundWatchReceiver,
    vt_cfg: Option<&VTCodeConfig>,
    session_state: &SessionState,
) -> TerminalSetupFlow {
    if terminal_enabled && !is_tui_mode() {
        set_tui_mode(true);
    }

    // Typeable shell is already painted (static-first). Bind the registry
    // exec manager and continue wiring session state into the live session.
    // Drain the palette probe after spawn so a silent terminal cannot delay
    // the first frame. Theme/palette settle here before the first model turn.
    if terminal_enabled {
        let Some(()) = waiter.wait(session, crate::agent::probe::await_terminal_palette_probe()).await else {
            return TerminalSetupFlow::Exit;
        };
    }

    if terminal_enabled {
        set_global_terminal_focused(true);
    }
    if skip_confirmations {
        session.set_skip_confirmations(true);
    }

    let live_action_handles = goal_handle_slot.clone();
    let busy_quit = active_quit::BusyQuit::new(
        Arc::clone(waiter.ctrl_c_state),
        Arc::clone(waiter.ctrl_c_notify),
        goal_handle_slot.clone(),
    );
    let busy_goal = active_goal::BusyGoal::new(goal_handle_slot, steering_sender, Arc::clone(waiter.ctrl_c_state));
    let settings_task_guard = BackgroundTaskGuard::new(tokio::spawn(active_settings::run(
        settings_event_receiver,
        settings_sender,
        busy_goal,
        busy_quit,
        active_url::BusyUrl::new(Arc::clone(waiter.ctrl_c_state)),
        handle.clone(),
        config.clone(),
        settings_snapshot.clone(),
        Arc::clone(waiter.ctrl_c_state),
    )));
    // Merge prompt-template slash commands without blocking first paint.
    // The session spawns with built-ins; this one-shot task appends workspace
    // templates via `SetSlashCommands` before the user can open the palette.
    {
        let handle_for_templates = handle.clone();
        let workspace_for_templates = config.workspace.clone();
        let visible: Vec<_> = visible_commands().into_iter().copied().collect();
        let builtin_items = to_tui_slash_commands(visible.as_slice());
        tokio::spawn(async move {
            let discovered = discover_prompt_templates(&workspace_for_templates).await;
            if discovered.is_empty() {
                return;
            }
            let mut merged = builtin_items;
            let visible: Vec<_> = visible_commands().into_iter().copied().collect();
            merged.extend(
                discovered
                    .into_iter()
                    .filter(|template| !visible.iter().any(|cmd| cmd.name == template.name))
                    .map(|template| SlashCommandItem::new(template.name, template.description)),
            );
            handle_for_templates.set_slash_commands(merged);
        });
    }
    // Follow live terminal light/dark reports only when the user opted into
    // automatic color-scheme detection; forced Light/Dark modes must win.
    let color_scheme_auto = vt_cfg
        .map(|cfg| {
            matches!(
                cfg.ui.color_scheme_mode,
                vtcode_config::root::ColorSchemeMode::Auto | vtcode_config::root::ColorSchemeMode::Unknown
            )
        })
        .unwrap_or(true);
    session.set_color_scheme_auto(color_scheme_auto);
    handle.program_status(vtcode_commons::program_status::ProgramStatusUpdate::Configure {
        enabled: vt_cfg.is_some_and(|cfg| cfg.ui.program_status.enabled),
    });
    handle.program_resume(vtcode_commons::program_resume::ProgramResumeUpdate::Configure {
        enabled: vt_cfg.is_some_and(|cfg| cfg.ui.program_resume.enabled),
    });
    let (editor_open_sender, editor_open_coordinator_task_guard) =
        spawn_editor_open_coordinator(config.workspace.clone(), handle);
    editor_open_dispatcher.set_sender(editor_open_sender);
    let highlight_config = vt_cfg.as_ref().map(|cfg| cfg.syntax_highlighting.clone()).unwrap_or_default();

    transcript::set_inline_handle(Arc::new(handle.clone()));
    let mut renderer = if terminal_enabled {
        AnsiRenderer::with_inline_ui(handle.clone(), highlight_config)
    } else {
        AnsiRenderer::with_inline_ui_silent(handle.clone(), highlight_config)
    };
    if let Some(emitter) = waiter.exit_context.emitter {
        renderer.set_diagnostic_sink(emitter.diagnostic_sink());
    }
    let supports_reasoning = model_supports_reasoning(&*session_state.provider_client, &config.model);
    renderer.set_reasoning_visible(resolve_reasoning_visibility(vt_cfg, supports_reasoning));
    if let Some(cfg) = vt_cfg {
        renderer.set_screen_reader_mode(cfg.ui.screen_reader_mode);
        renderer.set_show_diagnostics_in_transcript(cfg.ui.show_diagnostics_in_transcript);
        renderer.set_show_message_timestamps(cfg.ui.show_message_timestamps);
        renderer.set_tool_display_mode(cfg.ui.tool_display_mode);
        renderer.set_communication_style(cfg.ui.communication_style);
        renderer.set_diff_preview_mode(cfg.ui.diff_preview_mode);
    }
    let display_mode = SharedToolDisplayMode::default();
    renderer.share_tool_display_mode(display_mode.clone());
    let live_action_task_guard = BackgroundTaskGuard::new(tokio::spawn(live_actions::run(
        live_action_receiver,
        live_actions::LiveActionContext {
            handle: handle.clone(),
            state: Arc::clone(waiter.ctrl_c_state),
            handles: live_action_handles,
            settings: settings_snapshot.clone(),
            workspace: config.workspace.clone(),
            display_mode,
        },
    )));
    let workspace_for_palette = config.workspace.clone();
    let handle_for_palette = handle.clone();
    // Configure immediately with a shallow directory lister so the root is
    // usable at once; the full recursive walk for Search mode is deferred to a
    // background task below.
    handle_for_palette.configure_file_palette(
        workspace_for_palette.clone(),
        vtcode_ui::tui::core_tui::app::session::file_palette::DirLister::new({
            // Build the indexer once: it is stateless for `discover_dir_entries`,
            // and constructing it per directory would rebuild the excluded-dir
            // config on every palette navigation.
            let indexer = vtcode_core::SimpleIndexer::new(workspace_for_palette.clone());
            move |dir| {
                // Symlink target and kind metadata are captured once per child
                // here, so the render path never touches the filesystem.
                indexer
                    .discover_dir_entries(dir)
                    .into_iter()
                    .map(|(path, is_dir)| {
                        vtcode_ui::tui::core_tui::app::session::file_palette::DirEntryInfo::from_path(path, is_dir)
                    })
                    .collect()
            }
        }),
    );
    let workspace_for_search = config.workspace.clone();
    let handle_for_search = handle.clone();
    let file_palette_task_guard = BackgroundTaskGuard::new(tokio::spawn(async move {
        match tokio::task::spawn_blocking(move || {
            vtcode_core::SimpleIndexer::new(workspace_for_search.clone()).discover_files(&workspace_for_search)
        })
        .await
        {
            Ok(files) => {
                if files.is_empty() {
                    tracing::debug!("No files found in workspace for file palette");
                }
                // Deliver even an empty result so the picker can distinguish a
                // finished (empty/fully-ignored) workspace from still indexing.
                handle_for_search.set_file_palette_search_index(files);
            }
            Err(err) => {
                tracing::warn!("Failed to load workspace files for file palette: {}", err);
            }
        }
    }));
    let tool_registry = session_state.tool_registry.as_ref();
    let controller = tool_registry.and_then(|r| r.subagent_controller());
    let background_subprocess_task_guard = tool_registry.map(|registry| {
        spawn_agent_palette_and_background_refresh(
            handle,
            controller,
            registry.exec_session_manager(),
            registry.workspace_root_owned(),
            vt_cfg,
            background_watch.clone(),
        )
    });
    TerminalSetupFlow::Proceed(Box::new(TerminalSetupParts {
        renderer,
        settings_task_guard,
        live_action_task_guard,
        editor_open_coordinator_task_guard,
        file_palette_task_guard,
        background_subprocess_task_guard,
    }))
}

/// Products of the checkpoint/hook-approval stage.
pub(super) struct CheckpointHooksParts {
    pub(super) checkpoint_manager: Option<vtcode_core::core::agent::snapshots::SnapshotManager>,
    pub(super) header_provider_label: String,
}

/// How the checkpoint/hook-approval stage ends.
pub(super) enum CheckpointHooksFlow {
    Exit,
    Proceed(Box<CheckpointHooksParts>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins checkpoint, resume render, and hook approval inputs"
)]
pub(super) async fn create_checkpoint_and_hook_approval(
    waiter: &mut UiWaiter<'_>,
    session: &mut InlineSession,
    renderer: &mut AnsiRenderer,
    lifecycle_hooks: &Option<LifecycleHookEngine>,
    session_archive: &Option<SessionArchive>,
    config: &CoreAgentConfig,
    handle: &InlineHandle,
    ctrl_c_state: &Arc<crate::agent::runloop::unified::state::CtrlCState>,
    ctrl_c_notify: &Arc<tokio::sync::Notify>,
    full_auto: bool,
    skip_confirmations: bool,
    resume_state: Option<&ResumeSession>,
    vt_cfg: Option<&VTCodeConfig>,
    supports_reasoning: bool,
    session_state: &SessionState,
) -> Result<CheckpointHooksFlow> {
    transcript::clear();
    render_resume_state_if_present(renderer, resume_state, supports_reasoning)?;

    let provider_label = {
        let label = super::super::init::resolve_provider_label(config, vt_cfg);
        if label.is_empty() {
            session_state.provider_client.name().to_string()
        } else {
            label
        }
    };
    let header_provider_label = provider_label.clone();

    let mut checkpoint_config = vtcode_core::core::agent::snapshots::SnapshotConfig::new(config.workspace.clone());
    checkpoint_config.enabled = config.checkpointing_enabled;
    checkpoint_config.storage_dir = config.checkpointing_storage_dir.clone();
    checkpoint_config.max_snapshots = config.checkpointing_max_snapshots;
    checkpoint_config.max_age_days = config.checkpointing_max_age_days;
    let checkpoint_join = waiter
        .wait(
            session,
            tokio::task::spawn_blocking(move || {
                vtcode_core::core::agent::snapshots::SnapshotManager::new(checkpoint_config)
            }),
        )
        .await;
    let Some(checkpoint_join) = checkpoint_join else {
        return Ok(CheckpointHooksFlow::Exit);
    };
    let checkpoint_manager = match checkpoint_join {
        Ok(Ok(manager)) => Some(manager),
        Ok(Err(err)) => {
            warn!("Failed to initialize checkpoint manager: {}", err);
            None
        }
        Err(error) => {
            warn!(%error, "Checkpoint initialization worker failed");
            None
        }
    };

    if let (Some(hooks), Some(archive)) = (&lifecycle_hooks, session_archive.as_ref()) {
        hooks.update_transcript_path(Some(archive.path().to_path_buf()));
    }

    // Workspace-controlled lifecycle hooks never execute without explicit
    // approval of the exact command set for this workspace (GHSA-wqgw-crr5-cr2p).
    // A persisted approval matching the current command-set digest is restored
    // silently; otherwise interactive sessions prompt, and auto/non-interactive
    // sessions fail closed by skipping the lifecycle hooks.
    if let Some(hooks) = &lifecycle_hooks {
        // Approval / skip notices stay on the first-frame path. Executing
        // session-start hooks waits until after hydration so they observe the
        // fully initialized tool registry (`run_session_start_hooks`).
        if hooks.workspace_hooks_need_approval() {
            let digest = hooks.command_digest().to_string();
            let approval_load = waiter
                .wait(session, vtcode_core::load_lifecycle_hook_approval(&config.workspace))
                .await;
            let Some(approval_load) = approval_load else {
                return Ok(CheckpointHooksFlow::Exit);
            };
            let pre_approved = matches!(approval_load, Ok(Some(record)) if record.config_digest == digest);
            if pre_approved {
                hooks.approve_workspace_hooks();
            } else if full_auto || skip_confirmations {
                renderer.line(
                    MessageStyle::Warning,
                    "Workspace lifecycle hooks require approval and were skipped (auto/non-interactive mode). \
                     Run an interactive session to review and approve them.",
                )?;
            } else {
                match hook_approval::prompt_workspace_hook_approval(
                    handle,
                    session,
                    ctrl_c_state,
                    ctrl_c_notify,
                    &config.workspace,
                    &hooks.command_previews(),
                )
                .await
                {
                    Ok(hook_approval::HookApprovalDecision::Approved) => {
                        let persist_result = waiter
                            .wait(session, vtcode_core::update_lifecycle_hook_approval(&config.workspace, digest))
                            .await;
                        let Some(persist_result) = persist_result else {
                            return Ok(CheckpointHooksFlow::Exit);
                        };
                        if let Err(err) = persist_result {
                            tracing::warn!(
                                error = %err,
                                "Failed to persist workspace lifecycle hook approval; approval applies to this session only"
                            );
                        }
                        hooks.approve_workspace_hooks();
                    }
                    Ok(hook_approval::HookApprovalDecision::Denied) => {
                        renderer.line(
                            MessageStyle::Warning,
                            "Workspace lifecycle hooks were not approved and will be skipped.",
                        )?;
                    }
                    Err(err) => {
                        renderer.line(
                            MessageStyle::Warning,
                            &format!("Could not prompt for workspace lifecycle hook approval; skipping them: {err}"),
                        )?;
                    }
                }
            }
        }
    }
    Ok(CheckpointHooksFlow::Proceed(Box::new(CheckpointHooksParts {
        checkpoint_manager,
        header_provider_label,
    })))
}

/// Products of the header/update stage.
pub(super) struct HeaderUpdatesParts {
    pub(super) header_context: InlineHeaderContext,
    pub(super) startup_update_notice_rx:
        Option<tokio::sync::mpsc::UnboundedReceiver<crate::updater::StartupUpdateNotice>>,
    pub(super) startup_update_task_guard: Option<BackgroundTaskGuard>,
    pub(super) next_checkpoint_turn: usize,
}

/// How the header/update stage ends.
pub(super) enum HeaderUpdatesFlow {
    Exit,
    Proceed(Box<HeaderUpdatesParts>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins header context, update task, and checkpoint counter inputs"
)]
pub(super) async fn initialize_header_and_updates(
    waiter: &mut UiWaiter<'_>,
    session: &mut InlineSession,
    renderer: &mut AnsiRenderer,
    full_auto: bool,
    session_state: &SessionState,
    handle: &InlineHandle,
    default_placeholder: &Option<String>,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    header_provider_label: String,
    checkpoint_manager: &Option<vtcode_core::core::agent::snapshots::SnapshotManager>,
    session_id: &str,
) -> Result<HeaderUpdatesFlow> {
    render_full_auto_allowlist_banner(renderer, full_auto, session_state.full_auto_allowlist.as_deref())?;

    handle.set_placeholder(default_placeholder.clone());

    let header_join = waiter
        .wait(
            session,
            initialize_header_context(
                renderer,
                handle,
                HeaderContextInit {
                    config,
                    vt_cfg,
                    session_bootstrap: &session_state.session_bootstrap,
                    provider_client: &*session_state.provider_client,
                    header_provider_label,
                },
            ),
        )
        .await;
    let Some(header_join) = header_join else {
        return Ok(HeaderUpdatesFlow::Exit);
    };
    let mut header_context = header_join?;
    crate::agent::runloop::unified::turn::primary_agent_display::publish_primary_agent_header(
        &mut header_context,
        handle,
        session_state.active_primary_agent.active(),
    );

    let mut startup_update_notice_rx = None;
    let mut startup_update_task_guard = None;
    if session_state.startup_update_check.should_refresh {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let announced_version = session_state
            .startup_update_check
            .cached_notice
            .as_ref()
            .map(|notice| notice.latest_version.clone());
        startup_update_notice_rx = Some(rx);
        startup_update_task_guard = Some(BackgroundTaskGuard::new(tokio::spawn(async move {
            let updater = match crate::updater::Updater::new(env!("CARGO_PKG_VERSION")) {
                Ok(updater) => updater,
                Err(err) => {
                    tracing::debug!("Failed to initialize updater in background task: {}", err);
                    return;
                }
            };

            match updater.refresh_startup_update_cache().await {
                Ok(Some(notice)) if Some(notice.latest_version.clone()) != announced_version => {
                    let _ = tx.send(notice);
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::debug!("Background startup update refresh failed: {}", err);
                }
            }
        })));
    } else if session_state.startup_update_check.cached_notice.is_none() {
        // The preflight check may have completed after load_startup_update_check()
        // read the cache.  Re-check the static notice and, if an update arrived
        // in the meantime, deliver it through a channel so the TUI can display it.
        if let Some(notice) = crate::updater::get_preflight_notice() {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            let _ = tx.send(notice);
            startup_update_notice_rx = Some(rx);
        }
    }

    // Disabled checkpoints skip enumeration: the counter is unused without a
    // lease (turn prep skips begin; turn end returns early).
    let next_checkpoint_turn = if let Some(manager) = checkpoint_manager.as_ref().filter(|manager| manager.enabled()) {
        let manager = manager.clone();
        let session_id = session_id.to_owned();
        let turn_join = waiter
            .wait(session, tokio::task::spawn_blocking(move || manager.next_turn_number(&session_id)))
            .await;
        let Some(turn_join) = turn_join else {
            return Ok(HeaderUpdatesFlow::Exit);
        };
        match turn_join {
            Ok(Ok(turn)) => turn,
            Ok(Err(error)) => {
                warn!(%error, "Failed to inspect checkpoint turn numbers");
                1
            }
            Err(error) => {
                warn!(%error, "Checkpoint enumeration worker failed");
                1
            }
        }
    } else {
        1
    };
    Ok(HeaderUpdatesFlow::Proceed(Box::new(HeaderUpdatesParts {
        header_context,
        startup_update_notice_rx,
        startup_update_task_guard,
        next_checkpoint_turn,
    })))
}
