//! Agent Legibility:
//! - Entrypoint: `initialize_session_ui` owns session bootstrap, inline header wiring, and TUI session launch.
//! - Common changes:
//!   - Local-agent sidebar refresh and preview logic live in `ui/local_agents.rs`.
//!   - Header assembly, OpenAI notices, and IDE snapshot wiring live in `ui/header_context.rs`.
//!   - Persistent-memory guide and header badges live in `ui/persistent_memory.rs`.
//!   - Resume rendering and transcript projection live in `ui/resume_render.rs`.
//! - Constraints: TD-005 is active for this surface; keep this file as an orchestration root and prefer responsibility-named support modules for new helper clusters.
//! - Verify: `cargo check -p vtcode && cargo test -p vtcode --bin vtcode inline_events::tests`

mod active_goal;
mod active_quit;
mod active_settings;
mod header_context;
mod local_agents;
mod persistent_memory;
mod resume_render;
mod stages;
mod subagent_transcript;

use super::hook_approval;
use super::shell::SessionShell;
use super::types::{BackgroundTaskGuard, SessionState, SessionUISetup};
use crate::agent::runloop::ResumeSession;
use crate::agent::runloop::unified::context_manager;
use crate::agent::runloop::unified::reasoning::{model_supports_reasoning, resolve_reasoning_visibility};
use crate::agent::runloop::unified::session_setup::spawn_editor_open_coordinator;
use crate::agent::runloop::unified::turn::utils::{append_additional_context, render_hook_messages};
use anyhow::Result;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;
use tracing::warn;
use vtcode_core::config::constants::ui;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::steering::SteeringMessage;
use vtcode_core::hooks::{LifecycleHookEngine, SessionEndReason, SessionStartTrigger};
use vtcode_core::notifications::{set_global_notification_hook_engine, set_global_terminal_focused};
use vtcode_core::primary_agent::build_primary_agent_hook_config;
use vtcode_core::prompts::discover_prompt_templates;
use vtcode_core::subagents::SubagentController;
use vtcode_core::tools::exec_session::ExecSessionManager;
use vtcode_core::utils::session_archive::SessionArchive;
use vtcode_skills::command_slash::visible_commands;
use vtcode_tui_runtime::terminal_setup::terminal_app::TerminalAppLauncher;
use vtcode_tui_runtime::ui::{is_tui_mode, set_tui_mode, to_tui_slash_commands};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_tui_runtime::utils::transcript;
use vtcode_ui::tui::app::{AgentPaletteItem, InlineHandle, InlineSession, SlashCommandItem};

use self::header_context::{HeaderContextInit, initialize_header_context, maybe_render_system_prompt_budget_warning};
pub(crate) use self::local_agents::refresh_local_agents;
#[cfg(test)]
pub(crate) use self::local_agents::summarize_thread_event_preview;
use self::resume_render::render_resume_state_if_present;
pub(crate) use self::resume_render::{build_structured_resume_lines, render_resume_lines};
pub(crate) use self::subagent_transcript::{SubagentWatchReceiver, SubagentWatchSender, subagent_watch_channel};

#[cfg(test)]
use self::local_agents::{
    background_local_agent_preview_placeholder, delegated_local_agent_preview_placeholder,
    visible_background_local_agents, visible_delegated_local_agents,
};
#[cfg(test)]
use self::persistent_memory::apply_persistent_memory_header_guide;
#[cfg(test)]
use self::persistent_memory::{persistent_memory_guide_lines, persistent_memory_header_badge};
#[cfg(test)]
use self::resume_render::infer_legacy_line_style;
#[cfg(test)]
use vtcode_core::subagents::SubagentStatusEntry;
#[cfg(test)]
use vtcode_ui::tui::app::InlineHeaderContext;
#[cfg(test)]
use vtcode_ui::tui::app::InlineHeaderStatusTone;

pub(crate) struct SessionUiLaunchOptions {
    pub session_archive: Option<SessionArchive>,
    pub full_auto: bool,
    pub skip_confirmations: bool,
    pub steering_sender: Option<UnboundedSender<SteeringMessage>>,
    /// Published goal state for busy-turn slash-command steering.
    pub stop_slot: Option<crate::agent::runloop::unified::stop_requests::StopHandleSlot>,
    pub settings_sender: UnboundedSender<crate::agent::runloop::unified::session_settings::SessionSettingsControl>,
    /// Pre-created host session for non-terminal clients such as the desktop
    /// JSON-RPC service. `None` selects the normal TUI shell.
    pub host_session: Option<InlineSession>,
}

