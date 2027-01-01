//! Workspace configuration and discovered models that outlive one session.
//!
//! The service starts from the startup configuration and rereads the workspace
//! after a settings write, so the restarted session and the model catalog see
//! what the user just saved. The CLI does the same from its settings palette.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use super::*;
use crate::agent::runloop::model_picker::{
    DynamicModelRegistry, ModelChoice, cached_models, discover_models, model_choices,
};

/// How long a discovery result is served before a catalog read renews it.
const DISCOVERY_TTL: Duration = Duration::from_secs(300);

/// Shared by the service and its cancel escalation.
#[derive(Clone)]
pub(super) struct LiveConfig {
    config: Arc<RwLock<Arc<VTCodeConfig>>>,
    models: Arc<RwLock<Discovery>>,
}

#[derive(Default)]
struct Discovery {
    /// Off in tests, which must not probe the developer's servers.
    enabled: bool,
    registry: Option<Arc<DynamicModelRegistry>>,
    refreshed_at: Option<Instant>,
    in_flight: bool,
}

impl LiveConfig {
    pub(super) fn new(config: VTCodeConfig, discover_models: bool) -> Self {
        Self {
            config: Arc::new(RwLock::new(Arc::new(config))),
            models: Arc::new(RwLock::new(Discovery { enabled: discover_models, ..Discovery::default() })),
        }
    }

    pub(super) fn get(&self) -> Arc<VTCodeConfig> {
        self.config.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Reread the workspace configuration. A file that no longer loads keeps
    /// the last good one, since the running service still needs a config.
    pub(super) async fn reload(&self, workspace: &Path) {
        let workspace = workspace.to_path_buf();
        let loaded = tokio::task::spawn_blocking(move || {
            crate::main_helpers::load_workspace_config(&workspace).map(|manager| manager.config().clone())
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|loaded| loaded);
        match loaded {
            Ok(config) => *self.config.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(config),
            Err(error) => {
                tracing::warn!(target: "vtcode.desktop", %error, "keeping the previous configuration after a failed reload");
                return;
            }
        }
        // Discovery depends on configured endpoints and credentials.
        self.models.write().unwrap_or_else(PoisonError::into_inner).refreshed_at = None;
    }

    /// Start from the models the last discovery saved, so that the first
    /// catalog is complete while the servers are asked again.
    pub(super) async fn seed_models(&self) {
        let saved = cached_models(&self.get()).await;
        self.models
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .registry
            .get_or_insert_with(|| Arc::new(saved));
    }

    pub(super) fn model_choices(&self) -> Vec<ModelChoice> {
        let registry = self.models.read().unwrap_or_else(PoisonError::into_inner).registry.clone();
        model_choices(&self.get(), registry.as_deref())
    }
}

/// Renew the discovered models in the background when they are stale, and tell
/// the client to reread the catalog if the list changed. The probes can take
/// seconds, and requests are served one at a time, so nothing waits for them.
pub(super) fn refresh_discovered_models(context: &ServiceContext) {
    let live = context.live.clone();
    {
        let mut models = live.models.write().unwrap_or_else(PoisonError::into_inner);
        let fresh = models.refreshed_at.is_some_and(|at| at.elapsed() < DISCOVERY_TTL);
        if !models.enabled || models.in_flight || fresh {
            return;
        }
        models.in_flight = true;
        models.refreshed_at = Some(Instant::now());
    }
    let workspace = context.workspace.clone();
    let notifications = context.notifications.clone();
    tokio::spawn(async move {
        let before = live.model_choices();
        let registry = discover_models(&live.get(), &workspace).await;
        {
            let mut models = live.models.write().unwrap_or_else(PoisonError::into_inner);
            models.registry = Some(Arc::new(registry));
            models.in_flight = false;
        }
        if live.model_choices() != before
            && let Err(error) =
                send_notification(&notifications, protocol::method::CONFIG_MODELS_CHANGED, json!({})).await
        {
            tracing::debug!(target: "vtcode.desktop", %error, "model catalog notification was not delivered");
        }
    });
}
