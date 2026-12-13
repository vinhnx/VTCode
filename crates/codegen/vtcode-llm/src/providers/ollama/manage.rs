//! Ollama server readiness: local install checks, tag discovery, and model listing.

use super::*;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use vtcode_config::constants::{env_vars, models, urls};

use crate::providers::common::override_base_url;

/// Adapted from OpenAI Codex's codex-ollama/src/lib.rs
pub(super) async fn ensure_oss_ready(model: Option<&str>, base_url: Option<String>) -> std::io::Result<()> {
    let target_model = model.unwrap_or(models::ollama::DEFAULT_MODEL);

    let resolved_base_url = override_base_url(urls::OLLAMA_API_BASE, base_url, Some(env_vars::OLLAMA_BASE_URL));

    // Verify local Ollama is reachable
    let ollama_client = OllamaClient::try_from_base_url(&resolved_base_url).await?;

    // If the model is not present locally, pull it
    match ollama_client.fetch_models().await {
        Ok(existing_models) => {
            if !existing_models.iter().any(|m| m == target_model) {
                tracing::info!("Model '{target_model}' not found locally, pulling...");
                let mut reporter = CliPullProgressReporter::new();
                ollama_client.pull_with_reporter(target_model, &mut reporter).await?;
            }
        }
        Err(e) => {
            tracing::warn!("Failed to list Ollama models: {e}");
            // Continue anyway; model might exist but listing failed
        }
    }

    Ok(())
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct OllamaTagsResponse {
    pub(super) models: Vec<OllamaTag>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct OllamaTag {
    pub(super) name: Option<String>,
    pub(super) model: Option<String>,
    pub(super) modified_at: Option<String>,
    pub(super) size: Option<u64>,
    pub(super) digest: Option<String>,
    pub(super) details: Option<OllamaModelDetails>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct OllamaModelDetails {
    pub(super) format: Option<String>,
    pub(super) family: Option<String>,
    pub(super) families: Option<Vec<String>>,
    pub(super) parameter_size: Option<String>,
    pub(super) quantization_level: Option<String>,
}

pub(super) fn ollama_model_name_from_fields<'a>(name: Option<&'a str>, model: Option<&'a str>) -> Option<&'a str> {
    name.or(model).map(str::trim).filter(|value| !value.is_empty())
}

pub(super) const OLLAMA_CONNECTION_ERROR: &str = "No running Ollama server detected. Start it with: `ollama serve` (after installing)\n\
     Install instructions: https://github.com/ollama/ollama?tab=readme-ov-file";

/// Fetches available Ollama models from the configured endpoint.
pub async fn fetch_ollama_models(base_url: Option<String>) -> Result<Vec<String>, anyhow::Error> {
    fetch_ollama_models_with_auth(base_url, std::env::var("OLLAMA_API_KEY").ok()).await
}

/// Fetches available Ollama models with explicit endpoint credentials.
pub async fn fetch_ollama_models_with_auth(
    base_url: Option<String>,
    api_key: Option<String>,
) -> Result<Vec<String>, anyhow::Error> {
    // Route through LocalServerConfig so endpoint resolution and the
    // loopback credential policy have exactly one owner.
    let config = super::super::local_server::LocalServerConfig::new(LocalProvider::Ollama, base_url, api_key);
    let tags_url = format!("{}/api/tags", config.base_url().trim_end_matches('/'));
    let client = vtcode_commons::http::create_client_with_timeout(std::time::Duration::from_secs(5));
    let request = config.authorize(client.get(&tags_url).header("Content-Type", "application/json"));

    // Make GET request to fetch models
    let response = request.send().await.map_err(|e| {
        // Connection refused is the expected state when Ollama isn't
        // running — log at debug so startup stays quiet for users without
        // local servers. The error is still propagated to the caller.
        tracing::debug!("Failed to connect to Ollama server: {e:?}");
        anyhow::anyhow!(OLLAMA_CONNECTION_ERROR)
    })?;

    if !response.status().is_success() {
        return Err(anyhow::anyhow!(
            "Failed to fetch Ollama models: HTTP {}. {}",
            response.status(),
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                "Ensure Ollama server is running."
            } else {
                ""
            }
        ));
    }

    // Parse the response
    let tags_response: OllamaTagsResponse =
        vtcode_commons::http_body::read_json_limited(response, vtcode_commons::http_body::API_BODY_LIMIT_BYTES)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to parse Ollama models response: {e}"))?;

    // Extract model names
    let model_names: Vec<String> = tags_response
        .models
        .into_iter()
        .filter_map(|model| {
            ollama_model_name_from_fields(model.name.as_deref(), model.model.as_deref()).map(str::to_string)
        })
        .collect();

    Ok(model_names)
}
