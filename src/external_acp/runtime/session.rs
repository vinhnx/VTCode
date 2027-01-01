//! Launching an agent and opening (or restoring) its ACP session.

use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::v1::schema::{
    AuthMethod, SessionConfigId, SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory,
    SessionConfigOptionValue, SessionModeState,
};
use anyhow::{Context, Result, anyhow, bail};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use vtcode_commons::sanitizer::sanitize_terminal_text;
use vtcode_commons::stdio_transport::RpcError;
use vtcode_config::AgentExternalAcpConfig;
use vtcode_core::exec::events::ThreadEvent;

use super::handler::{PermissionPrompter, RuntimeHandler};
use crate::external_acp::client::{ExternalAcpClient, SessionRoots, Unadvertised};
use crate::external_acp::connection::{AUTH_REQUIRED, AcpConnection, AgentLaunch, StdioConnection, spawn_agent};
use crate::external_acp::permissions::PermissionGate;
use crate::external_acp::preset::{PresetSpec, PresetStatus, SpawnOptions, derive_spawn_args};
use crate::external_acp::router::spawn_router;

const LOG_TARGET: &str = "vtcode.external_acp.runtime";
const AUTH_METHOD_NAME_MAX_CHARS: usize = 60;

/// How an existing agent session was reattached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SessionOrigin {
    New,
    /// `session/resume`: the agent kept its context; nothing was replayed.
    Resumed,
    /// `session/load`: the agent replayed history (hidden; VT Code shows its
    /// own archive instead).
    Loaded,
    /// Restoring failed; a new session was opened. The agent does not see the
    /// earlier turns.
    Replaced {
        reason: String,
    },
}

/// A running agent process with one open ACP session.
pub(super) struct AgentSession {
    pub(super) client: ExternalAcpClient,
    pub(super) handler: Arc<RuntimeHandler>,
    pub(super) events: mpsc::UnboundedReceiver<ThreadEvent>,
    pub(super) session_id: String,
    pub(super) origin: SessionOrigin,
    deadline: Duration,
    /// Notes for the user about how the agent was launched (for example an
    /// unavailable sandbox). The caller shows them on its own surface.
    pub(super) launch_notices: Vec<String>,
    /// Configured model (`agent.external_acp.model`), applied through the
    /// agent's model session config option when it advertises one.
    configured_model: Option<String>,
    _router: RouterTask,
}

/// The router task, aborted when dropped. The router holds a connection
/// handle; stopping it lets the transport drop, which kills and reaps the
/// agent process. Owning it in a guard covers every exit, including a
/// startup future dropped mid-handshake by Ctrl+C.
struct RouterTask(JoinHandle<()>);

impl Drop for RouterTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Resolved launch inputs for a preset.
pub(super) struct LaunchPlan {
    pub(super) command: String,
    pub(super) args: Vec<String>,
    pub(super) env: Vec<(OsString, OsString)>,
    pub(super) deadline: Duration,
    /// Shown before launch when the requested sandbox cannot be applied.
    sandbox_notice: Option<String>,
    /// Trimmed configured model, when the user set one.
    configured_model: Option<String>,
}

