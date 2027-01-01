//! Provider key targets and storage shared by `vtcode secret` and `/secret`.
//!
//! Each shell parses input and renders the outcome. Which variable names a
//! provider's key, how the key is stored and verified, and when a workspace
//! `.env` entry may be removed are decided here.

use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use vtcode_auth::AuthCredentialsStoreMode;
use vtcode_config::VTCodeConfig;
use vtcode_config::api_keys::{
    CredentialSource, ResolvedCredential, clear_credential_with_mode, load_stored_credential_with_mode,
    resolve_credential_with_mode, store_credential_with_mode,
};
use vtcode_core::config::models::Provider;

pub(crate) const SECURE_STORAGE_LABEL: &str = "OS keyring / encrypted file";

/// One provider and the credential it reads.
#[derive(Debug, Clone)]
pub(crate) struct SecretTarget {
    /// Canonical provider key, also the storage key.
    pub(crate) provider_name: String,
    pub(crate) label: String,
    pub(crate) provider: Option<Provider>,
    pub(crate) env_key: String,
    pub(crate) local: bool,
    pub(crate) managed_auth: bool,
}

/// Result of storing a key. A key that could not be read back leaves the
/// workspace `.env` untouched, since that copy may be the only working one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredKey {
    Unverified,
    Verified { workspace_entry_remains: bool },
}

/// Result of moving one `.env` variable to every provider that reads it.
#[derive(Debug, Default)]
pub(crate) struct KeyMigration {
    /// Labels and names of the providers whose stored key was verified.
    pub(crate) stored: Vec<SecretTarget>,
    /// Whether the `.env` entry was removed.
    pub(crate) removed: bool,
    pub(crate) warnings: Vec<String>,
}

impl SecretTarget {
    /// Resolve a built-in or configured custom provider.
    pub(crate) fn resolve_name(config: Option<&VTCodeConfig>, name: &str, key_name: Option<&str>) -> Result<Self> {
        let provider_name = name.trim().to_ascii_lowercase();
        if provider_name.is_empty() {
            bail!("Provider name cannot be empty.");
        }
        let explicit_key = key_name.map(str::trim).filter(|key| !key.is_empty()).map(ToOwned::to_owned);
        if let Ok(provider) = Provider::from_str(&provider_name) {
            return Ok(Self {
                provider_name: provider.as_ref().to_owned(),
                label: provider.label().to_string(),
                provider: Some(provider),
                env_key: explicit_key
                    .or_else(|| config.and_then(|cfg| cfg.configured_api_key_env(provider.as_ref())))
                    .unwrap_or_else(|| provider.default_api_key_env().to_string()),
                local: provider.is_local(),
                managed_auth: provider.uses_managed_auth(),
            });
        }
        let Some(custom) = config.and_then(|cfg| cfg.custom_provider(&provider_name)) else {
            let configured = config.map_or_else(Vec::new, |cfg| {
                cfg.custom_providers
                    .iter()
                    .map(|provider| provider.name.as_str())
                    .collect::<Vec<_>>()
            });
            let suffix = if configured.is_empty() {
                String::new()
            } else {
                format!(" Configured custom providers: {}.", configured.join(", "))
            };
            bail!("Unknown provider: {name}.{suffix}");
        };
        let managed_auth = custom.uses_command_auth();
        Ok(Self {
            provider_name,
            label: custom.display_name.clone(),
            provider: None,
            env_key: if managed_auth {
                String::new()
            } else {
                explicit_key.unwrap_or_else(|| custom.resolved_api_key_env())
            },
            local: false,
            managed_auth,
        })
    }

    /// Every built-in and configured custom provider.
    pub(crate) fn all(config: Option<&VTCodeConfig>) -> Vec<Self> {
        let mut targets = Provider::all_providers()
            .into_iter()
            .filter_map(|provider| Self::resolve_name(config, provider.as_ref(), None).ok())
            .collect::<Vec<_>>();
        if let Some(cfg) = config {
            targets.extend(
                cfg.custom_providers
                    .iter()
                    .filter_map(|provider| Self::resolve_name(config, &provider.name, None).ok()),
            );
        }
        targets
    }

    /// Whether the provider takes a key the user can save.
    pub(crate) fn takes_static_key(&self) -> bool {
        !self.local && !self.managed_auth && !self.env_key.is_empty()
    }

    pub(crate) fn resolve_credential(
        &self,
        workspace: &Path,
        mode: AuthCredentialsStoreMode,
    ) -> Result<Option<ResolvedCredential>> {
        resolve_credential_with_mode(&self.provider_name, &self.env_key, Some(workspace), mode)
    }

