use std::path::Path;

use anyhow::Result;
use tokio::sync::Notify;
use vtcode_auth::AuthCredentialsStoreMode;
use vtcode_commons::ui_protocol::{InlineStatus, InlineTone};
use vtcode_config::VTCodeConfig;
use vtcode_config::api_keys::CredentialSource;
use vtcode_core::config::types::AgentConfig;
use vtcode_core::llm::provider::LLMProvider;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, InlineSession, TransientEvent};

use super::{SlashCommandContext, SlashCommandControl};
use crate::agent::runloop::slash_commands::SecretCommandAction;
use crate::agent::runloop::unified::quit_guard::redeliver_quit;
use crate::agent::runloop::unified::session_setup::create_provider_client;
use crate::agent::runloop::unified::settings_interactive::secrets::SECRETS_VIEW;
use crate::agent::runloop::unified::state::CtrlCState;
pub(crate) use crate::agent::secret_store::SecretTarget;
use crate::agent::secret_store::{
    SECURE_STORAGE_LABEL, StoredKey, group_by_env_key, migrate_workspace_key, source_label,
};

pub(crate) const DELETE_CONFIRMATION: &str = "confirm";

impl SecretTarget {
    pub(crate) fn static_key_hint(&self) -> Option<&'static str> {
        if self.local {
            Some("Local provider • no key required")
        } else if self.managed_auth {
            Some("Managed authentication • use the provider's login flow")
        } else if self.env_key.is_empty() {
            Some("OAuth • use the provider's login flow")
        } else {
            None
        }
    }

    pub(crate) fn settings_add_hint(&self) -> Option<&'static str> {
        self.static_key_hint()
    }

    pub(crate) fn add_question(&self) -> String {
        let platform = self
            .provider
            .and_then(|provider| provider.platform_url())
            .map(|url| format!("Get your key at {url}."))
            .unwrap_or_else(|| format!("Get your key from the {} platform.", self.label));
        format!("Enter the {} API key ({}). {platform}", self.label, self.env_key)
    }

    pub(crate) fn delete_question(&self) -> String {
        format!("Type `{DELETE_CONFIRMATION}` to delete the stored {} API key ({}).", self.label, self.env_key)
    }

    pub(crate) fn status(&self, workspace: &Path, mode: AuthCredentialsStoreMode) -> (&'static str, &'static str) {
        let source = match self.source(workspace, mode) {
            Ok(source) => source,
            Err(_) => return ("Unavailable", "Could not read credential sources"),
        };
        match source {
            Some(source) => ("Ready", source_label(source)),
            None => ("Missing", "Not configured"),
        }
    }

    pub(crate) fn has_stored_key(&self, mode: AuthCredentialsStoreMode) -> Result<bool, String> {
        self.load_stored(mode)
            .map(|key| key.is_some())
            .map_err(|error| error.to_string())
    }
}

pub(crate) fn storage_mode(config: Option<&VTCodeConfig>) -> AuthCredentialsStoreMode {
    config.map(|cfg| cfg.agent.credential_storage_mode).unwrap_or_default()
}

pub(crate) async fn handle_manage_secrets(
    mut ctx: SlashCommandContext<'_>,
    action: SecretCommandAction,
) -> Result<SlashCommandControl> {
    match action {
        SecretCommandAction::Interactive => {
            return super::handlers::show_settings_at_path_from_context(&mut ctx, Some(SECRETS_VIEW)).await;
        }
        SecretCommandAction::List => render_secret_status_table(&mut ctx, None, None)?,
        SecretCommandAction::Status { provider, key_name } => {
            render_secret_status_table(&mut ctx, provider.as_deref(), key_name.as_deref())?;
        }
        SecretCommandAction::Add { provider, key_name } => {
            prompt_for_secret(&mut ctx, &provider, key_name.as_deref(), false).await?;
        }
        SecretCommandAction::Delete { provider, key_name } => {
            prompt_for_secret(&mut ctx, &provider, key_name.as_deref(), true).await?;
        }
        SecretCommandAction::Migrate { provider } => {
            let targets = if let Some(name) = provider {
                match SecretTarget::resolve_name(ctx.vt_cfg.as_ref(), &name, None) {
                    Ok(target) => vec![target],
                    Err(error) => {
                        ctx.renderer.line(MessageStyle::Error, &error.to_string())?;
                        return Ok(SlashCommandControl::Continue);
                    }
                }
            } else {
                SecretTarget::all(ctx.vt_cfg.as_ref())
            };
            let result = migrate_env_core(&targets, ctx.config, ctx.vt_cfg.as_ref(), ctx.provider_client);
            render_operation_result(&mut ctx, Ok(result))?;
        }
    }
    Ok(SlashCommandControl::Continue)
}

