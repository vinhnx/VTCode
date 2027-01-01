//! Per-iteration phases of `run_interaction_loop`, extracted from the
//! interaction-loop orchestrator. The orchestrator keeps the loop skeleton:
//! head refresh, exit check, poll, drain, scheduler, submission.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

use super::*;

const MCP_REFRESH_INTERVAL: Duration = Duration::from_secs(5);
const STATUS_REFRESH_INTERVAL: Duration = Duration::from_millis(200);

/// Mutable per-loop locals carried across iterations.
pub(super) struct InteractionLoopLocals {
    last_input_activity: u64,
    last_input_activity_at: Instant,
    last_durable_scheduler_poll: Instant,
    durable_scheduler_daemon: Option<vtcode_core::scheduler::SchedulerDaemon>,
    last_durable_scheduler_error: Option<String>,
    durable_scheduler_run: Option<JoinHandle<Result<usize>>>,
    live_reload_watcher: SimpleConfigWatcher,
    last_status_refresh: Instant,
}

impl InteractionLoopLocals {
    pub(super) fn new(s: &Session<'_>) -> Self {
        let last_input_activity = s.input_activity_counter.load(Ordering::Relaxed);
        let last_input_activity_at = Instant::now();
        let last_durable_scheduler_poll = Instant::now()
            .checked_sub(DURABLE_SCHEDULER_POLL_INTERVAL)
            .unwrap_or_else(Instant::now);
        let mut live_reload_watcher = SimpleConfigWatcher::new_with_user_config_paths(s.config.workspace.clone());
        live_reload_watcher.set_check_interval(1);
        live_reload_watcher.set_debounce_duration(200);
        if let Some(initial_config) = s.vt_cfg.as_ref() {
            live_reload_watcher.set_last_known_config(initial_config.clone());
        }
        let last_status_refresh = Instant::now()
            .checked_sub(Duration::from_millis(500))
            .unwrap_or_else(Instant::now);
        Self {
            last_input_activity,
            last_input_activity_at,
            last_durable_scheduler_poll,
            durable_scheduler_daemon: None,
            last_durable_scheduler_error: None,
            durable_scheduler_run: None,
            live_reload_watcher,
            last_status_refresh,
        }
    }
}

