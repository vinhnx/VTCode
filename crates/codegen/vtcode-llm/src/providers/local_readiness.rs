//! Unified readiness pre-flight for local inference providers.
//!
//! Local servers (Ollama, LM Studio, llama.cpp) are frequently stopped or have
//! no model loaded. Previously generation simply failed with a raw connection
//! or 404 error. This module centralizes the "is the server up?" and "is the
//! requested model available?" checks so every local provider can return a
//! single, actionable error (with the exact fix command) instead of a cryptic
//! one. It also resolves a placeholder/default request model to the single
//! loaded model when appropriate.
//!
//! Design notes:
//! - Cloud Ollama models (`:cloud` / `-cloud`) are remote and bypass readiness.
//! - Results are cached per-process for a short TTL so we do not probe the
//!   local server on every single generation, while still allowing a
//!   `ServerDown` error to clear quickly after the user starts the server.
//! - This module is intentionally provider-agnostic: it only consumes the
//!   `LocalProvider` enum and the per-provider `fetch_*_models` helpers.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use vtcode_commons::llm::LLMError;

use super::llamacpp::fetch_llamacpp_models_with_auth;
use super::lmstudio::fetch_lmstudio_models_with_auth;
use super::local_server::{LocalProvider, LocalServerConfig, probe_with_config};
use super::ollama::fetch_ollama_models_with_auth;

const READINESS_CACHE_TTL: Duration = Duration::from_secs(15);

struct CacheEntry {
    verified_at: Instant,
    models: Vec<String>,
}

static READINESS_CACHE: LazyLock<Mutex<HashMap<(LocalProvider, String), CacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Failure modes surfaced before a generation attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalReadinessError {
    /// The local server process is not reachable.
    ServerDown { provider: LocalProvider },
    /// The server rejected the configured credentials.
    AuthFailed { provider: LocalProvider },
    /// The server is up but the requested model is not available/loaded.
    ModelMissing { provider: LocalProvider, model: String },
}

impl LocalReadinessError {
    /// Stable tag stored in `LLMErrorMetadata.code` so the runloop can render
    /// an interactive "start server" / "pull model" offer.
    fn code(&self) -> &'static str {
        match self {
            Self::ServerDown { .. } => "local_server_down",
            Self::AuthFailed { .. } => "local_auth_failed",
            Self::ModelMissing { .. } => "local_model_missing",
        }
    }

    /// The exact command/instruction the user needs to run to recover.
    fn fix_command(&self) -> String {
        match self {
            Self::ServerDown { provider } => format!("/local start {}", provider.key()),
            Self::AuthFailed { provider } => match provider {
                LocalProvider::Ollama => "Set OLLAMA_API_KEY for the configured Ollama endpoint".to_string(),
                LocalProvider::LmStudio => "Set LMSTUDIO_API_KEY to a valid LM Studio API token".to_string(),
                LocalProvider::LlamaCpp => "Set LLAMACPP_API_KEY to a valid llama.cpp API key".to_string(),
            },
            Self::ModelMissing { provider, model } => match provider {
                LocalProvider::Ollama => format!("ollama pull {model}"),
                LocalProvider::LmStudio => format!("lms load {model}"),
                LocalProvider::LlamaCpp => {
                    format!("load '{model}' in llama.cpp (set LLAMACPP_MODEL_PATH and run /local start llamacpp)")
                }
            },
        }
    }

    /// Human-readable recovery instruction (used in logs/troubleshooting).
    fn recovery_hint(&self) -> String {
        match self {
            Self::ServerDown { provider } => format!(
                "{} server is not running. Start it with `/local start {}` (or the app/CLI), \
                 then retry.",
                provider.display_name(),
                provider.key()
            ),
            Self::AuthFailed { provider } => format!(
                "{} server rejected the configured credentials. Fix: {}",
                provider.display_name(),
                self.fix_command()
            ),
            Self::ModelMissing { provider, model } => {
                format!("Model '{model}' is not available on {}. Fix: {}", provider.display_name(), self.fix_command())
            }
        }
    }

    /// Convert into a structured `LLMError` carrying the recovery code so the
    /// runloop can offer the user a one-tap fix.
    pub(crate) fn to_llm_error(&self, display: &str) -> LLMError {
        LLMError::Provider {
            message: self.recovery_hint(),
            metadata: Some(vtcode_commons::llm::LLMErrorMetadata::new(
                display,
                None,
                Some(self.code().to_string()),
                None,
                None,
                None,
                None,
            )),
        }
    }
}

pub(crate) fn is_cloud_ollama_model(model: &str) -> bool {
    // Ollama cloud tags are suffixes (`:cloud`, `-cloud`); a substring match
    // would misclassify local models like `my-cloud-llama:8b`.
    let lower = model.to_ascii_lowercase();
    lower.ends_with(":cloud")
        || lower.ends_with("-cloud")
        || lower.rsplit_once(':').is_some_and(|(name, _tag)| name.ends_with("-cloud"))
}