type SecretOperationResult = Result<InlineStatus, String>;

pub(crate) fn store_secret_core(
    target: &SecretTarget,
    value: &str,
    config: &mut AgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    client: &mut Box<dyn LLMProvider>,
) -> SecretOperationResult {
    if let Some(hint) = target.static_key_hint() {
        return Err(format!("{} • {hint}.", target.label));
    }
    let saved = format!("{} API key stored in {SECURE_STORAGE_LABEL}.", target.label);
    let stored = target
        .store(value, &config.workspace, storage_mode(vt_cfg))
        .map_err(|error| error.to_string())?;
    let StoredKey::Verified { workspace_entry_remains } = stored else {
        return Ok(InlineStatus::warning(format!(
            "{saved} Could not verify the stored key. The running session kept its credential."
        )));
    };

    let warning = workspace_entry_remains.then(|| format!("Could not remove {} from workspace .env.", target.env_key));
    let (running, reload_warning) = reload_active_credential(target, config, vt_cfg, client);
    Ok(operation_status(saved, running, warning.into_iter().chain(reload_warning).collect()))
}

pub(crate) fn clear_secret_core(
    target: &SecretTarget,
    confirmation: &str,
    config: &mut AgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    client: &mut Box<dyn LLMProvider>,
) -> SecretOperationResult {
    if confirmation.trim() != DELETE_CONFIRMATION {
        return Err(format!("Type `{DELETE_CONFIRMATION}` exactly to delete the {} API key.", target.label));
    }

    let mode = storage_mode(vt_cfg);
    if !target.has_stored_key(mode)? {
        return Err(format!("No stored API key found for {}.", target.label));
    }

    target.clear_stored(mode).map_err(|error| error.to_string())?;

    let deleted = format!("{} API key deleted from {SECURE_STORAGE_LABEL}.", target.label);
    let (running, warning) = reload_active_credential(target, config, vt_cfg, client);
    Ok(operation_status(deleted, running, warning.into_iter().collect()))
}

pub(crate) fn migrate_env_core(
    targets: &[SecretTarget],
    config: &mut AgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    client: &mut Box<dyn LLMProvider>,
) -> InlineStatus {
    let mode = storage_mode(vt_cfg);
    let mut migrated = Vec::new();
    let mut warnings = Vec::new();
    let mut running = None;
    for (env_key, targets) in group_by_env_key(targets) {
        let Some(migration) = migrate_workspace_key(&env_key, targets, &config.workspace, mode) else {
            continue;
        };
        if migration.removed {
            migrated.extend(migration.stored.iter().map(|target| target.label.clone()));
        }
        warnings.extend(migration.warnings);
        for target in &migration.stored {
            let (source, warning) = reload_active_credential(target, config, vt_cfg, client);
            running = source.or(running);
            warnings.extend(warning);
        }
    }

    let message = if migrated.is_empty() && warnings.is_empty() {
        return InlineStatus::info("No workspace .env API keys to migrate.");
    } else if migrated.is_empty() {
        "Migration encountered issues.".to_string()
    } else {
        format!("Migrated {} from workspace .env to {SECURE_STORAGE_LABEL}.", migrated.join(", "))
    };
    operation_status(message, running, warnings)
}

fn operation_status(message: String, running: Option<String>, warnings: Vec<String>) -> InlineStatus {
    let has_warning = !warnings.is_empty();
    let message = std::iter::once(message)
        .chain(running)
        .chain(warnings)
        .collect::<Vec<_>>()
        .join(" ");
    if has_warning {
        InlineStatus::warning(message)
    } else {
        InlineStatus::success(message)
    }
}

