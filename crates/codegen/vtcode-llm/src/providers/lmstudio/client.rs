/// High-level LM Studio client for server interaction and model management.
///
/// Supports both LM Studio native REST API (`/api/v1/*`) and OpenAI-compatible
/// endpoints (`/v1/*`). The native API provides enhanced features like model
/// management (load/unload) and richer model metadata.
///
/// See: https://lmstudio.ai/docs/developer
use std::io;
use std::path::Path;

#[cfg(test)]
use serde_json::Value as JsonValue;

use crate::process_env::provider_std_command;

pub(crate) const LMSTUDIO_CONNECTION_ERROR: &str =
    "LM Studio is not responding. Install from https://lmstudio.ai/download and run 'lms server start'.";

/// Client for interacting with a local LM Studio instance.
///
/// Supports both native REST API (`/api/v1/*`) and OpenAI-compatible endpoints (`/v1/*`).
#[derive(Clone, Debug)]
pub struct LMStudioClient {
    client: reqwest::Client,
    base_url: String,
    /// Use native REST API endpoints (default: false, uses OpenAI-compatible endpoints)
    use_native_api: bool,
}

impl LMStudioClient {
    /// Create a client from a base URL and verify the server is reachable.
    #[cfg(test)]
    async fn try_from_base_url(base_url: &str) -> io::Result<Self> {
        Self::try_from_base_url_with_api_version(base_url, false).await
    }

    /// Create a client with explicit API version selection.
    ///
    /// - `use_native_api = false`: Use OpenAI-compatible endpoints at `/v1/*` (default)
    /// - `use_native_api = true`: Use native REST API at `/api/v1/*`
    #[cfg(test)]
    async fn try_from_base_url_with_api_version(base_url: &str, use_native_api: bool) -> io::Result<Self> {
        // A connect-only timeout leaves `check_server`/`fetch_models` unbounded
        // when LM Studio accepts the socket but stalls; use the installed
        // request budget so model discovery cannot hang the picker.
        let client = vtcode_commons::http::create_default_client();

        let instance = Self {
            client,
            base_url: base_url.to_string(),
            use_native_api,
        };

        instance.check_server().await?;
        Ok(instance)
    }

    /// Get the models endpoint URL based on API version.
    #[cfg(test)]
    fn models_endpoint(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if self.use_native_api {
            format!("{base}/api/v1/models")
        } else {
            format!("{base}/v1/models")
        }
    }

    /// Verify that the server is reachable.
    #[cfg(test)]
    async fn check_server(&self) -> io::Result<()> {
        let url = self.models_endpoint();
        let response = self.client.get(&url).send().await;

        if let Ok(resp) = response {
            if resp.status().is_success() {
                Ok(())
            } else {
                Err(io::Error::other(format!("Server returned error: {} {LMSTUDIO_CONNECTION_ERROR}", resp.status())))
            }
        } else {
            Err(io::Error::other(LMSTUDIO_CONNECTION_ERROR))
        }
    }

    /// Fetch the list of model IDs available on the server.
    #[cfg(test)]
    async fn fetch_models(&self) -> io::Result<Vec<String>> {
        let url = self.models_endpoint();
        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| io::Error::other(format!("Request failed: {e}")))?;

