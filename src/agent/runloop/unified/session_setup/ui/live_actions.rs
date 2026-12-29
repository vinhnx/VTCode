//! Runs clicked actions beside the interaction loop, so a running turn never
//! delays them.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinSet;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::tools::exec_session::BackgroundShortcutResult;
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle, SharedToolDisplayMode};
use vtcode_ui::tui::app::{ExecSessionAction, InlineHandle};

use crate::agent::runloop::slash_commands::{LiveSlashCommand, SubprocessManagerAction};
use crate::agent::runloop::unified::inline_events::{exec_session_actions, review_evidence};
use crate::agent::runloop::unified::session_settings::{
    SharedSettingsSnapshot, read_settings_snapshot, tool_display_mode_notice,
};
use crate::agent::runloop::unified::session_setup::refresh_local_agents;
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::stop_requests::{StopHandleSlot, host_exec_registry, host_goal_handles};
use crate::agent::runloop::unified::text_editor::{edit_draft, open_tool_output, scroll_tool_output};
use crate::agent::runloop::unified::turn::session::slash_commands::{
    clear_screen, close_agent, run_subprocess_action, show_agents_drawer,
};

/// One click that needs nothing from the interaction loop.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LiveAction {
    ExecSession { id: String, action: ExecSessionAction },
    ForceCancel,
    ReportBackground(BackgroundShortcutResult),
    Subprocess(SubprocessManagerAction),
    Slash(LiveSlashCommand),
    OpenToolOutput(String),
    ScrollToolOutput(String),
    EditDraft(String),
    ReviewEvidence(String),
    ToggleToolDisplayMode,
    Notice(&'static str),
}

#[derive(Clone)]
pub(super) struct LiveActionContext {
    pub(super) handle: InlineHandle,
    pub(super) state: Arc<CtrlCState>,
    pub(super) handles: Option<StopHandleSlot>,
    pub(super) settings: SharedSettingsSnapshot,
    pub(super) workspace: PathBuf,
    pub(super) display_mode: SharedToolDisplayMode,
}

/// Serve actions until the TUI goes away. Each runs in its own task: an editor
/// that stays open must not hold up the next click.
pub(super) async fn run(mut actions: UnboundedReceiver<LiveAction>, context: LiveActionContext) {
    let mut running = JoinSet::new();
    loop {
        tokio::select! {
            action = actions.recv() => {
                let Some(action) = action else { return };
                running.spawn(context.clone().perform(action));
            }
            Some(finished) = running.join_next() => {
                if let Err(error) = finished {
                    tracing::warn!(%error, "A clicked action ended abnormally");
                }
            }
        }
    }
}

impl LiveActionContext {
    async fn perform(self, action: LiveAction) {
        let mut renderer = AnsiRenderer::with_inline_ui_aside(self.handle.clone());
        if let Err(error) = self.dispatch(action, &mut renderer).await {
            let _ = renderer.line(MessageStyle::Error, &format!("{error:#}"));
        }
    }

    async fn dispatch(&self, action: LiveAction, renderer: &mut AnsiRenderer) -> Result<()> {
        let handle = &self.handle;
        match action {
            LiveAction::ExecSession { id, action } => {
                let registry = self.registry();
                let exec_sessions = registry.as_ref().map(ToolRegistry::exec_session_manager);
                exec_session_actions::run(renderer, handle, exec_sessions.as_ref(), &id, action).await?;
                // The row shows the result now, not at the next periodic refresh.
                if let (Some(registry), Some(exec_sessions)) = (registry, exec_sessions) {
                    refresh_local_agents(handle, registry.subagent_controller().as_ref(), exec_sessions).await?;
                }
                Ok(())
            }
            LiveAction::ForceCancel => {
                let registry = self.registry();
                exec_session_actions::force_cancel(renderer, registry.as_ref(), None, self.state.is_force_kill()).await
            }
            LiveAction::ReportBackground(result) => {
                exec_session_actions::show_background_result(renderer, handle, result)
            }
            LiveAction::Subprocess(action) => self.subprocess(renderer, action).await,
            LiveAction::Slash(LiveSlashCommand::Subprocess(action)) => self.subprocess(renderer, action).await,
            LiveAction::Slash(LiveSlashCommand::Clear) => clear_screen(renderer),
            LiveAction::Slash(LiveSlashCommand::Jobs) => {
                if let Some(registry) = self.ready_registry(renderer)? {
                    show_agents_drawer(handle, &registry).await;
                }
                Ok(())
            }
            LiveAction::Slash(LiveSlashCommand::CloseAgent { id }) => match self.ready_registry(renderer)? {
                Some(registry) => close_agent(renderer, handle, &registry, &id).await,
                None => Ok(()),
            },
            LiveAction::OpenToolOutput(text) => {
                open_tool_output(renderer, handle, self.config().as_deref(), &self.workspace, &text).await
            }
            LiveAction::ScrollToolOutput(text) => {
                scroll_tool_output(renderer, handle, self.config().as_deref(), text).await
            }
            LiveAction::EditDraft(draft) => {
                edit_draft(renderer, handle, self.config().as_deref(), &self.workspace, &draft).await
            }
            LiveAction::ReviewEvidence(reference) => {
                let emitter = self
                    .handles
                    .as_ref()
                    .and_then(host_goal_handles)
                    .and_then(|handles| handles.emitter);
                review_evidence(renderer, handle, emitter.as_ref(), &reference).await
            }
            LiveAction::ToggleToolDisplayMode => {
                renderer.line(MessageStyle::Status, tool_display_mode_notice(self.display_mode.toggle()))
            }
            LiveAction::Notice(text) => renderer.line(MessageStyle::Info, text),
        }
    }

    async fn subprocess(&self, renderer: &mut AnsiRenderer, action: SubprocessManagerAction) -> Result<()> {
        let Some(registry) = self.ready_registry(renderer)? else {
            return Ok(());
        };
        run_subprocess_action(renderer, &self.handle, &registry, action).await?;
        Ok(())
    }

    fn registry(&self) -> Option<ToolRegistry> {
        self.handles.as_ref().and_then(host_exec_registry)
    }

    /// The registry, or a notice that the session is still starting.
    fn ready_registry(&self, renderer: &mut AnsiRenderer) -> Result<Option<ToolRegistry>> {
        let registry = self.registry();
        if registry.is_none() {
            renderer.line(MessageStyle::Info, "The session is still starting. Try again in a moment.")?;
        }
        Ok(registry)
    }

    fn config(&self) -> Option<Arc<VTCodeConfig>> {
        read_settings_snapshot(&self.settings).vt_cfg
    }
}

#[cfg(test)]
mod tests;