fn reload_active_credential(
    target: &SecretTarget,
    config: &mut AgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    client: &mut Box<dyn LLMProvider>,
) -> (Option<String>, Option<String>) {
    if !target.provider_name.eq_ignore_ascii_case(&config.provider) {
        return (None, None);
    }

    match rebuild_active_credential(target, config, vt_cfg, client) {
        Ok(source) => (Some(format!("Running credential source is {}.", source_label(source))), None),
        Err(()) => (None, Some(format!("Restart the running session to refresh {} authentication.", target.label))),
    }
}

fn rebuild_active_credential(
    target: &SecretTarget,
    config: &mut AgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    client: &mut Box<dyn LLMProvider>,
) -> Result<CredentialSource, ()> {
    let mode = storage_mode(vt_cfg);
    let resolved = target.resolve_credential(&config.workspace, mode).map_err(|_resolve| ())?;
    let source = resolved.as_ref().map(|credential| credential.source).ok_or(())?;
    let mut replacement = config.clone();
    replacement.api_key_env.clone_from(&target.env_key);
    replacement.api_key = resolved.and_then(|credential| credential.secret).ok_or(())?;

    let replacement_client = create_provider_client(&replacement, vt_cfg).map_err(|_build| ())?;
    *client = replacement_client;
    *config = replacement;
    Ok(source)
}

async fn prompt_for_secret(
    ctx: &mut SlashCommandContext<'_>,
    name: &str,
    key_name: Option<&str>,
    delete: bool,
) -> Result<()> {
    let target = match SecretTarget::resolve_name(ctx.vt_cfg.as_ref(), name, key_name) {
        Ok(target) => target,
        Err(error) => return ctx.renderer.line(MessageStyle::Error, &error.to_string()),
    };
    if let Some(hint) = target.static_key_hint() {
        return ctx.renderer.line(MessageStyle::Info, &format!("{} • {hint}.", target.label));
    }
    if !ctx.renderer.supports_inline_ui() {
        let command = if delete { "delete" } else { "add" };
        let explicit_key = key_name.map(|key| format!(" --key-name {key}")).unwrap_or_default();
        return ctx.renderer.line(
            MessageStyle::Info,
            &format!("Use VT Code Desktop Settings → VT Code or run `vtcode secret {command} {}{explicit_key}` in a terminal.", target.provider_name),
        );
    }
    if !super::handlers::ui::ensure_selection_ui_available(ctx, "managing secrets")? {
        return Ok(());
    }
    if delete {
        match target.has_stored_key(storage_mode(ctx.vt_cfg.as_ref())) {
            Ok(true) => {}
            Ok(false) => {
                return ctx
                    .renderer
                    .line(MessageStyle::Info, &format!("No stored API key found for {}.", target.label));
            }
            Err(error) => return ctx.renderer.line(MessageStyle::Error, &error),
        }
    }

    let (title, question, label) = if delete {
        ("Delete API key", target.delete_question(), "Confirmation")
    } else {
        ("Add or replace a key", target.add_question(), "API key")
    };
    ctx.renderer.show_secure_prompt_modal(title, vec![question], label.to_string());
    let Some(value) = wait_for_secure_prompt_input(ctx.handle, ctx.session, ctx.ctrl_c_state, ctx.ctrl_c_notify).await
    else {
        return ctx.renderer.line(MessageStyle::Info, "Secret operation cancelled.");
    };

    let result = if delete {
        clear_secret_core(&target, &value, ctx.config, ctx.vt_cfg.as_ref(), ctx.provider_client)
    } else {
        store_secret_core(&target, &value, ctx.config, ctx.vt_cfg.as_ref(), ctx.provider_client)
    };
    render_operation_result(ctx, result)
}

fn render_operation_result(ctx: &mut SlashCommandContext<'_>, result: SecretOperationResult) -> Result<()> {
    match result {
        Ok(status) => {
            let style = if status.tone == InlineTone::Warning {
                MessageStyle::Warning
            } else {
                MessageStyle::Info
            };
            ctx.renderer.line(style, &status.message)
        }
        Err(error) => ctx.renderer.line(MessageStyle::Error, &error),
    }
}