        if response.status().is_success() {
            let json: JsonValue =
                vtcode_commons::http_body::read_json_limited(response, vtcode_commons::http_body::API_BODY_LIMIT_BYTES)
                    .await
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("JSON parse error: {e}")))?;

            let (array_key, id_key) = if self.use_native_api {
                ("models", "key")
            } else {
                ("data", "id")
            };
            let models = json[array_key]
                .as_array()
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, format!("No '{array_key}' array in response"))
                })?
                .iter()
                .filter_map(|model| model[id_key].as_str())
                .map(ToString::to_string)
                .collect();

            Ok(models)
        } else {
            Err(io::Error::other(format!("Failed to fetch models: {}", response.status())))
        }
    }

    /// Load a model into memory (pre-loads for faster inference).
    ///
    /// Uses native REST API `/api/v1/models/load` when `use_native_api` is true,
    /// otherwise sends a minimal request via `/v1/chat/completions`.
    pub async fn load_model(&self, model: &str) -> io::Result<()> {
        if self.use_native_api {
            let url = format!("{}/api/v1/models/load", self.base_url.trim_end_matches('/'));
            let request_body = serde_json::json!({
                "model": model
            });

            let response = self
                .client
                .post(&url)
                .header("Content-Type", "application/json")
                .json(&request_body)
                .send()
                .await
                .map_err(|e| io::Error::other(format!("Request failed: {e}")))?;

            if response.status().is_success() {
                tracing::info!("Successfully loaded model '{model}' via native API");
                Ok(())
            } else {
                Err(io::Error::other(format!("Failed to load model: {}", response.status())))
            }
        } else {
            // Use OpenAI-compatible endpoint with minimal chat completion
            let url = format!("{}/v1/chat/completions", self.base_url.trim_end_matches('/'));
            let request_body = serde_json::json!({
                "model": model,
                "messages": [{"role": "user", "content": "hi"}],
                "max_tokens": 1
            });

            let response = self
                .client
                .post(&url)
                .header("Content-Type", "application/json")
                .json(&request_body)
                .send()
                .await
                .map_err(|e| io::Error::other(format!("Request failed: {e}")))?;

            if response.status().is_success() {
                tracing::info!("Successfully loaded model '{model}'");
                Ok(())
            } else {
                Err(io::Error::other(format!("Failed to load model: {}", response.status())))
            }
        }
    }

    /// Unload a model from memory (native REST API only).
    ///
    /// This endpoint requires `use_native_api = true`.
    pub async fn unload_model(&self, model: &str) -> io::Result<()> {
        if !self.use_native_api {
            return Err(io::Error::other("Model unload requires native API (use_native_api = true)"));
        }

        let url = format!("{}/api/v1/models/unload", self.base_url.trim_end_matches('/'));
        let request_body = serde_json::json!({
            "instance_id": model
        });

        let response = self
            .client
            .post(&url)
            .header("Content-Type", "application/json")
            .json(&request_body)
            .send()
            .await
            .map_err(|e| io::Error::other(format!("Request failed: {e}")))?;

        if response.status().is_success() {
            tracing::info!("Successfully unloaded model '{model}'");
            Ok(())
        } else {
            Err(io::Error::other(format!("Failed to unload model: {}", response.status())))
        }
    }

    /// Find the `lms` CLI tool, checking PATH and fallback locations.
    fn find_lms() -> io::Result<String> {
        Self::find_lms_with_home_dir(None)
    }

    /// Find `lms` CLI with an optional home directory override (for testing).
    fn find_lms_with_home_dir(home_dir: Option<&str>) -> io::Result<String> {
        // First try 'lms' in PATH
        if which::which("lms").is_ok() {
            return Ok("lms".to_string());
        }

        // Platform-specific fallback paths
        let home = match home_dir {
            Some(dir) => dir.to_string(),
            None => {
                #[cfg(unix)]
                {
                    std::env::var("HOME").unwrap_or_default()
                }
                #[cfg(windows)]
                {
                    std::env::var("USERPROFILE").unwrap_or_default()
                }
            }
        };

        #[cfg(unix)]
        let fallback_path = format!("{home}/.lmstudio/bin/lms");
        #[cfg(windows)]
        let fallback_path = format!("{home}/.lmstudio/bin/lms.exe");

        if Path::new(&fallback_path).exists() {
            Ok(fallback_path)
        } else {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "LM Studio not found. Please install LM Studio from https://lmstudio.ai/",
            ))
        }
    }

    /// Download a model using the `lms` CLI tool.
    pub async fn download_model(&self, model: &str) -> io::Result<()> {
        let lms = Self::find_lms()?;
        tracing::info!(model, "downloading model");

        // `Command::status()` blocks until the `lms get` subprocess exits; run
        // it off the async executor so it cannot stall Tokio workers. See `# Blocking`
        // docs in `src/agent/runloop/git.rs`.
        let model = model.to_string();
        let lms_for_task = lms.clone();
        let model_for_task = model.clone();
        let status = tokio::task::spawn_blocking(move || {
            provider_std_command(&lms_for_task, None, &[])
                .args(["get", "--yes", &model_for_task])
                .stdout(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::null())
                .status()
        })
        .await
        .map_err(|e| io::Error::other(format!("Model download task panicked: {e}")))?
        .map_err(|e| io::Error::other(format!("Failed to execute '{lms} get --yes {model}': {e}")))?;

        if !status.success() {
            return Err(io::Error::other(format!(
                "Model download failed with exit code: {}",
                status.code().unwrap_or(-1)
            )));
        }

        tracing::info!("Successfully downloaded model '{model}'");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::providers::test_support::start_mock_server_or_skip;

    #[test]
    fn test_find_lms() {
        let result = LMStudioClient::find_lms();
        match result {
            Ok(_) => {
                // lms was found in PATH - that's fine
            }
            Err(e) => {
                // Expected error when LM Studio not installed
                assert!(e.to_string().contains("LM Studio not found"));
            }
        }
    }

    #[test]
    fn test_find_lms_with_mock_home() {
        // Test fallback path construction without touching env vars
        #[cfg(unix)]
        {
            let result = LMStudioClient::find_lms_with_home_dir(Some("/test/home"));
            if let Err(e) = result {
                assert!(e.to_string().contains("LM Studio not found"));
            }
        }
        #[cfg(windows)]
        {
            let result = LMStudioClient::find_lms_with_home_dir(Some("C:\\test\\home"));
            if let Err(e) = result {
                assert!(e.to_string().contains("LM Studio not found"));
            }
        }
    }

    #[tokio::test]
    async fn test_fetch_models_happy_path() {
        if std::env::var("CODEX_SANDBOX_NETWORK_DISABLED").is_ok() {
            return;
        }

        let Some(server) = start_mock_server_or_skip().await else {
            return;
        };
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/models"))
            .respond_with(
                wiremock::ResponseTemplate::new(200).set_body_raw(
                    serde_json::json!({
                        "data": [
                            {"id": "openai/gpt-oss-20b"},
                        ]
                    })
                    .to_string(),
                    "application/json",
                ),
            )
            .mount(&server)
            .await;

        let client = LMStudioClient::try_from_base_url(&server.uri()).await;
        assert!(client.is_ok());

        let client = client.unwrap();
        let models = client.fetch_models().await.expect("fetch models");
        assert!(models.contains(&"openai/gpt-oss-20b".to_string()));
    }

    #[tokio::test]
    async fn test_fetch_models_native_api() {
        if std::env::var("CODEX_SANDBOX_NETWORK_DISABLED").is_ok() {
            return;
        }

        let Some(server) = start_mock_server_or_skip().await else {
            return;
        };
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/api/v1/models"))
            .respond_with(
                wiremock::ResponseTemplate::new(200).set_body_raw(
                    serde_json::json!({
                        "models": [
                            {"key": "unsloth/Qwen4-35B-A3B-GGUF", "type": "llm", "loaded_instances": []},
                        ]
                    })
                    .to_string(),
                    "application/json",
                ),
            )
            .mount(&server)
            .await;

        let client = LMStudioClient::try_from_base_url_with_api_version(&server.uri(), true).await;
        assert!(client.is_ok());

        let client = client.unwrap();
        let models = client.fetch_models().await.expect("fetch models");
        assert!(models.contains(&"unsloth/Qwen4-35B-A3B-GGUF".to_string()));
    }

    #[tokio::test]
    async fn test_fetch_models_no_data_array() {
        if std::env::var("CODEX_SANDBOX_NETWORK_DISABLED").is_ok() {
            return;
        }

        let Some(server) = start_mock_server_or_skip().await else {
            return;
        };
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/models"))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_raw(serde_json::json!({}).to_string(), "application/json"),
            )
            .mount(&server)
            .await;

        let client = LMStudioClient::try_from_base_url(&server.uri()).await;
        let client = client.unwrap();
        let result = client.fetch_models().await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("No 'data' array in response"));
    }

    #[tokio::test]
    async fn test_check_server_happy_path() {
        if std::env::var("CODEX_SANDBOX_NETWORK_DISABLED").is_ok() {
            return;
        }

        let Some(server) = start_mock_server_or_skip().await else {
            return;
        };
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/models"))
            .respond_with(wiremock::ResponseTemplate::new(200))
            .mount(&server)
            .await;

        let result = LMStudioClient::try_from_base_url(&server.uri()).await;
        result.unwrap();
    }

    #[tokio::test]
    async fn test_check_server_error() {
        if std::env::var("CODEX_SANDBOX_NETWORK_DISABLED").is_ok() {
            return;
        }

        let Some(server) = start_mock_server_or_skip().await else {
            return;
        };
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/models"))
            .respond_with(wiremock::ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let result = LMStudioClient::try_from_base_url(&server.uri()).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Server returned error: 404"));
    }
}
