pub(crate) use super::{SlashCommandContext, SlashCommandControl};

#[path = "activation.rs"]
mod activation;
#[path = "agents.rs"]
mod agents;
#[path = "approvals.rs"]
mod approvals;
#[path = "apps.rs"]
mod apps;
#[path = "compact.rs"]
mod compact;
#[path = "config_toml.rs"]
mod config_toml;
#[path = "control.rs"]
mod control;
#[path = "desktop.rs"]
mod desktop;
#[path = "diagnostics.rs"]
mod diagnostics;
#[path = "fast.rs"]
mod fast;
#[path = "goal.rs"]
mod goal;
#[path = "interactive.rs"]
mod interactive;
#[path = "local_server.rs"]
mod local_server;
#[path = "log_viewer.rs"]
mod log_viewer;
#[path = "mcp.rs"]
mod mcp;
#[path = "oauth/mod.rs"]
mod oauth;
#[path = "persistent.rs"]
mod persistent;
#[path = "planning.rs"]
mod planning;
#[path = "plugins.rs"]
mod plugins;
#[path = "rewind.rs"]
mod rewind;
#[path = "share_log.rs"]
mod share_log;
#[path = "skills/mod.rs"]
mod skills;
#[path = "ui.rs"]
pub mod ui;
#[path = "update.rs"]
mod update;
#[path = "webmcp.rs"]
mod webmcp;
#[path = "workspace.rs"]
mod workspace;

pub(crate) use agents::{close_agent, run_subprocess_action, show_agents_drawer};
pub(super) use agents::{handle_manage_agents, handle_manage_subprocesses};
pub(super) use approvals::handle_manage_approvals;
pub(super) use apps::{handle_new_session, handle_open_docs, handle_open_donate_links, handle_open_feedback};
pub(super) use compact::handle_compact_conversation;
pub(crate) use control::clear_screen;
pub(super) use control::{
    handle_clear_conversation, handle_clear_screen, handle_copy_latest_assistant_reply, handle_exit,
    handle_export_transcript, handle_notify, handle_show_permissions, handle_show_settings,
    handle_show_settings_at_path, handle_show_settings_reset, handle_show_transcript_stats, handle_stop_agent,
    show_settings_at_path_from_context,
};
pub(super) use desktop::handle_open_desktop;
pub(super) use diagnostics::{
    handle_run_checkup, handle_run_instruction_audit, handle_show_memory_config, handle_show_splash,
    handle_show_status, handle_start_checkup_interactive, handle_start_terminal_setup,
};
// Re-exported at the `slash_commands` level so sibling command modules (compact,
// config_toml, the future checkup flow, etc.) share one tested
// load -> mutate -> save -> refresh persistence unit instead of re-implementing
// the ConfigManager dance inline.
#[expect(unused_imports, reason = "guard-rail for the upcoming /checkup 7-step flow")]
pub(super) use diagnostics::memory::config_persistence::persist_workspace_config_change;
pub(super) use fast::handle_toggle_fast_mode;
pub(super) use goal::handle_goal_command;
pub(crate) use goal::{
    GOAL_ACHIEVED_MARKER, GOAL_AUTO_CONTINUE_PREFIX, GOAL_BLOCKED_MARKER, GOAL_CANCEL_REPLACE_ACTION,
    GOAL_COMPLETION_CONTRACT, GOAL_CONFIRM_REPLACE_ACTION, GoalOverrideConsent, SharedGoalTracker,
    TURN_STOP_PAUSE_MESSAGE, commit_goal_command, goal_activation_for_input, goal_activation_is_current,
    goal_indicator_line, goal_prompt_activation, goal_replacement_needs_confirmation, pause_goal_at_session_end,
    pause_goal_at_turn_stop, present_goal_replacement_modal,
};
pub(super) use interactive::{handle_show_jobs_panel, handle_toggle_tasks_panel};
pub(super) use local_server::handle_manage_local_server;
pub(super) use log_viewer::handle_show_log_viewer;
pub(super) use mcp::handle_manage_mcp;
pub(super) use oauth::{
    handle_oauth_login, handle_oauth_logout, handle_refresh_oauth, handle_show_auth_status,
    handle_start_oauth_provider_picker,
};
pub(super) use persistent::handle_toggle_persistent_mode;
pub(super) use planning::handle_toggle_planning_workflow;
pub(super) use plugins::handle_manage_plugins;
pub(super) use rewind::{handle_open_rewind_picker, handle_redo, handle_rewind_latest, handle_rewind_to_turn};
pub(super) use share_log::handle_share_log;
pub(super) use skills::handle_manage_skills;
pub(super) use ui::{
    handle_code_theme_changed, handle_select_primary_agent_from_slash, handle_start_code_theme_palette,
    handle_start_file_browser, handle_start_history_picker, handle_start_mode_palette, handle_start_model_selection,
    handle_start_session_palette, handle_start_statusline_setup, handle_start_terminal_title_setup,
    handle_start_theme_palette, handle_theme_changed,
};
pub(super) use update::handle_update;
pub(super) use webmcp::{handle_show_webmcp_help, handle_show_webmcp_status, handle_start_webmcp, handle_stop_webmcp};
pub(super) use workspace::handle_initialize_workspace;