    /// Where the provider's credential comes from, or `None` when it has none.
    pub(crate) fn source(&self, workspace: &Path, mode: AuthCredentialsStoreMode) -> Result<Option<CredentialSource>> {
        if self.local {
            return Ok(Some(CredentialSource::Local));
        }
        if self.managed_auth {
            return Ok(Some(CredentialSource::ManagedAuth));
        }
        Ok(self.resolve_credential(workspace, mode)?.map(|credential| credential.source))
    }

    pub(crate) fn load_stored(&self, mode: AuthCredentialsStoreMode) -> Result<Option<String>> {
        load_stored_credential_with_mode(&self.provider_name, &self.env_key, mode)
            .with_context(|| format!("Could not inspect secure storage for {}.", self.label))
    }

    pub(crate) fn clear_stored(&self, mode: AuthCredentialsStoreMode) -> Result<()> {
        clear_credential_with_mode(&self.provider_name, &self.env_key, mode)
            .with_context(|| format!("Could not delete the stored {} API key.", self.label))
            .map(|_| ())
    }

    /// Store a key, verify it, then drop the workspace `.env` copy that would
    /// otherwise shadow it.
    pub(crate) fn store(&self, value: &str, workspace: &Path, mode: AuthCredentialsStoreMode) -> Result<StoredKey> {
        if !self.persist(value, mode)? {
            return Ok(StoredKey::Unverified);
        }
        let workspace_entry_remains = !remove_workspace_entry(workspace, &self.env_key);
        Ok(StoredKey::Verified { workspace_entry_remains })
    }

    /// Returns false when the store reports success but the read-back differs.
    fn persist(&self, value: &str, mode: AuthCredentialsStoreMode) -> Result<bool> {
        let value = value.trim();
        if value.is_empty() || value.chars().any(char::is_control) {
            bail!("Enter a single non-empty API key for {}.", self.label);
        }
        store_credential_with_mode(&self.provider_name, &self.env_key, value, mode).with_context(|| {
            format!("Could not store the {} API key. Check secure storage permissions.", self.label)
        })?;
        Ok(self.load_stored(mode).is_ok_and(|stored| stored.as_deref() == Some(value)))
    }
}

pub(crate) fn source_label(source: CredentialSource) -> &'static str {
    match source {
        CredentialSource::Env => "Environment variable",
        CredentialSource::Workspace => "Workspace .env",
        CredentialSource::SecureStorage => SECURE_STORAGE_LABEL,
        CredentialSource::OAuth => "OAuth session",
        CredentialSource::ManagedAuth => "Managed auth (external CLI)",
        CredentialSource::Local => "Local — no key required",
    }
}

/// Group the targets that take a key by the variable they read, since several
/// providers can share one `.env` entry.
pub(crate) fn group_by_env_key(targets: &[SecretTarget]) -> BTreeMap<String, Vec<SecretTarget>> {
    let mut groups = BTreeMap::<String, Vec<SecretTarget>>::new();
    for target in targets.iter().filter(|target| target.takes_static_key()) {
        groups.entry(target.env_key.clone()).or_default().push(target.clone());
    }
    groups
}

