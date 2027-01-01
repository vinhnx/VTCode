use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Root state for VT Code pod management.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodsState {
    /// Schema version for forward-compatible deserialization.
    pub(crate) version: String,
    /// The currently active pod, or `None` if no pod has been configured.
    #[serde(default)]
    pub(crate) active_pod: Option<PodState>,
}

impl Default for PodsState {
    fn default() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            active_pod: None,
        }
    }
}

/// Active pod definition persisted in the user state directory's `pods/state.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodState {
    /// Human-readable pod name.
    pub(crate) name: String,
    /// SSH connection string (e.g. `"ssh root@192.168.1.10"`).
    pub(crate) ssh: String,
    /// Optional path on the pod where model weights reside.
    #[serde(default)]
    pub(crate) models_path: Option<String>,
    /// GPU inventory for this pod.
    #[serde(default)]
    pub(crate) gpus: Vec<PodGpu>,
    /// Currently running models keyed by their user-facing name.
    #[serde(default)]
    pub(crate) models: BTreeMap<String, RunningModel>,
}

impl PodState {
    /// Return the total number of GPUs available on this pod.
    pub(crate) fn gpu_count(&self) -> usize {
        self.gpus.len()
    }
}

/// GPU inventory entry for a pod.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PodGpu {
    /// Device index as reported by `nvidia-smi`.
    pub(crate) id: u32,
    /// GPU product name (e.g. `"NVIDIA A100-SXM4-80GB"`).
    pub(crate) name: String,
}

/// Running model metadata stored for later inspection and shutdown.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningModel {
    /// Hugging Face model identifier.
    pub(crate) model: String,
    /// Port the vLLM server is listening on.
    pub(crate) port: u16,
    /// IDs of GPUs allocated to this model.
    #[serde(default)]
    pub(crate) gpu_ids: Vec<u32>,
    /// Remote process ID.
    pub(crate) pid: u32,
    /// Name of the catalog profile used to launch this model.
    pub(crate) profile: String,
}

/// Pod runtime health classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PodHealth {
    /// Process is alive and the health endpoint responds.
    Running,
    /// Process is alive but the health endpoint is not yet ready.
    Starting,
    /// Process exited with a known failure pattern in the logs.
    Crashed,
    /// Process is not running.
    Dead,
}
