//! The model inventory that every picker of this process shares.
//!
//! Asking providers for their models can take seconds: a server may not
//! answer, and the Copilot route starts a CLI. A picker therefore opens on the
//! last known inventory and never waits for a probe. The first inventory comes
//! from the disk cache, which the desktop service shares. Startup and every
//! later opening renew it in the background; only an explicit refresh waits.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use vtcode_config::VTCodeConfig;
use vtcode_core::config::models::Provider;

use super::super::options::{ModelOption, build_filtered_options};
use super::endpoints::ProviderEndpointConfig;
use super::{DynamicModelRegistry, configured_openai_api_key_env, copilot_cache_base};

static INVENTORY: LazyLock<ModelInventory> = LazyLock::new(ModelInventory::default);

/// The settings an inventory was read with. Another key means other servers,
/// credentials, or built-in models, so its inventory does not apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InventoryKey(u64);

impl InventoryKey {
    fn new(options: &[ModelOption], workspace: Option<&Path>, vt_cfg: Option<&VTCodeConfig>) -> Self {
        let mut hasher = DefaultHasher::new();
        for option in options {
            (option.provider.as_ref(), &option.id).hash(&mut hasher);
        }
        let endpoints = ProviderEndpointConfig::gather(vt_cfg);
        for provider in [
            Provider::OpenAI,
            Provider::Ollama,
            Provider::LlamaCpp,
            Provider::LmStudio,
        ] {
            endpoints.resolved_base_url(provider).hash(&mut hasher);
        }
        workspace.hash(&mut hasher);
        configured_openai_api_key_env(vt_cfg).hash(&mut hasher);
        if let Some(config) = vt_cfg {
            copilot_cache_base(&config.auth.copilot).hash(&mut hasher);
            std::mem::discriminant(&config.agent.credential_storage_mode).hash(&mut hasher);
        }
        Self(hasher.finish())
    }
}

#[derive(Default)]
struct ModelInventory(Mutex<InventoryState>);

#[derive(Default)]
struct InventoryState {
    /// Number of probes started, which orders their results.
    started: u64,
    published: Option<Published>,
    /// The newest probe that still runs.
    running: Option<(InventoryKey, u64)>,
}

struct Published {
    key: InventoryKey,
    probe: u64,
    registry: Arc<DynamicModelRegistry>,
}

impl ModelInventory {
    fn state(&self) -> MutexGuard<'_, InventoryState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn published(&self, key: InventoryKey) -> Option<Arc<DynamicModelRegistry>> {
        self.state()
            .published
            .as_ref()
            .filter(|published| published.key == key)
            .map(|published| Arc::clone(&published.registry))
    }

    /// Start a probe that nobody waits for, unless one for `key` runs already.
    fn begin_background(&self, key: InventoryKey) -> Option<Probe<'_>> {
        let mut state = self.state();
        if state.running.is_some_and(|(running, _)| running == key) {
            return None;
        }
        Some(self.start(&mut state, key))
    }

    /// Start a probe the user asked for.
    fn begin(&self, key: InventoryKey) -> Probe<'_> {
        self.start(&mut self.state(), key)
    }

    fn start(&self, state: &mut InventoryState, key: InventoryKey) -> Probe<'_> {
        state.started += 1;
        state.running = Some((key, state.started));
        Probe { inventory: self, key, number: state.started }
    }
}

/// One running probe. Dropping it lets the next background probe start, also
/// when its task was cancelled.
struct Probe<'a> {
    inventory: &'a ModelInventory,
    key: InventoryKey,
    number: u64,
}

impl Probe<'_> {
    /// A slow probe must not replace the result of one that started later.
    fn publish(&self, registry: Arc<DynamicModelRegistry>) {
        let mut state = self.inventory.state();
        if state.published.as_ref().is_none_or(|published| published.probe <= self.number) {
            state.published = Some(Published { key: self.key, probe: self.number, registry });
        }
    }
}

impl Drop for Probe<'_> {
    fn drop(&mut self) {
        let mut state = self.inventory.state();
        if state.running.is_some_and(|(_, number)| number == self.number) {
            state.running = None;
        }
    }
}

