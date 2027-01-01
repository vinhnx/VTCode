//! Desktop-side access to the shared CLI workspace trust store.
//!
//! The GUI never writes `config.toml` directly. Every read and write goes
//! through this module so the CLI's own enforcement paths observe the same
//! value and the canonical store key stays authoritative.

use std::path::Path;

use anyhow::{Result, bail};
use vtcode_core::utils::dot_config::{
    WorkspaceTrustEntry, WorkspaceTrustLevel, load_workspace_trust_level, revoke_workspace_trust_key,
    update_workspace_trust_key, workspace_trust_entries,
};
use vtcode_core::utils::path::canonicalize_workspace;
use vtcode_desktop_protocol::{
    MAX_WORKSPACE_TRUST_ENTRIES, MAX_WORKSPACE_TRUST_KEY_LEN, WorkspaceTrustEntryWire, WorkspaceTrustLevelWire,
    WorkspaceTrustSnapshot, WorkspaceTrustUpdateParams,
};

use crate::startup::{EnvTrustOverride, TRUST_OVERRIDE_ENV, env_trust_override};

fn to_wire(level: WorkspaceTrustLevel) -> WorkspaceTrustLevelWire {
    match level {
        WorkspaceTrustLevel::ToolsPolicy => WorkspaceTrustLevelWire::ToolsPolicy,
        WorkspaceTrustLevel::FullAuto => WorkspaceTrustLevelWire::FullAuto,
    }
}

fn to_core(level: WorkspaceTrustLevelWire) -> WorkspaceTrustLevel {
    match level {
        WorkspaceTrustLevelWire::ToolsPolicy => WorkspaceTrustLevel::ToolsPolicy,
        WorkspaceTrustLevelWire::FullAuto => WorkspaceTrustLevel::FullAuto,
    }
}

fn to_wire_entry(entry: WorkspaceTrustEntry) -> WorkspaceTrustEntryWire {
    WorkspaceTrustEntryWire {
        workspace: entry.workspace,
        level: to_wire(entry.level),
        trusted_at: entry.trusted_at,
    }
}

/// Read the authoritative trust snapshot. Any read failure fails closed to
/// restricted: an unavailable store must never look like a trusted workspace.
pub(super) async fn snapshot(workspace: &Path) -> WorkspaceTrustSnapshot {
    let persisted = match load_workspace_trust_level(workspace).await {
        Ok(level) => level,
        Err(error) => {
            tracing::warn!(target: "vtcode.desktop", %error, "workspace trust read failed; treating as restricted");
            None
        }
    };
    // Same order as the CLI: saved full-auto trust wins, then the override.
    let current = match env_trust_override() {
        Ok(Some(EnvTrustOverride::FullAuto)) => Some(WorkspaceTrustLevel::FullAuto),
        Ok(Some(EnvTrustOverride::Deny) | None) => persisted,
        Err(error) => {
            tracing::warn!(target: "vtcode.desktop", %error, "ignoring an invalid workspace trust override");
            persisted
        }
    }
    .map(to_wire);
    let mut entries = match workspace_trust_entries().await {
        Ok(entries) => entries
            .into_iter()
            .take(MAX_WORKSPACE_TRUST_ENTRIES)
            .map(to_wire_entry)
            .collect(),
        Err(error) => {
            tracing::warn!(target: "vtcode.desktop", %error, "workspace trust entries read failed");
            Vec::new()
        }
    };
    entries.truncate(MAX_WORKSPACE_TRUST_ENTRIES);
    WorkspaceTrustSnapshot { current, entries }
}