/// Whether transcript file links may open while an agent turn is active.
///
/// GUI editors launch detached without touching the TUI event loop, so they
/// are safe to open mid-turn. Terminal editors suspend the event loop and
/// take over the terminal, which would contend with the running turn's
/// rendering — those stay on the deferred idle-loop drain (previous
/// behavior). The coordinator backend re-resolves this per open; this
/// snapshot only gates timing, so a mid-session editor reconfiguration at
/// worst affects immediacy, never correctness.
pub(super) fn immediate_file_open_allowed(vt_cfg: Option<&VTCodeConfig>) -> bool {
    let Some(editor_config) = vt_cfg.map(|cfg| cfg.tools.editor.clone()) else {
        return true;
    };
    let preferred_editor =
        (!editor_config.preferred_editor.trim().is_empty()).then(|| editor_config.preferred_editor.clone());
    !(editor_config.suspend_tui && TerminalAppLauncher::editor_command_requires_terminal(preferred_editor.as_deref()))
}

pub(crate) async fn initialize_session_ui(
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    session_id: &str,
    session_state: &mut SessionState,
    session_trigger: SessionStartTrigger,
    resume_state: Option<&ResumeSession>,
    shell: SessionShell,
    exit_context: crate::agent::runloop::unified::stop_requests::InitializationExitContext<'_>,
    options: SessionUiLaunchOptions,
) -> Result<Option<SessionUISetup>> {
    let SessionUiLaunchOptions {
        session_archive,
        full_auto,
        skip_confirmations: _,
        steering_sender: _,
        stop_slot: _,
        settings_sender: _,
        host_session: _,
    } = options;
    let SessionShell {
        mut session,
        handle,
        ctrl_c_state,
        ctrl_c_notify,
        settings_snapshot,
        input_activity_counter,
        pty_counter,
        settings_event_receiver,
        steering_sender,
        goal_handle_slot,
        settings_sender,
        editor_open_dispatcher,
        exec_sessions,
        subagent_watch,
        default_placeholder,
        skip_confirmations,
        legacy_key_bindings,
        terminal_enabled,
    } = shell;

    let mut waiter = stages::UiWaiter::new(&ctrl_c_state, &ctrl_c_notify, &handle, exit_context);
    // Bind before setup warnings and pending transcript messages can be displayed.
    if let Some(emitter) = waiter.exit_context.emitter {
        handle.set_diagnostic_sink(emitter.diagnostic_sink())?;
    }
    let initialization_progress = handle.begin_progress(vtcode_commons::ui_protocol::ProgressPhase::Initializing);
    session_state.session_bootstrap.legacy_key_bindings = legacy_key_bindings;
    // Embedded callers without the CLI bootstrap snapshot: load dot-config
    // after the shell is painted so first paint never waits on disk I/O.
    if session_state.session_bootstrap.legacy_key_bindings.is_empty() {
        let dot_load = waiter
            .wait(&mut session, vtcode_core::utils::dot_config::load_user_config())
            .await;
        let Some(dot_load) = dot_load else {
            return Ok(None);
        };
        if let Ok(dot) = dot_load {
            session_state.session_bootstrap.legacy_key_bindings = dot
                .preferences
                .keybindings
                .into_iter()
                .map(|(action, key)| (action, vec![key]))
                .collect();
        }
    }
    // Registry is late-filled (`complete_session_registry` runs after this
    // function). Bind exec sessions / pty counter when it already exists;
    // otherwise `apply_post_hydration_ui` re-drives after the completer.
    if let Some(tool_registry) = session_state.tool_registry.as_ref() {
        let _ = exec_sessions.set(tool_registry.exec_session_manager());
        tool_registry.set_active_pty_sessions(pty_counter.clone());
    }

    let stages::LifecycleContextParts {
        lifecycle_hooks,
        context_manager,
        default_placeholder,
        follow_up_placeholder,
    } = stages::build_lifecycle_and_context(
        session_state,
        config,
        vt_cfg,
        session_trigger,
        session_id,
        default_placeholder,
    )?;
    let stages::TerminalSetupFlow::Proceed(terminal_parts) = stages::configure_terminal_and_tasks(
        &mut waiter,
        &mut session,
        terminal_enabled,
        skip_confirmations,
        goal_handle_slot,
        steering_sender,
        settings_event_receiver,
        settings_sender,
        &handle,
        config,
        &settings_snapshot,
        &editor_open_dispatcher,
        &subagent_watch,
        vt_cfg,
        session_state,
    )
    .await
    else {
        return Ok(None);
    };
    let stages::TerminalSetupParts {
        mut renderer,
        settings_task_guard,
        editor_open_sender,
        editor_open_coordinator_task_guard,
        file_palette_task_guard,
        background_subprocess_task_guard,
    } = *terminal_parts;
    let supports_reasoning = model_supports_reasoning(&*session_state.provider_client, &config.model);
    let stages::CheckpointHooksFlow::Proceed(checkpoint_parts) = stages::create_checkpoint_and_hook_approval(
        &mut waiter,
        &mut session,
        &mut renderer,
        &lifecycle_hooks,
        &session_archive,
        config,
        &handle,
        &ctrl_c_state,
        &ctrl_c_notify,
        full_auto,
        skip_confirmations,
        resume_state,
        vt_cfg,
        supports_reasoning,
        session_state,
    )
    .await?
    else {
        return Ok(None);
    };
    let stages::CheckpointHooksParts { checkpoint_manager, header_provider_label } = *checkpoint_parts;
    let stages::HeaderUpdatesFlow::Proceed(header_parts) = stages::initialize_header_and_updates(
        &mut waiter,
        &mut session,
        &mut renderer,
        full_auto,
        session_state,
        &handle,
        &default_placeholder,
        config,
        vt_cfg,
        header_provider_label,
        &checkpoint_manager,
        session_id,
    )
    .await?
    else {
        return Ok(None);
    };
    let stages::HeaderUpdatesParts {
        header_context,
        startup_update_notice_rx,
        startup_update_task_guard,
        next_checkpoint_turn,
    } = *header_parts;
    let Some(()) = waiter.wait(&mut session, async {}).await else {
        return Ok(None);
    };
    initialization_progress.transfer();

    Ok(Some(SessionUISetup {
        settings_task_guard,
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
        session_end_reason: SessionEndReason::Completed,
        context_manager,
        default_placeholder,
        follow_up_placeholder,
        next_checkpoint_turn,
        file_palette_task_guard,
        background_subprocess_task_guard,
        startup_update_cached_notice: session_state.startup_update_check.cached_notice.clone(),
        startup_update_notice_rx,
        startup_update_task_guard,
        editor_open_sender,
        editor_open_dispatcher,
        editor_open_coordinator_task_guard,
        exec_sessions: Some(exec_sessions),
        pty_counter: Some(pty_counter),
        subagent_watch,
    }))
}