pub(super) async fn refresh_iteration_head(
    s: &mut Session<'_>,
    locals: &mut InteractionLoopLocals,
) -> Result<Option<InteractionOutcome>> {
    if s.plan_session.recovery.model_selection_pending && !s.plan_session.model_picker_opened {
        s.session_stats.take_accepted_model_selection();
        s.plan_session.model_picker_opened = true;
        if let slash_command_handler::CommandProcessingResult::Outcome(outcome) =
            slash_command_handler::handle_input_commands("/model", s).await?
        {
            return Ok(Some(outcome));
        }
        if let Some(outcome) = finish_planning_model_selection(s).await? {
            return Ok(Some(outcome));
        }
    }
    // Publish any settings change applied since the previous iteration
    // (idle `/model`, live config reload, settings palette) so a busy-turn
    // picker opened while a request is in flight reads current values.
    crate::agent::runloop::unified::session_settings::publish_settings_if_changed(
        &s.settings_snapshot,
        &s.config.provider,
        &s.config.model,
        s.config.reasoning_effort,
    );
    crate::agent::runloop::unified::session_settings::sync_tool_display_mode(
        s.vt_cfg.as_mut(),
        s.renderer.tool_display_mode(),
    );
    let mut workspace_config_reloaded = false;
    let should_refresh_status = locals.last_status_refresh.elapsed() >= STATUS_REFRESH_INTERVAL;
    if should_refresh_status {
        locals.last_status_refresh = Instant::now();
    }
    if should_refresh_status && locals.live_reload_watcher.should_reload() {
        let reloaded = locals.live_reload_watcher.load_config();
        if let Some(error) = locals.live_reload_watcher.take_reload_error() {
            s.renderer.line(
                MessageStyle::Warning,
                &format!("Configuration reload rejected; keeping the last valid configuration: {error}"),
            )?;
        } else if let Some(reloaded) = reloaded {
            if let Err(err) = crate::agent::runloop::unified::turn::workspace::apply_workspace_config_snapshot(
                reloaded, s.config, s.vt_cfg,
            ) {
                tracing::warn!("Failed to apply live-reloaded workspace config: {}", err);
            } else if let Some(cfg) = s.vt_cfg.as_ref() {
                if let Err(err) = crate::agent::runloop::unified::turn::workspace::apply_workspace_config_to_registry(
                    &s.tool_registry,
                    cfg,
                ) {
                    tracing::warn!("Failed to apply live-reloaded workspace config: {}", err);
                }
                apply_ui_config(&mut s.renderer, &s.handle, cfg, &s.session_bootstrap);
                s.config.reasoning_effort = cfg.agent.reasoning_effort;
                s.config.theme.clone_from(&cfg.agent.theme);
                *s.execution.permissions_state.write().await = cfg.permissions.clone();
                sync_mcp_approval_prompts(s);
                if let Some(ActivePalette::Settings { state: palette_state, .. }) = s.palette_state.as_mut() {
                    let selected = palette_state.selection_for_view(palette_state.view_path.as_deref());
                    if let Err(err) = reload_state_from_disk(palette_state) {
                        s.renderer.line(
                            MessageStyle::Warning,
                            &format!("Settings palette kept its last valid values after reload failure: {err:#}"),
                        )?;
                    } else {
                        show_settings_palette(&mut s.renderer, palette_state.as_ref(), selected)?;
                    }
                }
                workspace_config_reloaded = true;
                // Refresh the busy-picker snapshot too: a picker opened
                // after the reload must see current custom providers,
                // provider order, auth routes, and `service_tier`.
                crate::agent::runloop::unified::session_settings::publish_vt_cfg(
                    &s.settings_snapshot,
                    s.vt_cfg.as_ref(),
                );
            }
        }
    }

    if should_refresh_status {
        refresh_interaction_ui(s, workspace_config_reloaded).await;

        if let Some(mcp_manager) = &s.async_mcp_manager {
            mcp_lifecycle::handle_mcp_updates(
                mcp_manager,
                &mut s.tool_registry,
                &s.tools,
                &s.tool_catalog,
                s.config,
                s.vt_cfg.as_ref(),
                &*s.provider_client,
                s.vt_cfg
                    .as_ref()
                    .map(|cfg| cfg.agent.tool_documentation_mode)
                    .unwrap_or_default(),
                &mut s.renderer,
                &mut s.mcp_catalog_initialized,
                &mut s.last_mcp_refresh,
                &mut s.last_known_mcp_tools,
                &mut s.pending_mcp_refresh,
                MCP_REFRESH_INTERVAL,
            )
            .await?;
        }
    } // end should_refresh_status
    Ok(None)
}

pub(super) async fn poll_inline_action_phase(
    s: &mut Session<'_>,
    locals: &InteractionLoopLocals,
) -> Result<InlineLoopAction> {
    crate::agent::runloop::unified::fast_mode::maybe_render_fast_mode_suggestion(
        &mut s.renderer,
        s.config,
        s.vt_cfg.as_ref(),
        &mut s.session_stats,
    )?;
    let applicable = crate::agent::runloop::unified::auto_permission::decisions_suggestion_applicable(
        s.renderer.supports_inline_ui(),
        true,
        s.tool_registry.is_planning_active(),
        s.provider_client.as_ref(),
        s.vt_cfg.as_ref(),
    );
    if s.session_stats.take_decisions_probe_suggestion(applicable) {
        s.renderer
            .line(MessageStyle::Hint, crate::agent::runloop::unified::auto_permission::DECISIONS_SUGGESTION)?;
    }

    let idle_wait = if s.runtime.split_mut().1.has_pending_follow_up_inputs()
        && may_start_accepted_steer(s.model_picker_state.is_some(), &s.ctrl_c_state)
    {
        // Only drain what is buffered; an accepted steer is waiting to run.
        Duration::ZERO
    } else {
        STATUS_REFRESH_INTERVAL.saturating_sub(locals.last_status_refresh.elapsed())
    };
    let action = poll_input(s, idle_wait).await?;
    sync_mcp_approval_prompts(s);
    if let Some(outcome) = finish_planning_model_selection(s).await? {
        return Ok(InlineLoopAction::Outcome(outcome));
    }
    Ok(action)
}

