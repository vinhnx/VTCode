//! `config/secret/store`: persist a provider API key from the desktop client.
//!
//! Contract: the key is written through the shared secure-storage boundary
//! (OS keyring or encrypted file) and never echoed back — responses and
//! errors carry provider labels only. After a successful store the handler
//! re-resolves the active provider so the desktop reflects the new state
//! without a service restart; when the save repairs the active provider, the
//! stale session runtime is discarded so the next session authenticates.

use super::*;
use crate::agent::secret_store::{SecretTarget, StoredKey};

/// Maximum accepted API-key length in characters. Provider keys are short
/// opaque tokens; the bound keeps pastes from abusing the 1 MiB frame budget.
const MAX_SECRET_CHARS: usize = 8 * 1024;

/// Maximum accepted provider identifier length in characters.
const MAX_PROVIDER_CHARS: usize = 128;

/// In-app secret-form support for a snapshot: present only when the provider
/// takes a static API key through the `vtcode secret add` route.
pub(super) fn snapshot_info(config: &VTCodeConfig, provider: &str) -> Option<protocol::SecretStoreInfo> {
    let provider = provider.trim();
    if provider.is_empty() || crate::cli::auth::supports_auth_provider(provider) {
        return None;
    }
    match SecretTarget::resolve_name(Some(config), provider, None) {
        Ok(target) if target.takes_static_key() => Some(protocol::SecretStoreInfo {
            provider: provider.to_string(),
            env_var: target.env_key,
        }),
        Ok(_) => None,
        // Unknown provider (typo or unconfigured custom): still offer the
        // form so the service can report the precise resolution failure.
        Err(_) => Some(protocol::SecretStoreInfo {
            provider: provider.to_string(),
            env_var: vtcode_config::api_keys::api_key_env_var(provider),
        }),
    }
}

/// Store a desktop-submitted API key and refresh authentication state.
///
/// Errors name the provider only; the key never appears in errors, logs, or
/// the response. The key reaches every route that uses its provider, and a save
/// for a provider no route uses only persists it. When the save repairs the active provider, the stale
/// session runtime is discarded (`session_reset`) so the next session starts
/// with working credentials; rotations while authenticated keep the session.
pub(super) async fn store(
    context: &ServiceContext,
    params: protocol::SecretStoreParams,
) -> Result<protocol::SecretStoreResult> {
    ensure_no_active_turn(context).await?;
    let provider = params.provider.trim().to_string();
    if provider.is_empty() {
        bail!("Provider must not be empty.");
    }
    if provider.chars().count() > MAX_PROVIDER_CHARS {
        bail!("Provider identifier is too long.");
    }
    // Pastes routinely carry surrounding whitespace; the CLI trims piped
    // input the same way before storing.
    let key = params.api_key.trim().to_string();
    if key.is_empty() {
        bail!("API key must not be empty.");
    }
    if key.chars().count() > MAX_SECRET_CHARS {
        bail!("API key exceeds the 8 KiB limit.");
    }

    let target = SecretTarget::resolve_name(Some(&context.live.get()), &provider, None)?;
    if target.local {
        bail!("{} does not use an API key.", target.label);
    }
    if target.managed_auth || target.env_key.is_empty() {
        if crate::cli::auth::supports_auth_provider(&target.provider_name) {
            bail!(
                "{} does not use a static API key. Run `vtcode login {}` in Terminal instead.",
                target.label,
                target.provider_name
            );
        }
        bail!("{} does not use a static API key. Use its configured authentication flow instead.", target.label);
    }

    let storage_mode = context.live.get().agent.credential_storage_mode;
    // `{error}` names the provider only; the cause chain stays in this process.
    let stored = target
        .store(&key, &context.workspace, storage_mode)
        .map_err(|error| anyhow!("{error}"))?;
    let warning = match stored {
        StoredKey::Unverified => Some(format!(
            "The {} API key was stored, but could not be read back. Check secure storage permissions.",
            target.label
        )),
        StoredKey::Verified { workspace_entry_remains: true } => {
            Some(format!("Could not remove {} from workspace .env. It overrides the stored key.", target.env_key))
        }
        StoredKey::Verified { workspace_entry_remains: false } => None,
    };

    let agent = active_agent_config(context).await;
    let before = configuration_snapshot(context, &agent).await?;
    // An unverified key must not replace a working credential.
    if stored != StoredKey::Unverified {
        catalog::refresh_stored_auth(context, &target.provider_name, &target.env_key).await;
    }
    let configuration = configuration_snapshot(context, &active_agent_config(context).await).await?;
    let session_reset = if configuration.authenticated && !before.authenticated {
        shutdown_current_session(context, false).await?;
        context.state.lock().await.session_id = None;
        true
    } else {
        false
    };
    Ok(protocol::SecretStoreResult { configuration, session_reset, warning })
}