/// Resolve the model that should actually be used for the request.
///
/// Returns the (possibly substituted) model id, or a [`LocalReadinessError`]
/// describing what is wrong. An explicit, non-empty `requested` model that is
/// not available is always reported as missing (with the recovery command) —
/// we never silently swap an explicit selection for a different loaded model.
/// Only when *no* model is specified (empty request) do we fall back to the
/// single loaded model.
pub(crate) async fn resolve_local_model(
    config: &LocalServerConfig,
    requested: &str,
) -> Result<String, LocalReadinessError> {
    let provider = config.provider();
    if provider == LocalProvider::Ollama && is_cloud_ollama_model(requested) {
        return Ok(requested.to_string());
    }

    let status = probe_with_config(config).await;
    if status.auth_failed {
        return Err(LocalReadinessError::AuthFailed { provider });
    }
    if !status.running {
        return Err(LocalReadinessError::ServerDown { provider });
    }

    let models = cached_models(config).await;

    match models {
        Some(list) if !list.is_empty() => {
            if list.iter().any(|m| m == requested) {
                return Ok(requested.to_string());
            }
            if requested.trim().is_empty() && list.len() == 1 {
                return Ok(list[0].clone());
            }
            Err(LocalReadinessError::ModelMissing { provider, model: requested.to_string() })
        }
        // Server is up but we could not enumerate models: trust the request id
        // rather than blocking the user with a false negative.
        _ => Ok(requested.to_string()),
    }
}

async fn cached_models(config: &LocalServerConfig) -> Option<Vec<String>> {
    let key = (config.provider(), config.base_url().to_string());
    {
        let guard = READINESS_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.get(&key)
            && entry.verified_at.elapsed() < READINESS_CACHE_TTL
        {
            return Some(entry.models.clone());
        }
    }

    let fetched = fetch_models(config).await;
    if let Ok(models) = fetched {
        if let Ok(mut guard) = READINESS_CACHE.lock() {
            guard.insert(
                key,
                CacheEntry {
                    verified_at: Instant::now(),
                    models: models.clone(),
                },
            );
        }
        Some(models)
    } else {
        None
    }
}

async fn fetch_models(config: &LocalServerConfig) -> anyhow::Result<Vec<String>> {
    let base = Some(config.base_url().to_string());
    let api_key = config.api_key().map(str::to_string);
    match config.provider() {
        LocalProvider::Ollama => fetch_ollama_models_with_auth(base, api_key).await,
        LocalProvider::LmStudio => fetch_lmstudio_models_with_auth(base, api_key).await,
        LocalProvider::LlamaCpp => fetch_llamacpp_models_with_auth(base, api_key).await,
    }
}

/// Clear the cached readiness state (used by tests and after a server lifecycle
/// change so a subsequent generation re-probes immediately).
pub(crate) fn invalidate_readiness_cache() {
    if let Ok(mut guard) = READINESS_CACHE.lock() {
        guard.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_command_for_server_down() {
        let err = LocalReadinessError::ServerDown { provider: LocalProvider::Ollama };
        assert_eq!(err.code(), "local_server_down");
        assert_eq!(err.fix_command(), "/local start ollama");
    }

    #[test]
    fn auth_failure_has_actionable_credential_hint() {
        let err = LocalReadinessError::AuthFailed { provider: LocalProvider::LmStudio };
        assert_eq!(err.code(), "local_auth_failed");
        assert!(err.fix_command().contains("LMSTUDIO_API_KEY"));
    }

    #[test]
    fn fix_command_for_missing_model() {
        let ollama = LocalReadinessError::ModelMissing {
            provider: LocalProvider::Ollama,
            model: "gpt-oss:20b".to_string(),
        };
        assert_eq!(ollama.fix_command(), "ollama pull gpt-oss:20b");
        assert_eq!(ollama.code(), "local_model_missing");

        let lm = LocalReadinessError::ModelMissing {
            provider: LocalProvider::LmStudio,
            model: "my-model".to_string(),
        };
        assert_eq!(lm.fix_command(), "lms load my-model");
    }

    #[test]
    fn cloud_ollama_models_bypass_check() {
        assert!(is_cloud_ollama_model("deepseek-flash:cloud"));
        assert!(is_cloud_ollama_model("glm-5.2-cloud"));
        assert!(is_cloud_ollama_model("glm-5.2-cloud:latest"));
        assert!(!is_cloud_ollama_model("gpt-oss:20b"));
        assert!(!is_cloud_ollama_model("my-cloud-llama:8b"));
        assert!(!is_cloud_ollama_model("inkling-2-mini:26b-a5b"));
    }

    #[tokio::test]
    async fn readiness_cache_isolated_by_endpoint() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, ResponseTemplate};

        let Some(first) = crate::providers::test_support::start_mock_server_or_skip().await else {
            return;
        };
        let Some(second) = crate::providers::test_support::start_mock_server_or_skip().await else {
            return;
        };
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "models": [{"name": "first-model"}]
            })))
            .mount(&first)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "models": [{"name": "second-model"}]
            })))
            .mount(&second)
            .await;

        let first_config = LocalServerConfig::new(LocalProvider::Ollama, Some(first.uri()), None);
        let second_config = LocalServerConfig::new(LocalProvider::Ollama, Some(second.uri()), None);
        assert_eq!(cached_models(&first_config).await, Some(vec!["first-model".to_string()]));
        assert_eq!(cached_models(&second_config).await, Some(vec!["second-model".to_string()]));
    }
}