impl LaunchPlan {
    /// Resolve the command, arguments and child environment. Fails for
    /// deferred presets and invalid `env` entries before anything is spawned.
    pub(super) fn resolve(
        preset: &PresetSpec,
        settings: &AgentExternalAcpConfig,
        parent_env: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Result<Self> {
        if let PresetStatus::Deferred { reason } = preset.status {
            bail!("The `{}` external agent is not available yet: {reason}.", preset.id);
        }
        let command = settings
            .command
            .as_deref()
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .unwrap_or(preset.default_command)
            .to_string();
        let args = derive_spawn_args(
            preset,
            &SpawnOptions {
                args_override: settings.args.as_deref(),
                sandbox: settings.sandbox,
                reasoning_effort: settings.reasoning_effort.as_deref(),
                model: settings.model.as_deref(),
                // VT Code's MCP servers are not forwarded to external agents
                // in v1, so no HTTP MCP session isolation is needed.
                has_http_mcp: false,
            },
        );
        let mut env = preset.child_env(parent_env);
        for (name, value) in &settings.env {
            validate_env_entry(name, value)?;
            let name = OsString::from(name);
            env.retain(|(existing, _)| existing != &name);
            env.push((name, OsString::from(value)));
        }
        Ok(Self {
            command,
            args,
            env,
            deadline: Duration::from_secs(settings.startup_timeout_secs.max(1)),
            sandbox_notice: preset.sandbox_notice(settings.sandbox),
            configured_model: settings
                .model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(ToString::to_string),
        })
    }
}

fn validate_env_entry(name: &str, value: &str) -> Result<()> {
    if name.is_empty() || name.contains(['=', '\0']) {
        bail!("`agent.external_acp.env` has an invalid variable name {name:?}");
    }
    if value.contains('\0') {
        // The value is never echoed: it may be a secret.
        bail!("`agent.external_acp.env.{name}` contains a NUL byte");
    }
    Ok(())
}

/// The model selector that must change to reach `configured`, if any: a
/// select option categorized as model (or with id `model`) whose current
/// value differs from the configured model.
pub(super) fn model_option_to_apply(options: &[SessionConfigOption], configured: &str) -> Option<SessionConfigId> {
    options.iter().find_map(|option| {
        let is_model_selector =
            matches!(option.category, Some(SessionConfigOptionCategory::Model)) || option.id.0.as_ref() == "model";
        if !is_model_selector {
            return None;
        }
        match &option.kind {
            SessionConfigKind::Select(select) if select.current_value.0.as_ref() != configured => {
                Some(option.id.clone())
            }
            _ => None,
        }
    })
}

impl AgentSession {
    /// Spawn the agent and complete the ACP handshake.
    pub(super) async fn launch(
        preset: &'static PresetSpec,
        plan: LaunchPlan,
        workspace: &Path,
        prompter: Option<PermissionPrompter>,
    ) -> Result<Self> {
        let transport = spawn_agent(AgentLaunch {
            command: &plan.command,
            args: &plan.args,
            cwd: workspace,
            env: plan.env,
            rpc_timeout: plan.deadline,
        })?;
        let (connection, inbound) = StdioConnection::attach(transport);
        let connection: Arc<dyn AcpConnection> = connection;
        let (sink, events) = mpsc::unbounded_channel();
        let handler = Arc::new(RuntimeHandler::new(preset.display_name, sink, prompter));
        let permissions = Arc::new(PermissionGate::default());
        let router =
            RouterTask(spawn_router(inbound, Arc::clone(&connection), handler.clone(), Arc::clone(&permissions)));
        let client = ExternalAcpClient::initialize(connection, preset, permissions, plan.deadline)
            .await
            .map_err(|error| explain_agent_error(preset, &[], error))?;
        Ok(Self {
            client,
            handler,
            events,
            session_id: String::new(),
            origin: SessionOrigin::New,
            deadline: plan.deadline,
            launch_notices: plan.sandbox_notice.into_iter().collect(),
            configured_model: plan.configured_model,
            _router: router,
        })
    }

    /// Open the session: restore `restore_id` when given (resume, then load),
    /// otherwise, or when restoring fails, start a new one.
    pub(super) async fn open(&mut self, roots: &SessionRoots, restore_id: Option<&str>) -> Result<()> {
        let preset = self.client.preset();
        let mut restore_failure = None;
        if let Some(restore_id) = restore_id {
            match self.restore(roots, restore_id).await {
                Ok(origin) => {
                    self.session_id = restore_id.to_string();
                    self.origin = origin;
                    return Ok(());
                }
                Err(error) => {
                    self.handler.clear_active_session();
                    restore_failure = Some(format!("{error:#}"));
                }
            }
        }
        let response = self
            .client
            .new_session(roots, self.deadline)
            .await
            .map_err(|error| explain_agent_error(preset, &self.client.agent().auth_methods, error))?;
        self.session_id = response.session_id.to_string();
        self.handler.set_active_session(&self.session_id);
        self.apply_configured_model(&self.session_id.clone(), response.config_options.as_deref())
            .await?;
        self.seed(response.modes, response.config_options);
        self.origin = match restore_failure {
            Some(reason) => SessionOrigin::Replaced { reason },
            None => SessionOrigin::New,
        };
        Ok(())
    }

