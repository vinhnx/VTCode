use std::sync::Arc;

use tokio::sync::mpsc;
use vtcode_core::config::types::AgentConfig;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, TransientEvent, TransientSubmission};

use crate::agent::runloop::model_picker::{ModelPickerProgress, ModelPickerStart, ModelPickerState};
use crate::agent::runloop::unified::session_settings::{
    SessionSettingsControl, SettingsSnapshot, SharedSettingsSnapshot, publish_settings_if_changed,
    read_settings_snapshot,
};

use crate::agent::runloop::unified::state::CtrlCState;

use super::active_goal::BusyGoal;
use super::active_quit::BusyQuit;
use super::active_url::BusyUrl;

enum Picker {
    Model(Box<ModelPickerState>),
}

pub(super) async fn run(
    mut events: mpsc::UnboundedReceiver<InlineEvent>,
    settings: mpsc::UnboundedSender<SessionSettingsControl>,
    mut busy_goal: BusyGoal,
    mut busy_quit: BusyQuit,
    mut busy_url: BusyUrl,
    handle: InlineHandle,
    config: AgentConfig,
    settings_snapshot: SharedSettingsSnapshot,
    state: Arc<CtrlCState>,
) {
    let mut renderer = AnsiRenderer::with_inline_ui_aside(handle.clone());
    let mut picker = None;
    loop {
        state.set_settings_dialog_open(picker.is_some() || busy_goal.has_pending());
        let event = tokio::select! {
            event = events.recv() => event,
            () = busy_quit.retry() => Some(InlineEvent::Exit),
            url = busy_url.retry() => Some(InlineEvent::OpenUrl(url)),
        };
        let Some(event) = event else { return };
        if !state.is_settings_dialog_open() {
            // A prompt replaced the dialog.
            picker = None;
            busy_goal.cancel();
        }
        if busy_quit.answer(&event, &handle) || busy_url.answer(&event, &handle) {
            continue;
        }
        match event {
            InlineEvent::OpenUrl(url) => {
                if busy_url.ask(url, &mut renderer, &handle) {
                    picker = None;
                    busy_goal.cancel();
                }
            }
            InlineEvent::Exit => {
                busy_url.close(&handle);
                if busy_quit.ask(&handle).await {
                    // The dialog replaced any open settings surface.
                    picker = None;
                    busy_goal.cancel();
                }
            }
            InlineEvent::GoalCommand(input) => {
                if picker.is_some() {
                    let _ = renderer.line(MessageStyle::Error, "Complete or cancel the current settings picker first.");
                    continue;
                }
                if let Err(error) = busy_goal.handle_command(input, &mut renderer, &handle).await {
                    let _ = renderer.line(MessageStyle::Error, &format!("Could not apply goal: {error:#}"));
                }
            }
            InlineEvent::Steer(input) => {
                let command = input.text.trim();
                let (is_model, model_has_args) = match command.strip_prefix("/model") {
                    Some(rest) => (rest.is_empty() || rest.starts_with(char::is_whitespace), !rest.is_empty()),
                    None => (false, false),
                };
                if is_model {
                    if picker.is_some() || busy_goal.has_pending() {
                        let _ =
                            renderer.line(MessageStyle::Error, "Complete or cancel the current settings picker first.");
                        continue;
                    }
                    if model_has_args {
                        let _ = renderer.line(
                            MessageStyle::Info,
                            "The busy-turn model picker takes no arguments; opening the picker.",
                        );
                    }
                    // Loading the models can take a while. A prompt that opened
                    // meanwhile would be replaced and never answered, so it
                    // waits until the picker is on screen.
                    let surface = state.open_mid_turn_dialog();
                    if surface.is_none() && state.is_turn_active() {
                        let _ = renderer.line(MessageStyle::Info, "Answer the open prompt first, then run /model.");
                        continue;
                    }
                    // Read the shared snapshot at open time: it carries any
                    // idle `/model` change applied by the interaction loop, and
                    // the live config refreshed on reload, so the picker opens
                    // with current values rather than the spawn-time seed.
                    let SettingsSnapshot { provider, model, effort, vt_cfg } =
                        read_settings_snapshot(&settings_snapshot);
                    match ModelPickerState::new(
                        &mut renderer,
                        vt_cfg.as_deref().cloned(),
                        effort,
                        vt_cfg.as_ref().and_then(|cfg| cfg.provider.openai.service_tier),
                        Some(config.workspace.clone()),
                        provider,
                        model,
                    )
                    .await
                    {
                        Ok(ModelPickerStart::InProgress(state)) => picker = Some(Picker::Model(Box::new(state))),
                        Ok(ModelPickerStart::Completed { state, selection }) => {
                            publish_settings_if_changed(
                                &settings_snapshot,
                                &selection.provider,
                                &selection.model,
                                selection.reasoning,
                            );
                            let _ = settings.send(SessionSettingsControl::Model { picker: Box::new(state), selection });
                            let _ = renderer.line(MessageStyle::Info, "Model selected; pending the next request.");
                        }
                        Ok(ModelPickerStart::Exit) => {}
                        Err(error) => {
                            let _ =
                                renderer.line(MessageStyle::Error, &format!("Failed to start model picker: {error:#}"));
                        }
                    }
                }
            }
            InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(selection))) => {
                if let Err(error) = busy_goal.handle_selection(selection.clone(), &mut renderer, &handle).await {
                    let _ = renderer.line(MessageStyle::Error, &format!("Could not apply goal: {error:#}"));
                }
                match picker.take() {
                    Some(Picker::Model(mut state)) => match state.handle_list_selection(&mut renderer, selection) {
                        Ok(ModelPickerProgress::Completed(selection)) => {
                            // Publish optimistically so a second busy picker
                            // opened before the request boundary is applied is
                            // already fresh.
                            publish_settings_if_changed(
                                &settings_snapshot,
                                &selection.provider,
                                &selection.model,
                                selection.reasoning,
                            );
                            let _ = settings.send(SessionSettingsControl::Model { picker: state, selection });
                            let _ = renderer.line(MessageStyle::Info, "Model selected; pending the next request.");
                        }
                        Ok(ModelPickerProgress::ExternalPreset(preset)) => {
                            if let Err(error) = state.persist_external_preset(preset).await {
                                let _ = renderer.line(
                                    MessageStyle::Error,
                                    &format!("Could not save the external agent selection: {error:#}"),
                                );
                            }
                        }
                        Ok(ModelPickerProgress::NeedsRefresh) => {
                            if let Err(error) = state.refresh_dynamic_models(&mut renderer).await {
                                let _ = renderer
                                    .line(MessageStyle::Error, &format!("Model list refresh failed: {error:#}"));
                            }
                            picker = Some(Picker::Model(state));
                        }
                        Ok(ModelPickerProgress::InProgress) => picker = Some(Picker::Model(state)),
                        Ok(ModelPickerProgress::Cancelled) => {}
                        Err(error) => {
                            let _ = renderer.line(MessageStyle::Error, &format!("Invalid model selection: {error:#}"));
                            picker = Some(Picker::Model(state));
                        }
                    },
                    None => {}
                }
            }
            InlineEvent::Transient(TransientEvent::Cancelled) => {
                picker = None;
                busy_goal.cancel();
            }
            _ => {}
        }
    }
}