/// Renew the shared inventory without making the caller wait.
pub(crate) fn prewarm(workspace: Option<PathBuf>, vt_cfg: Option<VTCodeConfig>) {
    let options = build_filtered_options(vt_cfg.as_ref());
    let key = InventoryKey::new(&options, workspace.as_deref(), vt_cfg.as_ref());
    let Some(probe) = INVENTORY.begin_background(key) else {
        return;
    };
    tokio::spawn(async move {
        if INVENTORY.published(key).is_none() {
            probe.publish(Arc::new(DynamicModelRegistry::cached(&options, vt_cfg.as_ref()).await));
        }
        let registry = DynamicModelRegistry::load(&options, workspace.as_deref(), vt_cfg.as_ref()).await;
        probe.publish(Arc::new(registry));
    });
}

impl DynamicModelRegistry {
    /// The last known inventory, at once. A background probe renews it for the
    /// next opening.
    pub(in super::super) async fn open(
        options: &[ModelOption],
        workspace: Option<&Path>,
        vt_cfg: Option<&VTCodeConfig>,
    ) -> Self {
        let key = InventoryKey::new(options, workspace, vt_cfg);
        let known = match INVENTORY.published(key) {
            Some(registry) => (*registry).clone(),
            None => Self::cached(options, vt_cfg).await,
        };
        prewarm(workspace.map(Path::to_path_buf), vt_cfg.cloned());
        known
    }

    /// Ask every provider again and wait for the answers.
    pub(in super::super) async fn refresh(
        options: &[ModelOption],
        workspace: Option<&Path>,
        vt_cfg: Option<&VTCodeConfig>,
    ) -> Self {
        let probe = INVENTORY.begin(InventoryKey::new(options, workspace, vt_cfg));
        let registry = Self::probe(options, workspace, vt_cfg).await;
        probe.publish(Arc::new(registry.clone()));
        registry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: InventoryKey = InventoryKey(1);
    const OTHER_KEY: InventoryKey = InventoryKey(2);

    fn registry(warning: &str) -> Arc<DynamicModelRegistry> {
        let mut registry = DynamicModelRegistry::default();
        registry.record_warning(Provider::Ollama, warning.to_string());
        Arc::new(registry)
    }

    fn published(inventory: &ModelInventory, key: InventoryKey) -> Option<String> {
        inventory
            .published(key)
            .and_then(|registry| registry.warning_for(Provider::Ollama).map(str::to_owned))
    }

    #[test]
    fn one_background_probe_runs_per_configuration() {
        let inventory = ModelInventory::default();
        let first = inventory.begin_background(KEY).expect("nothing runs yet");
        assert!(inventory.begin_background(KEY).is_none());
        // Changed settings do not wait for the probe of the old ones.
        let changed = inventory.begin_background(OTHER_KEY).expect("other settings");
        drop(first);
        assert!(inventory.begin_background(OTHER_KEY).is_none(), "the old probe ends only itself");
        drop(changed);
        assert!(inventory.begin_background(OTHER_KEY).is_some());
    }

    #[test]
    fn a_slow_probe_does_not_replace_a_later_result() {
        let inventory = ModelInventory::default();
        let slow = inventory.begin_background(KEY).expect("nothing runs yet");
        slow.publish(registry("cached"));
        assert_eq!(published(&inventory, KEY).as_deref(), Some("cached"));
        let refresh = inventory.begin(KEY);
        refresh.publish(registry("refreshed"));
        slow.publish(registry("slow"));
        assert_eq!(published(&inventory, KEY).as_deref(), Some("refreshed"));
    }

    #[test]
    fn an_inventory_serves_only_the_settings_it_was_read_with() {
        let inventory = ModelInventory::default();
        inventory.begin(KEY).publish(registry("first"));
        assert_eq!(published(&inventory, OTHER_KEY), None);

        let mut settings = VTCodeConfig::default();
        let before = InventoryKey::new(&[], None, Some(&settings));
        assert_eq!(before, InventoryKey::new(&[], None, Some(&settings)));
        settings.provider_overrides.entry("ollama".to_string()).or_default().base_url =
            Some("http://models.example:11434".to_string());
        assert_ne!(before, InventoryKey::new(&[], None, Some(&settings)));
    }
}