    async fn restore(&mut self, roots: &SessionRoots, session_id: &str) -> Result<SessionOrigin> {
        self.handler.set_active_session(session_id);
        let resume_error = match self.client.resume_session(session_id, roots, self.deadline).await {
            Ok(response) => {
                self.apply_configured_model(session_id, response.config_options.as_deref())
                    .await?;
                self.seed(response.modes, response.config_options);
                return Ok(SessionOrigin::Resumed);
            }
            Err(error) => error,
        };
        if !is_unadvertised(&resume_error) {
            tracing::debug!(target: LOG_TARGET, error = %format!("{resume_error:#}"), "session/resume failed; trying session/load");
        }
        self.handler.set_suppress_transcript(true);
        // Returns after the replayed updates were mapped (and dropped).
        let loaded = self.client.load_session(session_id, roots).await;
        self.handler.set_suppress_transcript(false);
        match loaded {
            Ok(response) => {
                self.apply_configured_model(session_id, response.config_options.as_deref())
                    .await?;
                self.seed(response.modes, response.config_options);
                Ok(SessionOrigin::Loaded)
            }
            // Without `session/load`, the resume failure is the real reason.
            Err(load_error) if is_unadvertised(&load_error) => {
                if is_unadvertised(&resume_error) {
                    Err(anyhow!(
                        "{} supports neither session/resume nor session/load",
                        self.client.preset().display_name
                    ))
                } else {
                    Err(resume_error)
                }
            }
            Err(load_error) => Err(load_error),
        }
    }

    fn seed(&self, modes: Option<SessionModeState>, config_options: Option<Vec<SessionConfigOption>>) {
        let current_mode = modes.map(|modes| modes.current_mode_id.to_string());
        self.handler.seed_session_state(current_mode, config_options);
    }

    /// Apply the configured model through the agent's model session config
    /// option, when the agent advertises one whose value differs. A
    /// rejected configured model fails session opening instead of silently
    /// running a different model than the user configured.
    async fn apply_configured_model(&self, session_id: &str, options: Option<&[SessionConfigOption]>) -> Result<()> {
        let (Some(model), Some(options)) = (self.configured_model.as_deref(), options) else {
            return Ok(());
        };
        let Some(config_id) = model_option_to_apply(options, model) else {
            return Ok(());
        };
        let response = self
            .client
            .set_config_option(
                session_id,
                config_id,
                SessionConfigOptionValue::value_id(model.to_string()),
                self.deadline,
            )
            .await
            .with_context(|| format!("{} rejected configured model `{model}`", self.client.preset().display_name))?;
        self.seed(None, Some(response.config_options));
        Ok(())
    }

    /// Close the session when the agent supports it. Dropping the session
    /// afterwards kills and reaps the agent process either way.
    pub(super) async fn close(self) {
        if self.session_id.is_empty() {
            return;
        }
        if let Err(error) = self.client.close_session(&self.session_id, self.deadline).await
            && !is_unadvertised(&error)
        {
            tracing::debug!(target: LOG_TARGET, error = %format!("{error:#}"), "session/close failed");
        }
    }
}

fn is_unadvertised(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.downcast_ref::<Unadvertised>().is_some())
}

/// Turn an agent error into user guidance: authentication failures point at
/// the vendor's own login command. VT Code never handles vendor credentials.
#[must_use]
pub(super) fn explain_agent_error(
    preset: &PresetSpec,
    auth_methods: &[AuthMethod],
    error: anyhow::Error,
) -> anyhow::Error {
    let auth_required = error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<RpcError>())
        .any(|rpc| rpc.code() == Some(AUTH_REQUIRED));
    if !auth_required {
        return error;
    }
    let mut hint = format!("{} needs you to sign in: {}, then try again", preset.display_name, preset.login_hint);
    // Names only: VT Code never runs an agent's advertised login command.
    let offered: Vec<String> = auth_methods
        .iter()
        .map(|method| sanitize_terminal_text(method.name(), AUTH_METHOD_NAME_MAX_CHARS))
        .filter(|name| !name.trim().is_empty())
        .collect();
    if !offered.is_empty() {
        hint.push_str(&format!(" (sign-in options it offers: {})", offered.join(", ")));
    }
    error.context(hint)
}
