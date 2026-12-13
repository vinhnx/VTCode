//! Per-backend probe, start, stop, and capability implementations.

use super::*;

// ---------------------------------------------------------------------------
// Probe implementations
// ---------------------------------------------------------------------------

pub(super) async fn probe_ollama(config: &LocalServerConfig) -> LocalServerStatus {
    let base = config.host_root();
    let client = vtcode_commons::http::create_client_with_timeout(PROBE_TIMEOUT);

    // Check /api/tags for availability + models
    let tags_url = format!("{}/api/tags", base.trim_end_matches('/'));
    let tags_resp = match config.authorize(client.get(&tags_url)).send().await {
        Ok(resp) => resp,
        Err(e) => {
            let mut s = LocalServerStatus::not_running(config, e.to_string());
            if is_managed_running(LocalProvider::Ollama) {
                s.error = Some("Managed process exists but server not responding yet".into());
            }
            return s;
        }
    };

    if !tags_resp.status().is_success() {
        let mut status = LocalServerStatus::not_running(config, format!("HTTP {}", tags_resp.status()));
        status.auth_failed = tags_resp.status() == reqwest::StatusCode::UNAUTHORIZED;
        return status;
    }

    let available_models = vtcode_commons::http_body::read_json_limited::<OllamaTagsResponse>(
        tags_resp,
        vtcode_commons::http_body::API_BODY_LIMIT_BYTES,
    )
    .await
    .map(|r| r.models.into_iter().map(|m| m.name).collect())
    .unwrap_or_default();

    // Check /api/ps for running models
    let ps_url = format!("{}/api/ps", base.trim_end_matches('/'));
    let running_models = parse_json_opt::<OllamaPsResponse>(config.authorize(client.get(&ps_url)).send().await.ok())
        .await
        .map(|r| r.models.into_iter().map(|m| m.name).collect())
        .unwrap_or_default();

    // Check /api/version
    let version_url = format!("{}/api/version", base.trim_end_matches('/'));
    let version = parse_json_opt::<OllamaVersionResponse>(config.authorize(client.get(&version_url)).send().await.ok())
        .await
        .and_then(|r| r.version);

    LocalServerStatus {
        provider: LocalProvider::Ollama,
        running: true,
        endpoint: config.base_url.clone(),
        available_models,
        running_models,
        version,
        error: None,
        auth_failed: false,
    }
}

pub(super) async fn probe_lmstudio(config: &LocalServerConfig) -> LocalServerStatus {
    let models = crate::providers::lmstudio::fetch_lmstudio_model_info(
        Some(config.base_url().to_string()),
        config.api_key().map(str::to_string),
    )
    .await;

    match models {
        Ok(models) => LocalServerStatus {
            provider: LocalProvider::LmStudio,
            running: true,
            endpoint: config.base_url.clone(),
            running_models: models
                .iter()
                .filter(|model| model.loaded == Some(true))
                .map(|model| model.id.clone())
                .collect(),
            available_models: models.into_iter().map(|model| model.id).collect(),
            version: None,
            error: None,
            auth_failed: false,
        },
        Err(error) => {
            let mut status = LocalServerStatus::not_running(config, error.to_string());
            status.auth_failed = error.to_string().contains("401");
            status
        }
    }
}

pub(super) async fn probe_llamacpp(config: &LocalServerConfig) -> LocalServerStatus {
    let primary = probe_llamacpp_at(config).await;
    if primary.running || config.has_explicit_base_url() {
        return primary;
    }

    let modern = config.with_base_url(urls::LLAMACPP_MODERN_API_BASE.to_string());
    let fallback = probe_llamacpp_at(&modern).await;
    if fallback.running { fallback } else { primary }
}