/// Shared agent-palette + background-refresh wiring used both when a
/// controller already exists at UI spawn and when it appears during hydration.
fn spawn_agent_palette_and_background_refresh(
    handle: &InlineHandle,
    controller: Option<Arc<SubagentController>>,
    exec_sessions: ExecSessionManager,
    vt_cfg: Option<&VTCodeConfig>,
    subagent_watch: SubagentWatchReceiver,
) -> BackgroundTaskGuard {
    let handle_for_agents = handle.clone();
    let controller_for_agents = controller.clone();
    if let Some(controller_for_agents) = controller_for_agents {
        tokio::spawn(async move {
            let specs = controller_for_agents.effective_specs().await;
            if specs.is_empty() {
                return;
            }

            handle_for_agents.configure_agent_palette(
                specs
                    .into_iter()
                    .filter(|spec| spec.is_subagent())
                    .map(|spec| AgentPaletteItem {
                        name: spec.name,
                        description: Some(spec.description),
                    })
                    .collect(),
            );
        });
    }

    // One task owns the refresh poll and the transcript viewer feed, so a
    // replacement guard (controller appearing after hydration) stops both.
    let viewer_feed = controller.clone().map(|controller| {
        subagent_transcript::run(
            subagent_watch,
            controller,
            handle.clone(),
            subagent_transcript::viewer_renderer(handle, vt_cfg),
        )
    });
    let handle_for_subprocesses = handle.clone();
    let controller_for_subprocesses = controller;
    let exec_sessions_for_subprocesses = exec_sessions;
    let refresh_interval_ms = vt_cfg
        .map(|cfg| cfg.subagents.background.refresh_interval_ms)
        .unwrap_or(2_000)
        .max(250);
    BackgroundTaskGuard::new(tokio::spawn(async move {
        let refresh = async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(refresh_interval_ms));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if let Err(err) = refresh_local_agents(
                    &handle_for_subprocesses,
                    controller_for_subprocesses.as_ref(),
                    exec_sessions_for_subprocesses.clone(),
                )
                .await
                {
                    tracing::warn!("Failed to refresh background subprocesses: {}", err);
                }
            }
        };
        match viewer_feed {
            Some(viewer_feed) => {
                tokio::join!(refresh, viewer_feed);
            }
            None => refresh.await,
        }
    }))
}

