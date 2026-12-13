//! HTTP model discovery and server health probing for llama.cpp.
//!
//! Extracted verbatim from the original monolithic `llamacpp.rs`. Owns the
//! `/v1/models` fetch, the `ServerProbe` result enum, and the `/health` probe
//! loop that classifies a server as ready / loading / unavailable.

use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::providers::local_server::{LocalProvider, LocalServerConfig};

use vtcode_config::constants::urls;

use super::LLAMACPP_CONNECTION_ERROR;

#[derive(Debug, Deserialize, Serialize)]
struct LlamaCppModelsResponse {
    data: Vec<LlamaCppModel>,
}

#[derive(Debug, Deserialize, Serialize)]
struct LlamaCppModel {
    id: String,
}

#[derive(Debug)]
pub(super) enum ServerProbe {
    Ready(Vec<String>),
    Loading,
    Unavailable(String),
}

pub async fn fetch_llamacpp_models(base_url: Option<String>) -> Result<Vec<String>, anyhow::Error> {
    fetch_llamacpp_models_with_auth(base_url, std::env::var("LLAMACPP_API_KEY").ok()).await
}

pub(crate) async fn fetch_llamacpp_models_with_auth(
    base_url: Option<String>,
    api_key: Option<String>,
) -> Result<Vec<String>, anyhow::Error> {
    let config = LocalServerConfig::new(LocalProvider::LlamaCpp, base_url, api_key);
    let primary = fetch_llamacpp_models_at(&config).await;
    if primary.is_ok() || config.has_explicit_base_url() {
        return primary;
    }

    let modern = config.with_base_url(urls::LLAMACPP_MODERN_API_BASE.to_string());
    match fetch_llamacpp_models_at(&modern).await {
        Ok(models) => Ok(models),
        Err(_) => primary,
    }
}

async fn fetch_llamacpp_models_at(config: &LocalServerConfig) -> Result<Vec<String>, anyhow::Error> {
    let models_url = format!("{}/models", config.base_url().trim_end_matches('/'));
    let client = vtcode_commons::http::create_client_with_timeout(Duration::from_secs(5));
    let response = config
        .authorize(client.get(&models_url).header("Content-Type", "application/json"))
        .send()
        .await
        .map_err(|e| {
            // Connection refused is expected when llama.cpp isn't running —
            // debug-level to keep startup quiet. Error is still propagated.
            tracing::debug!("Failed to connect to llama.cpp server: {e:?}");
            anyhow::anyhow!(LLAMACPP_CONNECTION_ERROR)
        })?;

    if !response.status().is_success() {
        return Err(anyhow::anyhow!(
            "Failed to fetch llama.cpp models: HTTP {}. {}",
            response.status(),
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                "Ensure llama-server is running and exposing the OpenAI-compatible /v1 API."
            } else {
                ""
            }
        ));
    }

    let models_response: LlamaCppModelsResponse =
        vtcode_commons::http_body::read_json_limited(response, vtcode_commons::http_body::API_BODY_LIMIT_BYTES)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to parse llama.cpp models response: {e}"))?;

    Ok(models_response.data.into_iter().map(|model| model.id).collect())
}

pub(super) async fn probe_server(base_url: &str, api_key: Option<&str>) -> ServerProbe {
    let config =
        LocalServerConfig::new(LocalProvider::LlamaCpp, Some(base_url.to_string()), api_key.map(str::to_string));
    let host_root = config.host_root();
    let health_url = format!("{}/health", host_root.trim_end_matches('/'));
    let client = vtcode_commons::http::create_client_with_timeout(Duration::from_secs(5));

    let response = match config.authorize(client.get(&health_url)).send().await {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!("llama.cpp health probe failed for {health_url}: {error}");
            return ServerProbe::Unavailable(LLAMACPP_CONNECTION_ERROR.to_string());
        }
    };

    if response.status().is_success() {
        return probe_reported_model(base_url, api_key).await;
    }

    let status = response.status();
    let body = crate::providers::common::read_provider_error_body(response).await;
    if status == reqwest::StatusCode::SERVICE_UNAVAILABLE && body.to_ascii_lowercase().contains("loading") {
        return ServerProbe::Loading;
    }

    if status == reqwest::StatusCode::NOT_FOUND {
        return probe_reported_model(base_url, api_key).await;
    }

    ServerProbe::Unavailable(format!(
        "llama.cpp health check failed with HTTP {}{}",
        status,
        if body.trim().is_empty() {
            String::new()
        } else {
            format!(": {}", body.trim())
        }
    ))
}

/// Fetch `/v1/models` and classify the result. Extracted from the two
/// duplicated inline blocks in `probe_server` (HTTP 200 success path and the
/// 404 fallback path), which were byte-identical aside from their call site.
async fn probe_reported_model(base_url: &str, api_key: Option<&str>) -> ServerProbe {
    match fetch_llamacpp_models_with_auth(Some(base_url.to_string()), api_key.map(str::to_string)).await {
        Ok(models) if !models.is_empty() => ServerProbe::Ready(models),
        Ok(_) => ServerProbe::Unavailable(
            "llama.cpp is running but did not report any loaded models from /v1/models.".to_string(),
        ),
        Err(error) => ServerProbe::Unavailable(error.to_string()),
    }
}