/// Move one `.env` variable to secure storage. The entry stays until every
/// provider that reads it has a verified copy. `None` means nothing to move.
pub(crate) fn migrate_workspace_key(
    env_key: &str,
    targets: Vec<SecretTarget>,
    workspace: &Path,
    mode: AuthCredentialsStoreMode,
) -> Option<KeyMigration> {
    let mut migration = KeyMigration::default();
    let value = match vtcode_config::read_workspace_env_value(workspace, env_key) {
        Ok(value) => value?,
        Err(_) => {
            migration
                .warnings
                .push(format!("Could not read {env_key} from workspace .env."));
            return Some(migration);
        }
    };
    let expected = targets.len();
    for target in targets {
        match target.persist(&value, mode) {
            Ok(true) => migration.stored.push(target),
            Ok(false) => migration
                .warnings
                .push(format!("Could not verify the stored {} API key.", target.label)),
            Err(error) => migration.warnings.push(error.to_string()),
        }
    }
    if migration.stored.is_empty() {
        return Some(migration);
    }
    migration.removed = migration.stored.len() == expected && remove_workspace_entry(workspace, env_key);
    if !migration.removed {
        let names = migration
            .stored
            .iter()
            .map(|target| target.label.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        migration.warnings.push(format!(
            "Stored keys for {names} in {SECURE_STORAGE_LABEL}. {env_key} remains in workspace .env or its removal could not be verified."
        ));
    }
    Some(migration)
}

/// Returns true once the workspace `.env` holds no entry for `env_key`.
fn remove_workspace_entry(workspace: &Path, env_key: &str) -> bool {
    let entry = || vtcode_config::read_workspace_env_value(workspace, env_key);
    match entry() {
        Ok(None) => true,
        // The workspace editor works on physical lines.
        Ok(Some(value)) if value.contains(['\n', '\r']) => false,
        Ok(Some(_)) => {
            vtcode_config::remove_workspace_env_value(workspace, env_key).is_ok() && matches!(entry(), Ok(None))
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use vtcode_commons::env_lock::{self, EnvGuard};

    const MODE: AuthCredentialsStoreMode = AuthCredentialsStoreMode::File;

    /// File storage in a temporary `VTCODE_CONFIG`, restored on drop.
    struct TempStorage {
        env: EnvGuard,
        previous: Option<std::ffi::OsString>,
        _directory: tempfile::TempDir,
    }

    impl TempStorage {
        fn new() -> Self {
            let directory = tempfile::tempdir().expect("config dir");
            let env = env_lock::lock();
            let previous = std::env::var_os("VTCODE_CONFIG");
            env.set_var("VTCODE_CONFIG", directory.path());
            Self { env, previous, _directory: directory }
        }
    }

    impl Drop for TempStorage {
        fn drop(&mut self) {
            self.env.restore_var("VTCODE_CONFIG", self.previous.take());
        }
    }

    fn target(name: &str, key: Option<&str>) -> SecretTarget {
        SecretTarget::resolve_name(None, name, key).expect("target")
    }

    #[test]
    #[serial]
    fn stored_keys_replace_the_workspace_entry_and_reach_every_provider_that_reads_it() {
        let _storage = TempStorage::new();
        let directory = tempfile::tempdir().expect("workspace");
        let workspace = directory.path();
        let env_file = workspace.join(".env");

        let gemini = target(" GEMINI ", None);
        assert_eq!(gemini.provider_name, "gemini", "storage uses the canonical name");
        std::fs::write(&env_file, format!("{}=old\nOTHER=1\n", gemini.env_key)).expect("env");
        let stored = gemini.store(" new-key ", workspace, MODE).expect("store");
        assert_eq!(stored, StoredKey::Verified { workspace_entry_remains: false });
        assert_eq!(gemini.load_stored(MODE).expect("load").as_deref(), Some("new-key"));
        assert_eq!(std::fs::read_to_string(&env_file).expect("env").trim(), "OTHER=1");

        std::fs::write(&env_file, "SHARED_TEST_KEY=shared\n").expect("env");
        let sharing = ["openai", "deepseek"].map(|name| target(name, Some("SHARED_TEST_KEY")));
        let migrate = || migrate_workspace_key("SHARED_TEST_KEY", sharing.to_vec(), workspace, MODE);
        let moved = migrate().expect("migration");
        assert!(moved.removed, "{:?}", moved.warnings);
        assert_eq!(moved.stored.len(), 2);
        for target in &sharing {
            assert_eq!(target.load_stored(MODE).expect("load").as_deref(), Some("shared"));
        }
        assert!(migrate().is_none());
    }

    #[test]
    #[serial]
    fn a_workspace_entry_that_cannot_be_removed_does_not_undo_the_saved_key() {
        let _storage = TempStorage::new();
        let directory = tempfile::tempdir().expect("workspace");
        let gemini = target("gemini", None);
        // A quoted value over several lines is beyond the line-based editor.
        std::fs::write(directory.path().join(".env"), format!("{}=\"a\nb\"\n", gemini.env_key)).expect("env");
        assert_eq!(
            gemini.store("new-key", directory.path(), MODE).expect("store"),
            StoredKey::Verified { workspace_entry_remains: true }
        );
        assert_eq!(gemini.load_stored(MODE).expect("load").as_deref(), Some("new-key"));
    }

    #[test]
    #[serial]
    fn an_invalid_key_is_rejected_without_being_echoed_or_stored() {
        let _storage = TempStorage::new();
        let directory = tempfile::tempdir().expect("workspace");
        let gemini = target("gemini", None);
        for key in ["", "  ", "sk-first-line\nsk-second-line"] {
            let error = gemini.store(key, directory.path(), MODE).expect_err("invalid key");
            let message = format!("{error:#}");
            assert!(message.contains("Enter a single non-empty API key"), "{message}");
            assert!(!message.contains("sk-"), "{message}");
        }
        assert_eq!(gemini.load_stored(MODE).expect("load"), None);
    }
}
