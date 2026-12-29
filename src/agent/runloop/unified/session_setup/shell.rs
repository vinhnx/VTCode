//! Static-first typeable shell spawn (blog static-composer pattern).
//!
//! `initialize_session_shell` paints a typeable TUI **before** ToolRegistry,
//! subagent discovery, provider construction, or resume-history load. Those
//! heavy builders run afterward in `initialize_session_critical`; the ready
//! UI is wired in `initialize_session_ui` without respawning the session so
//! keystrokes typed into the shell survive the handoff.
//!
//! Ratchet: `tests` in this module assert this file never reintroduces
//! registry/discovery/provider construction.

use hashbrown::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize};

use anyhow::{Context, Result};
use tokio::sync::Notify;
use vtcode_config::root::ColorSchemeMode;
use vtcode_core::config::constants::app as app_constants;
use vtcode_core::config::constants::ui as ui_constants;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::steering::{FollowUpSteer, SteeringMessage};
use vtcode_core::notifications::set_global_terminal_focused;
use vtcode_core::tools::exec_session::ExecSessionManager;
use vtcode_core::utils::dot_config::take_startup_user_config;
use vtcode_skills::command_slash::visible_commands;
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::ui::{
    inline_theme_from_core_styles, is_tui_mode, set_tui_mode, to_tui_appearance, to_tui_fullscreen,
    to_tui_keyboard_protocol, to_tui_slash_commands, to_tui_surface,
};
use vtcode_ui::tui::app::{
    FocusChangeCallback, InlineEvent, InlineEventCallback, InlineHandle, InlineListSelection, InlineSession,
    PreviewCallback, SessionOptions, spawn_session_with_options,
};

use super::EditorOpenDispatcher;
use super::ui::SessionUiLaunchOptions;
use crate::agent::runloop::unified::overlay_prompt::is_quit_dialog_answer;
use crate::agent::runloop::unified::status_line::configured_title_items;

/// Shared handle to the live `ExecSessionManager`.
///
/// Filled after `initialize_session_critical` so the shell paint path never
/// constructs a tool registry. Until then background-shortcut events no-op.
pub(crate) type SharedExecSessions = Arc<std::sync::OnceLock<ExecSessionManager>>;

/// Typeable TUI shell painted before heavy session init.
pub(crate) struct SessionShell {
    pub session: InlineSession,
    pub handle: InlineHandle,
    pub ctrl_c_state: Arc<crate::agent::runloop::unified::state::CtrlCState>,
    pub ctrl_c_notify: Arc<Notify>,
    pub settings_snapshot: crate::agent::runloop::unified::session_settings::SharedSettingsSnapshot,
    pub input_activity_counter: Arc<AtomicU64>,
    pub pty_counter: Arc<AtomicUsize>,
    pub settings_event_receiver: tokio::sync::mpsc::UnboundedReceiver<InlineEvent>,
    pub steering_sender: Option<tokio::sync::mpsc::UnboundedSender<SteeringMessage>>,
    pub goal_handle_slot: Option<crate::agent::runloop::unified::stop_requests::StopHandleSlot>,
    pub settings_sender:
        tokio::sync::mpsc::UnboundedSender<crate::agent::runloop::unified::session_settings::SessionSettingsControl>,
    pub editor_open_dispatcher: Arc<EditorOpenDispatcher>,
    pub exec_sessions: SharedExecSessions,
    /// The delegated child the subagent transcript viewer shows.
    pub subagent_watch: super::ui::SubagentWatchReceiver,
    pub default_placeholder: Option<String>,
    pub skip_confirmations: bool,
    pub legacy_key_bindings: HashMap<String, Vec<String>>,
    pub terminal_enabled: bool,
}