pub(super) async fn drain_background_phase(
    s: &mut Session<'_>,
    inline_action: &InlineLoopAction,
) -> Result<Option<InteractionOutcome>> {
    s.pending_background_completions.observe_terminal_exec_results(&s.tool_registry);
    if matches!(&inline_action, InlineLoopAction::Continue) {
        // Progress snapshots precede the terminal completion so the card
        // follows the child as it unblocks and exits.
        emit_detached_exec_progress(s);
        let completion_drain = drain_background_completions(
            s.background_completion_receiver.as_mut(),
            &mut s.pending_background_completions,
        );
        let exec_completion_drain =
            drain_exec_session_completions(s.exec_completion_receiver.as_mut(), &mut s.pending_background_completions);
        if completion_drain.lagged
            && let Some(controller) = s.tool_registry.subagent_controller()
            && let Err(error) = controller.refresh_background_processes().await
        {
            tracing::warn!(error = %error, "Failed to reconcile lagged background completions");
        }
        let finished_agents = s
            .tool_registry
            .subagent_controller()
            .map(|controller| s.pending_background_completions.drain_finished_agents(&controller))
            .unwrap_or_default();
        for event in completion_drain
            .events
            .iter()
            .chain(&exec_completion_drain.events)
            .chain(&finished_agents)
        {
            let style = if matches!(event.status, vtcode_core::subagents::BackgroundSubprocessStatus::Error) {
                MessageStyle::Error
            } else {
                MessageStyle::Info
            };
            // The stop action already told the user about its own agent.
            if event.delegated_agent.is_none() || !event.termination_requested {
                s.renderer.line(style, &format_completion_banner(event))?;
            }
            if let Some(emitter) = s.harness_emitter.as_ref() {
                let _ = emitter.emit_background_completion_with_output(
                    background_completion_thread_event(event),
                    event.output_preview.as_deref(),
                    event.spool_path.as_deref(),
                );
            }
        }
        // Monitor windows drain only while no wake note is pending: a
        // pending note owns its windows until a turn consumes it, so
        // fresh matches stay buffered instead of being lost to a merge.
        let mut monitor_added = 0;
        if s.pending_monitor_note.is_none() {
            let wake_notes = s.tool_registry.exec_session_manager().drain_ready_monitor_digests().await;
            if !wake_notes.is_empty() {
                for note in &wake_notes {
                    s.renderer.line(MessageStyle::Info, &monitor_wake_summary_line(note))?;
                    if let Some(emitter) = s.harness_emitter.as_ref() {
                        let _ = emitter.emit(tool_output_delta_event(
                            format!("monitor:{}", note.session_id),
                            None,
                            note.text.clone(),
                        ));
                    }
                }
                s.pending_monitor_note = render_monitor_wake_note(&wake_notes);
                monitor_added = wake_notes.len();
            }
        }
        let controller = s.tool_registry.subagent_controller();
        if let Some(outcome) = idle_completion_outcome(
            inline_action,
            completion_drain
                .added
                .saturating_add(exec_completion_drain.added)
                .saturating_add(finished_agents.len())
                .saturating_add(monitor_added),
            controller.as_ref().is_some_and(|controller| controller.has_matrix_completion()),
        ) {
            if let Err(error) =
                refresh_local_agents(&s.handle, controller.as_ref(), s.tool_registry.exec_session_manager()).await
            {
                tracing::warn!(%error, "Failed to synchronize Local Agents after background completion");
            }
            return Ok(Some(outcome));
        }
        if release_held_completion(s).await && s.session_stats.goal_after_agents.is_some() {
            return Ok(Some(InteractionOutcome::BackgroundCompletionReady));
        }
    }
    Ok(None)
}

