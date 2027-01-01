use std::future::Future;
use std::pin::Pin;

use anyhow::Result;
use vtcode_core::hooks::SessionEndReason;

pub(crate) use crate::agent::runloop::slash_commands::SlashCommandOutcome;
use crate::agent::runloop::slash_commands::render_help;
use crate::agent::runloop::unified::turn::Session;

mod activation;
mod agents;
mod approvals;
mod apps;
mod compact;
mod config_toml;
mod control;
mod desktop;
mod diagnostics;
mod explain;
mod fast;
mod goal;
mod interactive;
mod local_server;
mod log_viewer;
mod mcp;
mod oauth;
mod persistent;
mod planning;
mod plugins;
mod rewind;
pub(crate) mod secrets;
mod share_log;
mod skills;
mod ui;
mod update;
mod webmcp;
mod workspace;

pub(crate) use agents::{close_agent, run_subprocess_action, show_agents_drawer};
use agents::{handle_manage_agents, handle_manage_subprocesses};
use approvals::handle_manage_approvals;
use apps::{handle_new_session, handle_open_docs, handle_open_donate_links, handle_open_feedback};
use compact::handle_compact_conversation;
pub(crate) use control::clear_screen;
use control::{
    handle_clear_conversation, handle_clear_screen, handle_copy_latest_assistant_reply, handle_exit,
    handle_export_transcript, handle_notify, handle_show_permissions, handle_show_settings,
    handle_show_settings_at_path, handle_show_settings_reset, handle_show_transcript_stats, handle_stop_agent,
    show_settings_at_path_from_context,
};
use desktop::handle_open_desktop;
use diagnostics::{
    handle_run_checkup, handle_run_instruction_audit, handle_show_memory_config, handle_show_splash,
    handle_show_status, handle_start_checkup_interactive, handle_terminal_setup,
};
use fast::handle_toggle_fast_mode;
use goal::handle_goal_command;
pub(crate) use goal::{
    GOAL_ACHIEVED_MARKER, GOAL_AUTO_CONTINUE_PREFIX, GOAL_BLOCKED_MARKER, GOAL_CANCEL_REPLACE_ACTION,
    GOAL_COMPLETION_CONTRACT, GOAL_CONFIRM_REPLACE_ACTION, GoalOverrideConsent, SharedGoalTracker,
    TURN_STOP_PAUSE_MESSAGE, commit_goal_command, goal_activation_for_input, goal_activation_is_current,
    goal_indicator_line, goal_prompt_activation, goal_replacement_needs_confirmation, pause_goal_at_session_end,
    pause_goal_at_turn_stop, present_goal_replacement_modal,
};
use interactive::{handle_show_jobs_panel, handle_toggle_tasks_panel};
use local_server::handle_manage_local_server;
use log_viewer::handle_show_log_viewer;
use mcp::handle_manage_mcp;
use oauth::{handle_oauth, handle_show_auth_status};
use persistent::handle_toggle_persistent_mode;
use plugins::handle_manage_plugins;
use rewind::{handle_open_rewind_picker, handle_redo, handle_rewind_latest, handle_rewind_to_turn};
use share_log::handle_share_log;
use skills::handle_manage_skills;
use ui::{
    handle_code_theme_changed, handle_select_primary_agent_from_slash, handle_select_theme,
    handle_start_code_theme_palette, handle_start_file_browser, handle_start_history_picker, handle_start_mode_palette,
    handle_start_model_selection, handle_start_session_palette, handle_start_statusline_setup,
    handle_start_terminal_title_setup, handle_start_theme_palette,
};
use update::handle_update;
use webmcp::{handle_show_webmcp_help, handle_show_webmcp_status, handle_start_webmcp, handle_stop_webmcp};
use workspace::handle_initialize_workspace;

pub(crate) enum SlashCommandControl {
    Continue,
    BackgroundCompletionHandled { completion_identity: String },
    SubmitPrompt(String),
    ReplaceInput(String),
    BreakWithReason(SessionEndReason),
    SelectAgent(String),
}