/// Paint a typeable shell with bootstrap chrome only.
///
/// Performs no `ToolRegistry` construction, subagent discovery, provider
/// construction, or resume-history load. Built-in slash commands only;
/// workspace templates merge after spawn from `initialize_session_ui`.
pub(crate) async fn initialize_session_shell(
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    options: SessionUiLaunchOptions,
) -> Result<SessionShell> {
    let shell_phase = vtcode_commons::startup_trace::phase_started();
    let SessionUiLaunchOptions {
        session_archive: _,
        full_auto: _,
        skip_confirmations,
        steering_sender,
        stop_slot,
        settings_sender,
        host_session,
    } = options;

    let active_styles = theme::active_styles();
    let theme_spec = inline_theme_from_core_styles(&active_styles);
    // Paint the final placeholder on the shell frame: the configured
    // onboarding placeholder (in-memory derivation, no I/O) or the shared
    // bootstrap hint. `initialize_session_ui` re-derives the same value, so
    // the ready re-drive never visibly swaps the placeholder.
    let default_placeholder = crate::agent::runloop::welcome::configured_chat_placeholder(vt_cfg)
        .or_else(|| Some(ui_constants::CHAT_INPUT_PLACEHOLDER_BOOTSTRAP.to_string()));
    let inline_rows = vt_cfg
        .as_ref()
        .map(|cfg| cfg.ui.inline_viewport_rows)
        .unwrap_or(ui_constants::DEFAULT_INLINE_VIEWPORT_ROWS);

    if host_session.is_none() && !is_tui_mode() {
        set_tui_mode(true);
    }

    let ctrl_c_state = Arc::new(crate::agent::runloop::unified::state::CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    // Seeded from the initial config; refreshed by the interaction loop so the
    // busy-turn settings task never opens a picker with stale current values.
    // `vt_cfg` rides along and is refreshed on live config reload only.
    let settings_snapshot = crate::agent::runloop::unified::session_settings::shared_settings_snapshot(
        config.provider.clone(),
        config.model.clone(),
        config.reasoning_effort,
        vt_cfg,
    );
    let input_activity_counter = Arc::new(AtomicU64::new(0));
    let pty_counter = Arc::new(AtomicUsize::new(0));
    let editor_open_dispatcher = Arc::new(EditorOpenDispatcher::new(super::ui::immediate_file_open_allowed(vt_cfg)));
    let (settings_event_sender, settings_event_receiver) = tokio::sync::mpsc::unbounded_channel();

    let exec_sessions: SharedExecSessions = Arc::new(std::sync::OnceLock::new());
    let (subagent_watch_sender, subagent_watch) = super::ui::subagent_watch_channel();
    let interrupt_callback = build_session_event_callback(
        ctrl_c_state.clone(),
        ctrl_c_notify.clone(),
        steering_sender.clone(),
        settings_event_sender.clone(),
        editor_open_dispatcher.clone(),
        config.workspace.clone(),
        exec_sessions.clone(),
        subagent_watch_sender,
    );
    let focus_callback: FocusChangeCallback = Arc::new(set_global_terminal_focused);

    let visible_slash_commands: Vec<_> = visible_commands().into_iter().copied().collect();
    let slash_command_items = to_tui_slash_commands(visible_slash_commands.as_slice());

    // In-memory snapshot only: never block first paint on dot-config disk I/O.
    // Embedded callers without a CLI bootstrap get empty legacy bindings here;
    // `initialize_session_ui` may load the fallback after the shell is painted.
    let user_dot_config = take_startup_user_config();
    let legacy_key_bindings: HashMap<String, Vec<String>> = match user_dot_config {
        Some(dot) => dot
            .preferences
            .keybindings
            .into_iter()
            .map(|(action, key)| (action, vec![key]))
            .collect(),
        None => HashMap::new(),
    };
    let mut user_key_bindings = legacy_key_bindings.clone();
    if let Some(vt_config) = vt_cfg {
        user_key_bindings.extend(vt_config.ui.keybindings.clone());
    }

    if let Some(mut session) = host_session {
        let handle = session.clone_inline_handle();
        if skip_confirmations {
            session.set_skip_confirmations(true);
        }
        vtcode_commons::startup_trace::record_phase("session_setup_shell", shell_phase);
        return Ok(SessionShell {
            session,
            handle,
            ctrl_c_state,
            ctrl_c_notify,
            settings_snapshot,
            input_activity_counter,
            pty_counter,
            settings_event_receiver,
            steering_sender,
            goal_handle_slot: stop_slot.clone(),
            settings_sender,
            editor_open_dispatcher,
            exec_sessions,
            subagent_watch,
            default_placeholder,
            skip_confirmations,
            legacy_key_bindings,
            terminal_enabled: false,
        });
    }

    let preview_callback: PreviewCallback = Arc::new(move |selection| match selection {
        Some(InlineListSelection::Theme(theme_id)) => theme::set_preview_theme(theme_id),
        None => {
            theme::clear_preview_theme();
            Ok(())
        }
        Some(_) => Ok(()),
    });

    // Await the palette probe before the TUI owns the TTY. The probe is
    // bounded (~50 ms read + 40 ms settle + 100 ms drain on failure), and it
    // already overlapped with startup-context resolution, so this usually
    // returns immediately. Spawning the event loop concurrently lets late
    // `OSC 10/11/4` replies win the `/dev/tty` read race and leak as
    // `10;rgb:...` keystrokes; the vendored `parse_osc` backstop swallows
    // stragglers from slow terminals. `note_crossterm_raw_mode` stays as a
    // guard so a late `RawModeGuard` restore cannot undo crossterm raw mode.
    crate::agent::probe::await_terminal_palette_probe().await;
    vtcode_core::utils::terminal_color_probe::note_crossterm_raw_mode();

    // Apply the ambiguous-width verdict before the TUI renders: chrome
    // selection and wrap math must agree with what the terminal actually
    // shows for East-Asian-ambiguous glyphs (UAX #11), and the capability
    // probe cannot see config at process start.
    if let Some(cfg) = vt_cfg {
        vtcode_commons::terminal_capabilities::set_ambiguous_width(cfg.ui.ambiguous_width);
    }

    let mut session = spawn_session_with_options(
        theme_spec.clone(),
        SessionOptions {
            placeholder: default_placeholder.clone(),
            surface_preference: resolve_surface_preference(
                vt_cfg.is_some_and(|cfg| cfg.ui.screen_reader_mode),
                vt_cfg.and_then(|cfg| cfg.tui.alternate_screen),
                to_tui_surface(config.ui_surface),
            ),
            inline_rows,
            event_callback: Some(interrupt_callback),
            focus_callback: Some(focus_callback),
            active_pty_sessions: Some(pty_counter.clone()),
            input_activity_counter: Some(input_activity_counter.clone()),
            keyboard_protocol: vt_cfg
                .map(|cfg| to_tui_keyboard_protocol(cfg.ui.keyboard_protocol.clone()))
                .unwrap_or_default(),
            fullscreen: vt_cfg.map(to_tui_fullscreen).unwrap_or_default(),
            workspace_root: Some(config.workspace.clone()),
            slash_commands: slash_command_items,
            appearance: vt_cfg.map(to_tui_appearance),
            app_name: app_constants::DISPLAY_NAME.to_string(),
            terminal_title_items: configured_title_items(vt_cfg),
            non_interactive_hint: Some("Use `vtcode ask \"your prompt\"` for non-interactive input.".to_string()),
            key_bindings: user_key_bindings,
            preview_callback: Some(preview_callback),
        },
    )
    .context("failed to launch typeable shell session")?;

    set_global_terminal_focused(true);
    if skip_confirmations {
        session.set_skip_confirmations(true);
    }

    let handle = session.clone_inline_handle();
    let color_scheme_auto = vt_cfg
        .map(|cfg| matches!(cfg.ui.color_scheme_mode, ColorSchemeMode::Auto | ColorSchemeMode::Unknown))
        .unwrap_or(true);
    session.set_color_scheme_auto(color_scheme_auto);
    handle.program_status(vtcode_commons::program_status::ProgramStatusUpdate::Configure {
        enabled: vt_cfg.is_some_and(|cfg| cfg.ui.program_status.enabled),
    });
    handle.program_resume(vtcode_commons::program_resume::ProgramResumeUpdate::Configure {
        enabled: vt_cfg.is_some_and(|cfg| cfg.ui.program_resume.enabled),
    });

    vtcode_commons::startup_trace::record_phase("session_setup_shell", shell_phase);

    Ok(SessionShell {
        session,
        handle,
        ctrl_c_state,
        ctrl_c_notify,
        settings_snapshot,
        input_activity_counter,
        pty_counter,
        settings_event_receiver,
        steering_sender,
        goal_handle_slot: stop_slot,
        settings_sender,
        editor_open_dispatcher,
        exec_sessions,
        subagent_watch,
        default_placeholder,
        skip_confirmations,
        legacy_key_bindings,
        terminal_enabled: true,
    })
}

pub(crate) fn build_session_event_callback(
    state: Arc<crate::agent::runloop::unified::state::CtrlCState>,
    notify: Arc<Notify>,
    steering_sender: Option<tokio::sync::mpsc::UnboundedSender<SteeringMessage>>,
    settings_events: tokio::sync::mpsc::UnboundedSender<InlineEvent>,
    editor_open: Arc<EditorOpenDispatcher>,
    editor_workspace: std::path::PathBuf,
    exec_sessions: SharedExecSessions,
    subagent_watch: super::ui::SubagentWatchSender,
) -> InlineEventCallback {
    Arc::new(move |event: &InlineEvent| match event {
        InlineEvent::OpenFileInEditor(path) => {
            editor_open.try_forward_immediate(path, &editor_workspace);
        }
        // Ctrl+C at the open quit dialog is the documented "quit now" escape,
        // not a cancel of whatever runs behind the dialog.
        InlineEvent::Interrupt | InlineEvent::Exit if state.is_quit_dialog_open() => {
            state.force_quit();
            notify.notify_one();
            let _ = settings_events.send(InlineEvent::Exit);
        }
        InlineEvent::Interrupt => {
            crate::agent::runloop::unified::stop_requests::request_local_cancel(&state, &notify);
        }
        // Served by the subagent transcript feeder, never the idle input
        // loop, so the viewer fills while a turn runs.
        InlineEvent::WatchSubagentTranscript(id) => {
            subagent_watch.send_replace(id.clone());
        }
        InlineEvent::Exit => {
            // Ordinary interactive quit: record the reversible intent
            // and wake waiters; the runloop confirms against live work
            // before committing the terminal exit latch. Host-forced
            // shutdown uses `fire_exit_signal` and still latches.
            let _ = state.request_quit_intent();
            notify.notify_one();
            // While a turn runs, the settings task shows the dialog.
            let _ = settings_events.send(InlineEvent::Exit);
        }
        InlineEvent::Submit(_) | InlineEvent::QueueSubmit(_) if state.reset_handled_cancel() => {
            notify.notify_one();
        }
        InlineEvent::BackgroundOperation => {
            // Registry-backed manager is attached after critical init; until
            // then the shell is typeable but tools are not live yet.
            if let Some(exec_sessions) = exec_sessions.get() {
                let _ = exec_sessions.request_foreground_background();
            }
        }
        InlineEvent::Pause => {
            if let Some(sender) = steering_sender.as_ref() {
                let _ = sender.send(SteeringMessage::Pause);
            }
        }
        InlineEvent::Resume => {
            if let Some(sender) = steering_sender.as_ref() {
                let _ = sender.send(SteeringMessage::Resume);
            }
        }
        InlineEvent::GoalCommand(input) => {
            let _ = settings_events.send(InlineEvent::GoalCommand(input.clone()));
        }
        InlineEvent::Steer(input) => {
            if input.slash_command_name() == Some("model") {
                let _ = settings_events.send(event.clone());
                return;
            }
            // Hand text-only steers to the live steering channel with a
            // per-message receipt. Registering first assigns the stable seq
            // stamped onto the steer as its client id, so the visible
            // pending row can retire by identity when the intent is applied
            // after the current tool call. The runloop parks the receipt
            // until the runtime reports acceptance; a rejection (or a
            // dropped receipt on turn replacement) routes it through the
            // ordinary queue once. Without a live channel or turn nothing is
            // registered, so the runloop queues the message directly
            // instead of dropping it.
            if !input.has_attachments()
                && let Some(sender) = steering_sender.as_ref()
            {
                state.hand_off_steer(|| {
                    let (mut steer, receipt) = FollowUpSteer::channel(input.text.clone());
                    let seq = state.register_pending_steer(receipt, input.clone());
                    // Seq 0 means the registry is at its bound: skip the live
                    // handoff entirely. The Steer event still reaches the
                    // runloop watcher, finds no pairing, and queues the
                    // message once through the ordinary path.
                    if seq != 0 {
                        steer.client_id = Some(seq);
                        if sender.send(SteeringMessage::FollowUpInput(steer)).is_err() {
                            state.unregister_pending_steer(seq);
                        }
                    }
                });
            }
        }
        InlineEvent::EditQueue { entry_id, text, target_is_steer } => {
            // Tombstone steer-row edits at send time: the between-turns
            // poll that drains this event runs after the current turn,
            // but the mid-turn steering boundary applies intents during
            // the turn. The callback thread is the same one that
            // registers steers in submission order, so identity (ack id)
            // or newest-matching-steer routing is exact here. The event
            // still forwards below; the poll-side handler is idempotent.
            if *target_is_steer {
                if let Some(seq) = entry_id
                    .as_deref()
                    .and_then(crate::agent::runloop::unified::state::steer_seq_from_entry_id)
                {
                    state.cancel_pending_steer(seq, text);
                } else if let Some((seq, _)) = state.newest_pending_steer(text) {
                    state.cancel_pending_steer(seq, text);
                }
            }
        }
        InlineEvent::Transient(
            vtcode_ui::tui::app::TransientEvent::Submitted(_) | vtcode_ui::tui::app::TransientEvent::Cancelled,
        ) => {
            if is_quit_dialog_answer(event) {
                state.note_mid_turn_dialog_answer();
            }
            let _ = settings_events.send(event.clone());
        }
        _ => {}
    })
}

/// Resolve the interactive surface.
///
/// Screen-reader mode always selects the inline surface: output then stays in
/// terminal scrollback instead of being hidden by the alternate screen, which
/// most screen-reader virtual buffers cannot read. Without screen-reader mode
/// the explicit Codex `tui.alternate_screen` wins, then `agent.ui_surface`.
fn resolve_surface_preference(
    screen_reader_mode: bool,
    alternate_screen: Option<vtcode_core::config::TuiAlternateScreen>,
    fallback: vtcode_ui::tui::app::SessionSurface,
) -> vtcode_ui::tui::app::SessionSurface {
    use vtcode_core::config::TuiAlternateScreen;
    use vtcode_ui::tui::app::SessionSurface;

    if screen_reader_mode {
        return SessionSurface::Inline;
    }
    alternate_screen
        .map(|mode| match mode {
            TuiAlternateScreen::Always => SessionSurface::Alternate,
            TuiAlternateScreen::Never | TuiAlternateScreen::Unknown => SessionSurface::Inline,
        })
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_core::config::TuiAlternateScreen;
    use vtcode_ui::tui::app::SessionSurface;

    /// Screen-reader mode outranks both explicit surface switches: a Codex
    /// sidecar config that forces the alternate screen must not hide the
    /// transcript from assistive technology.
    #[test]
    fn screen_reader_mode_forces_the_inline_surface() {
        assert_eq!(
            resolve_surface_preference(true, Some(TuiAlternateScreen::Always), SessionSurface::Alternate),
            SessionSurface::Inline
        );
        assert_eq!(resolve_surface_preference(true, None, SessionSurface::Alternate), SessionSurface::Inline);
    }

    /// Without screen-reader mode the old precedence is unchanged. Distinct
    /// inputs prove both branches instead of repeating an identical case.
    #[test]
    fn surface_precedence_is_unchanged_without_screen_reader_mode() {
        assert_eq!(
            resolve_surface_preference(false, Some(TuiAlternateScreen::Always), SessionSurface::Inline),
            SessionSurface::Alternate
        );
        assert_eq!(
            resolve_surface_preference(false, Some(TuiAlternateScreen::Never), SessionSurface::Alternate),
            SessionSurface::Inline
        );
        assert_eq!(resolve_surface_preference(false, None, SessionSurface::Alternate), SessionSurface::Alternate);
    }

    /// Structural ratchet (blog "anything you can count"): the shell paint
    /// path must never reintroduce heavy init before first paint.
    #[test]
    fn shell_module_avoids_heavy_init_before_paint() {
        // Scan production code only: the ratchet list itself mentions the
        // forbidden symbols, so strip the tests module before matching.
        let src = include_str!("shell.rs");
        let production = src.split("#[cfg(test)]").next().unwrap_or(src);
        for forbidden in [
            "ToolRegistry::new",
            "ToolRegistry::new_for_first_paint",
            "discover_controller_subagents",
            "create_provider_client",
            "build_conversation_history_from_resume",
            "hydrate_session_runtime",
            "load_user_config",
        ] {
            assert!(
                !production.contains(forbidden),
                "initialize_session_shell must not call {before} before first paint",
                before = forbidden
            );
        }
        assert!(production.contains("spawn_session_with_options"), "shell module must own the typeable spawn");
    }
}