/// Wait for the masked value.
///
/// Reads only live UI events: a deferred prompt served here would be stored as
/// the secret, leaving the real one queued to be sent to the model.
async fn wait_for_secure_prompt_input(
    handle: &InlineHandle,
    session: &mut InlineSession,
    ctrl_c_state: &CtrlCState,
    ctrl_c_notify: &Notify,
) -> Option<String> {
    let _status_wait = handle.program_status_wait(vtcode_commons::program_status::InteractionKind::Auth);
    loop {
        if ctrl_c_state.is_cancel_requested() {
            dismiss_modal(handle);
            return None;
        }

        let maybe_event = tokio::select! {
            _ = ctrl_c_notify.notified() => None,
            event = session.next_live_event() => event,
        };

        let Some(event) = maybe_event else {
            dismiss_modal(handle);
            return None;
        };

        match event {
            InlineEvent::Interrupt => {
                ctrl_c_state.reset();
                dismiss_modal(handle);
                return None;
            }
            InlineEvent::Cancel => {
                ctrl_c_state.reset();
                dismiss_modal(handle);
                return None;
            }
            InlineEvent::Transient(TransientEvent::Cancelled) => {
                ctrl_c_state.reset();
                dismiss_modal(handle);
                return None;
            }
            InlineEvent::Submit(submitted) => {
                ctrl_c_state.reset();
                dismiss_modal(handle);
                return Some(submitted.text);
            }
            InlineEvent::QueueSubmit(submitted) => {
                ctrl_c_state.reset();
                dismiss_modal(handle);
                return Some(submitted.text);
            }
            InlineEvent::RejectedSteerFallback { seq, input } => {
                // Re-defer for the driver: dropping it here would lose the
                // rejected steer the watcher already reported as queued.
                if let Err(error) = handle.defer_event(InlineEvent::RejectedSteerFallback { seq, input }) {
                    tracing::warn!(%error, "could not re-defer rejected steer fallback during secret prompt");
                }
            }
            InlineEvent::Exit => {
                redeliver_quit(handle, ctrl_c_state);
                dismiss_modal(handle);
                return None;
            }
            _ => {}
        }
    }
}

fn dismiss_modal(handle: &InlineHandle) {
    handle.close_modal();
    handle.force_redraw();
}

pub(super) fn render_secret_status_table(
    ctx: &mut SlashCommandContext<'_>,
    filter: Option<&str>,
    key_name: Option<&str>,
) -> Result<()> {
    let targets = match filter {
        Some(name) => match SecretTarget::resolve_name(ctx.vt_cfg.as_ref(), name, key_name) {
            Ok(target) => vec![target],
            Err(error) => return ctx.renderer.line(MessageStyle::Error, &error.to_string()),
        },
        None => SecretTarget::all(ctx.vt_cfg.as_ref()),
    };

    ctx.renderer.line(MessageStyle::Info, "API Key Status")?;
    let mode = storage_mode(ctx.vt_cfg.as_ref());
    for target in targets {
        let (status, source) = target.status(&ctx.config.workspace, mode);
        ctx.renderer
            .line(MessageStyle::Output, &format!("  {} ({})", target.label, target.provider_name))?;
        ctx.renderer.line(MessageStyle::Output, &format!("    Status: {status}"))?;
        ctx.renderer.line(MessageStyle::Output, &format!("    Source: {source}"))?;
        if !target.env_key.is_empty() {
            ctx.renderer
                .line(MessageStyle::Output, &format!("    Env var: {}", target.env_key))?;
        }
        if let Some(url) = target.provider.and_then(|provider| provider.platform_url()) {
            ctx.renderer.line(MessageStyle::Output, &format!("    Platform: {url}"))?;
        }
    }

    let guidance = if ctx.renderer.supports_inline_ui() {
        "Use Settings → Secrets (/secret) to manage keys."
    } else {
        "Use VT Code Desktop Settings → VT Code or run `vtcode secret` in a terminal to manage keys."
    };
    ctx.renderer.line(MessageStyle::Info, guidance)
}

#[cfg(test)]
mod tests;