async fn probe_llamacpp_at(config: &LocalServerConfig) -> LocalServerStatus {
    let base = config.host_root();
    let client = vtcode_commons::http::create_client_with_timeout(PROBE_TIMEOUT);

    // Check /health
    let health_url = format!("{}/health", base.trim_end_matches('/'));
    let health_resp = match config.authorize(client.get(&health_url)).send().await {
        Ok(resp) => resp,
        Err(e) => return LocalServerStatus::not_running(config, e.to_string()),
    };

    if !health_resp.status().is_success() {
        let mut status = LocalServerStatus::not_running(config, format!("HTTP {}", health_resp.status()));
        status.auth_failed = health_resp.status() == reqwest::StatusCode::UNAUTHORIZED;
        return status;
    }

    let models_url = format!("{}/models", config.base_url().trim_end_matches('/'));
    let models_response = config.authorize(client.get(&models_url)).send().await;
    let available_models = match models_response {
        Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
            let mut status = LocalServerStatus::not_running(config, "HTTP 401".to_string());
            status.auth_failed = true;
            return status;
        }
        Ok(response) => parse_json_opt::<LlamaCppModelsResponse>(Some(response))
            .await
            .map(|r| r.data.into_iter().map(|m| m.id).collect())
            .unwrap_or_default(),
        Err(error) => {
            return LocalServerStatus::not_running(config, error.to_string());
        }
    };

    LocalServerStatus {
        provider: LocalProvider::LlamaCpp,
        running: true,
        endpoint: config.base_url.clone(),
        available_models,
        running_models: Vec::new(),
        version: None,
        error: None,
        auth_failed: false,
    }
}

// ---------------------------------------------------------------------------
// Start implementations
// ---------------------------------------------------------------------------

pub(super) async fn start_ollama() -> Result<String> {
    let caps = caps_ollama();
    if !caps.binary_found {
        anyhow::bail!(
            "Ollama is not installed. Install with: brew install ollama\n\
             Or visit: https://github.com/ollama/ollama?tab=readme-ov-file"
        );
    }

    // Check if already running
    let status = probe(LocalProvider::Ollama).await;
    if status.running {
        return Ok("Ollama is already running.".to_string());
    }

    let binary = caps.binary_path.unwrap_or_else(|| "ollama".to_string());
    let mut cmd = provider_tokio_command(&binary, None, &[]);
    cmd.arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .with_context(|| format!("Failed to start Ollama with `{binary} serve`"))?;

    store_managed_child(LocalProvider::Ollama, child);

    // Wait for it to become ready
    wait_for_ready(LocalProvider::Ollama, Duration::from_secs(10)).await?;

    Ok("Ollama server started.".to_string())
}