/// Report a completion that waited for agents, once none is left and none
/// resumed the parent (the user closed the last one, for example). Returns
/// whether it did.
async fn release_held_completion(s: &mut Session<'_>) -> bool {
    if !s.session_stats.turn_completion_held {
        return false;
    }
    if let Some(controller) = s.tool_registry.subagent_controller()
        && controller.agents_awaited().await > 0
    {
        return false;
    }
    s.session_stats.turn_completion_held = false;
    s.handle
        .program_status(vtcode_commons::program_status::ProgramStatusUpdate::Outcome(
            vtcode_commons::program_status::ProgramState::Done,
        ));
    crate::agent::runloop::unified::turn::turn_loop::notify_turn_completed().await;
    true
}

pub(super) async fn poll_durable_scheduler(s: &mut Session<'_>, locals: &mut InteractionLoopLocals) -> Result<()> {
    let current_input_activity = s.input_activity_counter.load(Ordering::Relaxed);
    if current_input_activity != locals.last_input_activity {
        locals.last_input_activity = current_input_activity;
        locals.last_input_activity_at = Instant::now();
    }

    if let Some(task) = locals.durable_scheduler_run.take_if(|task| task.is_finished()) {
        let result = task.await;
        match result {
            Ok(Ok(triggered)) => {
                locals.last_durable_scheduler_error = None;
                if triggered > 0 {
                    s.renderer.line(
                        MessageStyle::Info,
                        &format!(
                            "Triggered {triggered} durable scheduled task{}.",
                            if triggered == 1 { "" } else { "s" }
                        ),
                    )?;
                }
            }
            Ok(Err(err)) => {
                let error = err.to_string();
                if locals.last_durable_scheduler_error.as_deref() != Some(error.as_str()) {
                    tracing::warn!("Durable scheduler poll failed in interactive session: {}", error);
                    s.renderer
                        .line(MessageStyle::Warning, &format!("Durable scheduler poll failed: {error}"))?;
                    locals.last_durable_scheduler_error = Some(error);
                }
            }
            Err(err) => {
                let error = err.to_string();
                if locals.last_durable_scheduler_error.as_deref() != Some(error.as_str()) {
                    tracing::warn!("Durable scheduler background task failed in interactive session: {}", error);
                    s.renderer
                        .line(MessageStyle::Warning, &format!("Durable scheduler task failed: {error}"))?;
                    locals.last_durable_scheduler_error = Some(error);
                }
            }
        }
    }

    if scheduler_enabled(s)
        && locals.durable_scheduler_run.is_none()
        && locals.last_durable_scheduler_poll.elapsed() >= DURABLE_SCHEDULER_POLL_INTERVAL
    {
        locals.last_durable_scheduler_poll = Instant::now();

        if locals.durable_scheduler_daemon.is_none() {
            match build_durable_scheduler_daemon() {
                Ok(daemon) => locals.durable_scheduler_daemon = Some(daemon),
                Err(err) => {
                    let error = err.to_string();
                    if locals.last_durable_scheduler_error.as_deref() != Some(error.as_str()) {
                        tracing::warn!("Failed to initialize durable scheduler in interactive session: {}", error);
                        locals.last_durable_scheduler_error = Some(error);
                    }
                }
            }
        }

        if let Some(daemon) = locals.durable_scheduler_daemon.clone() {
            locals.durable_scheduler_run = Some(tokio::spawn(async move { daemon.run_due_tasks_once().await }));
        }
    }

    if scheduler_enabled(s)
        && s.queue.is_empty()
        && locals.last_input_activity_at.elapsed() >= SCHEDULED_PROMPT_INACTIVITY_GRACE
    {
        let due = s.tool_registry.collect_due_session_prompts(chrono::Utc::now())?;
        for task in due {
            let agent = s.active_primary_agent.active().display_name.clone();
            s.queue.push(task.prompt.into(), Some(agent));
            s.renderer
                .line(MessageStyle::Info, &format!("Scheduled task {} ({}) is ready to run.", task.id, task.name))?;
        }
        s.flush_queue();
    }
    Ok(())
}