/// Routes a slash-command outcome.
///
/// The routing chain recurses (e.g. `ManageSkills` → built-in command skills →
/// `handle_outcome`), so the recursive edge is boxed here at the definition
/// instead of requiring each call site to remember to `Box::pin`.
pub(crate) fn handle_outcome<'a>(
    outcome: SlashCommandOutcome,
    s: &'a mut Session<'_>,
) -> Pin<Box<dyn Future<Output = Result<SlashCommandControl>> + Send + 'a>> {
    Box::pin(route_outcome(outcome, s))
}

async fn route_outcome(outcome: SlashCommandOutcome, s: &mut Session<'_>) -> Result<SlashCommandControl> {
    match outcome {
        SlashCommandOutcome::SubmitPrompt { prompt } => Ok(SlashCommandControl::SubmitPrompt(prompt)),
        SlashCommandOutcome::ReplaceInput { content } => Ok(SlashCommandControl::ReplaceInput(content)),
        SlashCommandOutcome::Handled => Ok(SlashCommandControl::Continue),
        SlashCommandOutcome::SelectTheme { id } => handle_select_theme(s, &id).await,
        SlashCommandOutcome::CodeThemeChanged(choice) => handle_code_theme_changed(s, choice),
        SlashCommandOutcome::StartCodeThemePalette => handle_start_code_theme_palette(s),
        SlashCommandOutcome::StartThemePalette => handle_start_theme_palette(s),
        SlashCommandOutcome::StartSessionPalette { mode, limit, show_all } => {
            handle_start_session_palette(s, mode, limit, show_all).await
        }
        SlashCommandOutcome::StartHistoryPicker => handle_start_history_picker(s).await,
        SlashCommandOutcome::StartFileBrowser { initial_filter } => handle_start_file_browser(s, initial_filter).await,
        SlashCommandOutcome::StartStatuslineSetup => handle_start_statusline_setup(s).await,
        SlashCommandOutcome::StartTerminalTitleSetup => handle_start_terminal_title_setup(s).await,
        SlashCommandOutcome::StartModelSelection => handle_start_model_selection(s).await,
        SlashCommandOutcome::ToggleFastMode { enable } => handle_toggle_fast_mode(s, enable).await,
        SlashCommandOutcome::TogglePersistentMode { enable } => handle_toggle_persistent_mode(s, enable).await,
        SlashCommandOutcome::StartModePalette => handle_start_mode_palette(s).await,
        SlashCommandOutcome::SelectPrimaryAgent { name } => handle_select_primary_agent_from_slash(&name).await,
        SlashCommandOutcome::InitializeWorkspace { force } => handle_initialize_workspace(s, force).await,
        SlashCommandOutcome::ShowSettings => handle_show_settings(s).await,
        SlashCommandOutcome::ShowSettingsReset => handle_show_settings_reset(s).await,
        SlashCommandOutcome::ShowSettingsAtPath { path } => handle_show_settings_at_path(s, Some(&path)).await,
        SlashCommandOutcome::ShowMemoryConfig => handle_show_memory_config(s).await,
        SlashCommandOutcome::ShowPermissions => handle_show_permissions(s).await,
        SlashCommandOutcome::ClearScreen => handle_clear_screen(s).await,
        SlashCommandOutcome::ClearConversation => handle_clear_conversation(s).await,
        SlashCommandOutcome::ShowTranscriptStats => handle_show_transcript_stats(s).await,
        SlashCommandOutcome::Explain { args } => explain::handle_explain(s, &args).await,
        SlashCommandOutcome::ExportTranscript { path } => handle_export_transcript(s, path).await,
        SlashCommandOutcome::CompactConversation { command } => handle_compact_conversation(s, command).await,
        SlashCommandOutcome::CopyLatestAssistantReply => handle_copy_latest_assistant_reply(s).await,
        SlashCommandOutcome::ToggleTasksPanel => handle_toggle_tasks_panel(s).await,
        SlashCommandOutcome::ShowJobsPanel => handle_show_jobs_panel(s).await,
        SlashCommandOutcome::ShowHelp { command } => {
            render_help(&mut s.renderer, command.as_deref(), &s.config.workspace).await?;
            Ok(SlashCommandControl::Continue)
        }
        SlashCommandOutcome::ShowStatus => handle_show_status(s).await,
        SlashCommandOutcome::ShowSplash => handle_show_splash(s).await,
        SlashCommandOutcome::ShowWebmcpStatus => handle_show_webmcp_status(s).await,
        SlashCommandOutcome::ShowWebmcpHelp => handle_show_webmcp_help(s).await,
        SlashCommandOutcome::StartWebmcp { origin, replace } => handle_start_webmcp(s, origin, replace).await,
        SlashCommandOutcome::StopWebmcp => handle_stop_webmcp(s).await,
        SlashCommandOutcome::ShowLogViewer { format, scope, save } => {
            handle_show_log_viewer(s, format, scope, save).await
        }
        SlashCommandOutcome::Notify { message } => handle_notify(s, message).await,
        SlashCommandOutcome::GoalCommand { command } => handle_goal_command(s, command).await,
        SlashCommandOutcome::StopAgent => handle_stop_agent(s).await,
        SlashCommandOutcome::ManageMcp { action } => handle_manage_mcp(s, action).await,
        SlashCommandOutcome::StartCheckupInteractive => handle_start_checkup_interactive(s).await,
        SlashCommandOutcome::RunCheckup { quick } => handle_run_checkup(s, quick).await,
        SlashCommandOutcome::AuditInstructions => handle_run_instruction_audit(s).await,
        SlashCommandOutcome::Update(action) => handle_update(s, action).await,
        SlashCommandOutcome::TerminalSetup(action) => handle_terminal_setup(s, action).await,
        SlashCommandOutcome::ManageLocalServer { action } => handle_manage_local_server(s, action).await,
        SlashCommandOutcome::ManageApprovals { action } => handle_manage_approvals(s, action).await,
        SlashCommandOutcome::NewSession => handle_new_session(s).await,
        SlashCommandOutcome::OpenDocs => handle_open_docs(s).await,
        SlashCommandOutcome::OpenDesktop => handle_open_desktop(s).await,
        SlashCommandOutcome::OpenFeedback => handle_open_feedback(s).await,
        SlashCommandOutcome::OpenDonateLinks => handle_open_donate_links(s).await,
        SlashCommandOutcome::ManageSkills { action } => handle_manage_skills(s, action).await,
        SlashCommandOutcome::ManagePlugins { action } => handle_manage_plugins(s, action).await,
        SlashCommandOutcome::ManageAgents { action } => handle_manage_agents(s, action).await,
        SlashCommandOutcome::ManageSubprocesses { action } => handle_manage_subprocesses(s, action).await,
        SlashCommandOutcome::OpenRewindPicker => handle_open_rewind_picker(s).await,
        SlashCommandOutcome::Redo => handle_redo(s).await,
        SlashCommandOutcome::RewindToTurn { turn, scope } => handle_rewind_to_turn(s, turn, scope).await,
        SlashCommandOutcome::RewindLatest { scope } => handle_rewind_latest(s, scope).await,
        SlashCommandOutcome::ShareLog { format } => handle_share_log(s, format).await,
        SlashCommandOutcome::Exit => handle_exit().await,
        SlashCommandOutcome::Plan(action) => planning::handle_plan(s, action).await,
        SlashCommandOutcome::OAuth { action, provider } => handle_oauth(s, action, provider).await,
        SlashCommandOutcome::ShowAuthStatus { provider } => handle_show_auth_status(s, provider).await,
        SlashCommandOutcome::ManageSecrets { action } => secrets::handle_manage_secrets(s, action).await,
    }
}

#[cfg(test)]
mod headless_tests;
