use super::*;
use crate::agent::runloop::unified::stop_requests;
use crate::agent::runloop::unified::turn::tool_outcomes::handlers::computer_use::pane;

mod config;
mod lifecycle;
mod output;
mod sessions;
mod steer;
mod system;
mod turns;
pub(super) use lifecycle::shutdown_current_session;
#[cfg(test)]
pub(super) use lifecycle::signal_runloop_stop_with_timeout;
use lifecycle::*;
use steer::handle_turn_steer;

mod helpers;
use helpers::CANCEL_REFIRE_DELAY;
pub(super) use helpers::join_host_command_bridge;
use helpers::session_summary;
pub(super) use helpers::{
    ensure_no_active_turn, handle_request, parse_params, protocol_interaction_kind, resolve_review_scope,
    send_notification,
};

pub(super) async fn handle_request_inner(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    use protocol::method;

    if request.method == method::INITIALIZE {
        let params: protocol::InitializeParams = parse_params(&request.params)?;
        let selected = params.protocol.negotiate_range(protocol::SUPPORTED_PROTOCOLS)?;
        let result = protocol::InitializeResult {
            protocol: selected,
            workspace: context.workspace.to_string_lossy().into_owned(),
            server_version: env!("CARGO_PKG_VERSION").to_string(),
            slash_commands: vtcode_skills::command_slash::visible_commands_for_desktop()
                .into_iter()
                .map(|command| protocol::SlashCommandInfo {
                    name: command.name.to_string(),
                    description: command.description.to_string(),
                    aliases: command.aliases.iter().map(ToString::to_string).collect(),
                })
                .collect(),
        };
        pane::link::attach(
            params
                .browser
                .then(|| browser_link::spawn_browser_link(&context.state, context.notifications.clone())),
        );
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.client_protocol = Some(selected);
        drop(state);
        return Ok((serde_json::to_value(result)?, false));
    }

    if request.method == method::SHUTDOWN {
        shutdown_current_session(context, true).await?;
        return Ok((json!({ "shutdown": true }), true));
    }

    if !context.state.lock().await.initialized {
        bail!("desktop/initialize must be the first request");
    }

    match request.method.as_str() {
        method::WORKSPACE_REVIEW
        | method::WORKSPACE_REVIEW_REFS
        | method::DIAGNOSTICS_CHECKUP
        | method::DIAGNOSTICS_APPLY
        | method::WEBMCP_STATUS
        | method::WEBMCP_PAIR
        | method::WEBMCP_STOP
        | method::UPDATE_STATUS
        | method::UPDATE_CHECK
        | method::UPDATE_INSTALL
        | method::UPDATE_ACKNOWLEDGE => system::handle_system_method(context, request).await,
        method::CONFIG_DISCOVER
        | method::CONFIG_SETTINGS_READ
        | method::CONFIG_SETTINGS_WRITE
        | method::WORKSPACE_TRUST_UPDATE
        | method::CONFIG_OPEN_FILE
        | method::CONFIG_MODELS
        | method::CONFIG_SELECT
        | method::CONFIG_SECRET_STORE
        | method::COMPOSER_RESOURCES
        | method::CONFIG_OPTIONS
        | method::CONFIG_THEME => config::handle_config_method(context, request).await,
        method::SESSION_LIST
        | method::SESSION_CREATE
        | method::SESSION_LOAD
        | method::SESSION_HISTORY
        | method::SUBAGENT_HISTORY
        | method::SUBAGENT_MESSAGE
        | method::TASK_STOP
        | method::MCP_APP_READ
        | method::COMPUTER_PREVIEW_READ
        | method::SESSION_CLOSE => sessions::handle_sessions_method(context, request).await,
        method::SESSION_QUIT_ASSESSMENT => turns::handle_turns_method(context, request).await,
        method::TURN_SUBMIT
        | method::TURN_QUEUE_EDIT
        | method::TURN_CANCEL
        | method::EXEC_FORCE_CANCEL
        | method::EXEC_BACKGROUND
        | method::TURN_QUEUE_TAKE_LATEST
        | method::TURN_QUEUE_REMOVE
        | method::TURN_QUEUE_CLEAR
        | method::TURN_QUEUE_RESUME
        | method::INTERACTION_RESPOND => turns::handle_turns_method(context, request).await,
        method::SESSION_OUTPUT_READ => output::read(context, request).await,
        method::TURN_STEER => {
            let params: protocol::TurnSteerParams = parse_params(&request.params)?;
            let result = handle_turn_steer(context, params).await?;
            Ok((result, false))
        }
        method::BROWSER_RESPOND => {
            browser_link::accept_reply(context, parse_params(&request.params)?).await?;
            Ok((json!({ "accepted": true }), false))
        }
        method::GOAL_EXECUTE => goal::handle_goal_execute(context, request).await,
        method::TURN_UNDO => turn_undo::handle_undo_turn(context, request).await,
        method::STORAGE_SUMMARY | method::SESSION_DELETE | method::WORKTREE_LIST | method::WORKTREE_REMOVE => {
            storage::handle_storage_request(context, request).await
        }
        method::SESSION_RECENT_PROMPTS => recent_prompts::handle_recent_prompts_request(context, request).await,
        _ => bail!("unknown desktop method"),
    }
}