/// Validate and apply one GUI trust request, returning a fresh snapshot.
pub(super) async fn update(workspace: &Path, params: WorkspaceTrustUpdateParams) -> Result<WorkspaceTrustSnapshot> {
    if !params.confirmed {
        bail!("workspace trust changes require explicit consent");
    }
    if params.level.is_some() && params.workspace.is_some() {
        bail!("trust can only be granted to the active workspace");
    }

    let active_key = canonicalize_workspace(workspace).to_string_lossy().into_owned();
    let target_key = match params.workspace.as_deref() {
        Some(key) => {
            if key.is_empty() || key.len() > MAX_WORKSPACE_TRUST_KEY_LEN {
                bail!("invalid workspace trust key");
            }
            // The key is only ever matched against stored data; it is never
            // canonicalized, opened, or otherwise interpreted as a path.
            let known = workspace_trust_entries().await?.into_iter().any(|entry| entry.workspace == key);
            if !known {
                bail!("workspace trust key is not in the store");
            }
            key.to_owned()
        }
        None => active_key.clone(),
    };

    match params.level {
        Some(level) => {
            if env_trust_override()? == Some(EnvTrustOverride::Deny) {
                bail!(
                    "Workspace trust denied via {TRUST_OVERRIDE_ENV}=deny. Unset the variable, then restart VT Code to grant trust."
                );
            }
            update_workspace_trust_key(&target_key, to_core(level)).await?;
        }
        None => {
            revoke_workspace_trust_key(&target_key).await?;
        }
    }

    // Deliberately re-read instead of echoing the request: the returned state
    // must be what the CLI enforcement paths will actually observe.
    Ok(snapshot(workspace).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_levels_round_trip_with_cli_levels() {
        for level in [WorkspaceTrustLevel::ToolsPolicy, WorkspaceTrustLevel::FullAuto] {
            assert_eq!(to_core(to_wire(level)), level);
        }
    }

    #[tokio::test]
    async fn unattested_grant_is_rejected_before_any_store_access() {
        let params = WorkspaceTrustUpdateParams {
            workspace: None,
            level: Some(WorkspaceTrustLevelWire::FullAuto),
            confirmed: false,
        };
        let error = update(Path::new("/vtcode/test/workspace"), params)
            .await
            .expect_err("grant without consent must fail");
        assert!(error.to_string().contains("explicit consent"), "the failure names the missing attestation: {error}");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn environment_override_applies_as_in_the_cli() {
        let user = super::super::tests::IsolatedUserConfig::new();
        let env = &user.env;
        let previous = std::env::var_os(TRUST_OVERRIDE_ENV);
        let directory = tempfile::tempdir().expect("workspace");
        let grant = || WorkspaceTrustUpdateParams {
            workspace: None,
            level: Some(WorkspaceTrustLevelWire::FullAuto),
            confirmed: true,
        };

        env.set_var(TRUST_OVERRIDE_ENV, "full-auto");
        assert_eq!(snapshot(directory.path()).await.current, Some(WorkspaceTrustLevelWire::FullAuto));

        env.set_var(TRUST_OVERRIDE_ENV, "deny");
        let error = update(directory.path(), grant()).await.expect_err("deny refuses a new grant");
        assert!(error.to_string().contains(TRUST_OVERRIDE_ENV), "{error}");
        assert_eq!(snapshot(directory.path()).await.current, None);

        env.remove_var(TRUST_OVERRIDE_ENV);
        update(directory.path(), grant()).await.expect("grant without an override");
        env.set_var(TRUST_OVERRIDE_ENV, "deny");
        assert_eq!(
            snapshot(directory.path()).await.current,
            Some(WorkspaceTrustLevelWire::FullAuto),
            "saved trust wins over deny"
        );
        env.restore_var(TRUST_OVERRIDE_ENV, previous);
    }

    #[tokio::test]
    async fn grant_cannot_target_a_different_workspace() {
        let params = WorkspaceTrustUpdateParams {
            workspace: Some("/some/other/workspace".to_owned()),
            level: Some(WorkspaceTrustLevelWire::FullAuto),
            confirmed: true,
        };
        let error = update(Path::new("/vtcode/test/workspace"), params)
            .await
            .expect_err("cross-workspace grants must fail");
        assert!(error.to_string().contains("active workspace"));
    }
}