pub(super) async fn start_lmstudio() -> Result<String> {
    let caps = caps_lmstudio();
    if !caps.binary_found {
        anyhow::bail!(
            "LM Studio CLI (lms) not found.\n\
             Install LM Studio from https://lmstudio.ai/download\n\
             The lms CLI ships with the app."
        );
    }

    // Check if already running
    let status = probe(LocalProvider::LmStudio).await;
    if status.running {
        return Ok("LM Studio server is already running.".to_string());
    }

    let binary = caps.binary_path.unwrap_or_else(|| "lms".to_string());
    let mut command = provider_tokio_command(&binary, None, &[]);
    let output = command
        .args(["server", "start"])
        .output()
        .await
        .with_context(|| format!("Failed to run `{binary} server start`"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("lms server start failed: {}", stderr.trim());
    }

    // Wait for it to become ready
    wait_for_ready(LocalProvider::LmStudio, Duration::from_secs(10)).await?;

    Ok("LM Studio server started.".to_string())
}

pub(super) async fn start_llamacpp() -> Result<String> {
    let caps = caps_llamacpp();
    if !caps.binary_found {
        anyhow::bail!(
            "llama-server binary not found.\n\
             Install from https://llama.app\n\
             Or set {}=/path/to/llama-server",
            env_vars::LLAMACPP_BINARY_PATH
        );
    }

    // Check if already running
    let status = probe(LocalProvider::LlamaCpp).await;
    if status.running {
        return Ok("llama.cpp server is already running.".to_string());
    }

    let model_path = std::env::var(env_vars::LLAMACPP_MODEL_PATH)
        .ok()
        .filter(|v| !v.trim().is_empty());
    let model_path = match model_path {
        Some(path) => path,
        None => anyhow::bail!(
            "Set {}=/path/to/model.gguf to enable auto-start for llama.cpp",
            env_vars::LLAMACPP_MODEL_PATH
        ),
    };

    let binary = caps.binary_path.unwrap_or_else(|| "llama-server".to_string());
    let port = extract_port(&LocalProvider::LlamaCpp.base_url()).unwrap_or(LocalProvider::LlamaCpp.default_port());

    let mut args = vec!["-m".to_string(), model_path, "--port".to_string(), port.to_string()];
    if let Ok(extra) = std::env::var(env_vars::LLAMACPP_EXTRA_ARGS)
        && !extra.trim().is_empty()
    {
        args.extend(shell_words::split(&extra).unwrap_or_default());
    }

    let mut cmd = provider_tokio_command(&binary, None, &[]);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .with_context(|| format!("Failed to start llama-server (`{binary} -m <model> --port {port}`)"))?;

    store_managed_child(LocalProvider::LlamaCpp, child);

    // Wait for it to become ready
    wait_for_ready(LocalProvider::LlamaCpp, Duration::from_secs(30)).await?;

    Ok("llama.cpp server started.".to_string())
}

// ---------------------------------------------------------------------------
// Stop implementations
// ---------------------------------------------------------------------------

pub(super) async fn stop_ollama() -> Result<String> {
    if let Some(mut child) = take_managed_child(LocalProvider::Ollama) {
        child.kill().await.ok();
        return Ok("Ollama server stopped.".to_string());
    }

    // No managed process; check if it's running externally
    let status = probe(LocalProvider::Ollama).await;
    if !status.running {
        return Ok("Ollama is not running.".to_string());
    }

    anyhow::bail!(
        "Ollama is running but was not started by VT Code.\n\
         Stop it manually or kill the process."
    )
}

pub(super) async fn stop_lmstudio() -> Result<String> {
    let caps = caps_lmstudio();
    if !caps.binary_found {
        return Ok("LM Studio CLI not found; nothing to stop.".to_string());
    }

    let status = probe(LocalProvider::LmStudio).await;
    if !status.running {
        return Ok("LM Studio server is not running.".to_string());
    }

    let binary = caps.binary_path.unwrap_or_else(|| "lms".to_string());
    let mut command = provider_tokio_command(&binary, None, &[]);
    let output = command
        .args(["server", "stop"])
        .output()
        .await
        .with_context(|| format!("Failed to run `{binary} server stop`"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("lms server stop failed: {}", stderr.trim());
    }

    Ok("LM Studio server stopped.".to_string())
}

pub(super) async fn stop_llamacpp() -> Result<String> {
    // Try our own managed child first
    if let Some(mut child) = take_managed_child(LocalProvider::LlamaCpp) {
        child.kill().await.ok();
        return Ok("llama.cpp server stopped.".to_string());
    }

    // Check if running externally
    let status = probe(LocalProvider::LlamaCpp).await;
    if !status.running {
        return Ok("llama.cpp server is not running.".to_string());
    }

    anyhow::bail!(
        "llama.cpp is running but was not started by VT Code.\n\
         Stop it manually or kill the process."
    )
}

// ---------------------------------------------------------------------------
// Capabilities
// ---------------------------------------------------------------------------

pub(super) fn caps_ollama() -> LocalServerCapabilities {
    let (found, path) = find_binary("ollama");
    LocalServerCapabilities {
        can_start: found,
        can_stop: is_managed_running(LocalProvider::Ollama),
        binary_found: found,
        binary_name: "ollama",
        binary_path: path,
    }
}

pub(super) fn caps_lmstudio() -> LocalServerCapabilities {
    // Try `lms` on PATH, then fallback to ~/.lmstudio/bin/lms
    let (found, path) = find_binary("lms");
    let (found, path) = if !found {
        find_lms_fallback().unwrap_or((false, None))
    } else {
        (found, path)
    };
    LocalServerCapabilities {
        can_start: found,
        can_stop: found,
        binary_found: found,
        binary_name: "lms",
        binary_path: path,
    }
}

pub(super) fn caps_llamacpp() -> LocalServerCapabilities {
    // Check LLAMACPP_BINARY_PATH first, then PATH
    let (found, path) = if let Ok(explicit) = std::env::var(env_vars::LLAMACPP_BINARY_PATH) {
        if !explicit.trim().is_empty() && std::path::Path::new(explicit.trim()).exists() {
            (true, Some(explicit.trim().to_string()))
        } else {
            find_binary("llama-server")
        }
    } else {
        find_binary("llama-server")
    };

    LocalServerCapabilities {
        can_start: found
            && std::env::var(env_vars::LLAMACPP_MODEL_PATH)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .is_some(),
        can_stop: is_managed_running(LocalProvider::LlamaCpp),
        binary_found: found,
        binary_name: "llama-server",
        binary_path: path,
    }
}