fn render_full_auto_allowlist_banner(
    renderer: &mut AnsiRenderer,
    full_auto: bool,
    allowlist: Option<&[String]>,
) -> Result<()> {
    if !full_auto {
        return Ok(());
    }
    let Some(allowlist) = allowlist else {
        return Ok(());
    };
    if allowlist.is_empty() {
        renderer.line(
            MessageStyle::Info,
            "Full-auto permission review enabled with no execution tool permissions; only workflow-coordination tools (task_tracker, start_planning, request_user_input) stay available.",
        )?;
    } else {
        renderer.line(
            MessageStyle::Info,
            &format!(
                "Full-auto permission review enabled. Permitted tools: {} (plus workflow-coordination tools: task_tracker, start_planning, request_user_input).",
                allowlist.join(", ")
            ),
        )?;
    }
    Ok(())
}

/// Execute session-start lifecycle hooks after hydration so they observe a
/// fully initialized tool registry.
pub(crate) async fn run_session_start_hooks(
    lifecycle_hooks: Option<&LifecycleHookEngine>,
    renderer: &mut AnsiRenderer,
    session_state: &mut SessionState,
) -> Result<()> {
    let Some(hooks) = lifecycle_hooks else {
        return Ok(());
    };
    match hooks.run_session_start().await {
        Ok(outcome) => {
            render_hook_messages(renderer, &outcome.messages)?;
            append_additional_context(&mut session_state.conversation_history, outcome.additional_context);
        }
        Err(err) => {
            renderer.line(MessageStyle::Error, &format!("Failed to run session start hooks: {err}"))?;
        }
    }
    Ok(())
}

/// Re-drive UI surfaces that depend on fields completed in deferred session
/// hydration (agent palette, background refresh, primary-agent header,
/// full-auto banner, system-prompt budget warning).
///
/// Returns a background-refresh task guard when a subagent controller is
/// present after hydration.
pub(crate) fn apply_post_hydration_ui(
    vt_cfg: Option<&VTCodeConfig>,
    full_auto: bool,
    session_state: &SessionState,
    ui_setup: &mut SessionUISetup,
) -> Result<Option<BackgroundTaskGuard>> {
    let handle = ui_setup.handle.clone();

    crate::agent::runloop::unified::turn::primary_agent_display::publish_primary_agent_header(
        &mut ui_setup.header_context,
        &handle,
        session_state.active_primary_agent.active(),
    );

    render_full_auto_allowlist_banner(&mut ui_setup.renderer, full_auto, session_state.full_auto_allowlist.as_deref())?;
    maybe_render_system_prompt_budget_warning(&mut ui_setup.renderer, vt_cfg, &session_state.session_bootstrap)?;

    // Re-drive shell bindings that were skipped when the registry was still
    // late-filled at `initialize_session_ui` time.
    if let Some(tool_registry) = session_state.tool_registry.as_ref() {
        if let Some(exec_sessions) = ui_setup.exec_sessions.as_ref() {
            let _ = exec_sessions.set(tool_registry.exec_session_manager());
        }
        if let Some(pty_counter) = ui_setup.pty_counter.as_ref() {
            tool_registry.set_active_pty_sessions(pty_counter.clone());
        }
    }
    let background_subprocess_task_guard = session_state.tool_registry.as_ref().map(|tool_registry| {
        spawn_agent_palette_and_background_refresh(
            &handle,
            tool_registry.subagent_controller(),
            tool_registry.exec_session_manager(),
            vt_cfg,
            ui_setup.subagent_watch.clone(),
        )
    });

    Ok(background_subprocess_task_guard)
}

#[cfg(test)]
mod tests;
