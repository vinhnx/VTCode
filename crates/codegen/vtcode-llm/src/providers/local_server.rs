use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use tokio::process::Child;

use crate::process_env::provider_tokio_command;
use vtcode_commons::local_backends;
use vtcode_config::constants::{env_vars, urls};

use super::common::override_base_url;

mod backends;

use backends::{
    caps_llamacpp, caps_lmstudio, caps_ollama, probe_llamacpp, probe_lmstudio, probe_ollama, start_llamacpp,
    start_lmstudio, start_ollama, stop_llamacpp, stop_lmstudio, stop_ollama,
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalProvider {
    Ollama,
    LmStudio,
    LlamaCpp,
}

impl LocalProvider {
    /// Shared static identity, owned by `vtcode-commons`. Runtime concerns
    /// (ports, probing, child processes) stay here.
    fn backend(self) -> &'static local_backends::LocalBackend {
        match self {
            Self::Ollama => local_backends::OLLAMA,
            Self::LmStudio => local_backends::LM_STUDIO,
            Self::LlamaCpp => local_backends::LLAMA_CPP,
        }
    }

    pub fn key(self) -> &'static str {
        self.backend().key
    }

    pub fn display_name(self) -> &'static str {
        self.backend().name
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match local_backends::from_key(key)?.key {
            "ollama" => Some(Self::Ollama),
            "lmstudio" => Some(Self::LmStudio),
            "llamacpp" => Some(Self::LlamaCpp),
            _ => None,
        }
    }

    pub fn all() -> &'static [LocalProvider] {
        &[Self::Ollama, Self::LmStudio, Self::LlamaCpp]
    }

    fn default_port(self) -> u16 {
        match self {
            Self::Ollama => 11434,
            Self::LmStudio => 1234,
            Self::LlamaCpp => 8080,
        }
    }

    fn default_base_url(self) -> &'static str {
        match self {
            Self::Ollama => urls::OLLAMA_API_BASE,
            Self::LmStudio => urls::LMSTUDIO_API_BASE,
            Self::LlamaCpp => urls::LLAMACPP_API_BASE,
        }
    }

    fn base_url_env(self) -> &'static str {
        match self {
            Self::Ollama => env_vars::OLLAMA_BASE_URL,
            Self::LmStudio => env_vars::LMSTUDIO_BASE_URL,
            Self::LlamaCpp => env_vars::LLAMACPP_BASE_URL,
        }
    }

    fn base_url(self) -> String {
        // Shared trim/empty-filter chain: no explicit override exists at
        // this call site, so resolution is env-first and default-fallback.
        override_base_url(self.default_base_url(), None, Some(self.base_url_env()))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LocalServerConfig {
    provider: LocalProvider,
    base_url: String,
    api_key: Option<String>,
    base_url_explicit: bool,
}

impl LocalServerConfig {
    pub(crate) fn new(provider: LocalProvider, base_url: Option<String>, api_key: Option<String>) -> Self {
        let env_base = provider.base_url_env();
        let base_url_explicit = base_url.as_deref().is_some_and(|value| !value.trim().is_empty())
            || std::env::var(env_base).is_ok_and(|value| !value.trim().is_empty());
        let resolved_base = override_base_url(provider.default_base_url(), base_url, Some(env_base));
        let mut normalized_key = api_key.and_then(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });

        // Ollama deliberately never sends cloud credentials to a loopback
        // endpoint. LM Studio and llama.cpp use local API tokens for auth.
        if provider == LocalProvider::Ollama && is_local_base_url(&resolved_base) {
            normalized_key = None;
        }

        Self {
            provider,
            base_url: resolved_base,
            api_key: normalized_key,
            base_url_explicit,
        }
    }

    pub(crate) fn from_env(provider: LocalProvider) -> Self {
        Self::new(provider, None, None)
    }

    pub(crate) fn provider(&self) -> LocalProvider {
        self.provider
    }

    pub(crate) fn base_url(&self) -> &str {
        &self.base_url
    }

    pub(crate) fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    pub(crate) fn has_explicit_base_url(&self) -> bool {
        self.base_url_explicit
    }

    pub(crate) fn host_root(&self) -> String {
        strip_path_suffix(&self.base_url)
    }

    pub(crate) fn with_base_url(&self, base_url: String) -> Self {
        Self {
            provider: self.provider,
            base_url,
            api_key: self.api_key.clone(),
            base_url_explicit: true,
        }
    }

    pub(crate) fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.api_key.as_deref() {
            Some(api_key) => request.bearer_auth(api_key),
            None => request,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalServerStatus {
    pub provider: LocalProvider,
    pub running: bool,
    pub endpoint: String,
    pub available_models: Vec<String>,
    pub running_models: Vec<String>,
    pub version: Option<String>,
    pub error: Option<String>,
    pub auth_failed: bool,
}

impl LocalServerStatus {
    fn not_running(config: &LocalServerConfig, reason: impl Into<String>) -> Self {
        Self {
            provider: config.provider,
            running: false,
            endpoint: config.base_url.clone(),
            available_models: Vec::new(),
            running_models: Vec::new(),
            version: None,
            error: Some(reason.into()),
            auth_failed: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalServerCapabilities {
    pub can_start: bool,
    pub can_stop: bool,
    pub binary_found: bool,
    pub binary_name: &'static str,
    pub binary_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EnvVarInfo {
    pub name: &'static str,
    pub current_value: Option<String>,
    pub description: &'static str,
}

// ---------------------------------------------------------------------------
// Managed process tracking (for Ollama and llama.cpp)
// ---------------------------------------------------------------------------

struct ManagedProcess {
    child: Option<Child>,
}

static MANAGED_PROCESSES: LazyLock<Mutex<HashMap<LocalProvider, ManagedProcess>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn take_managed_child(provider: LocalProvider) -> Option<Child> {
    let mut guard = MANAGED_PROCESSES.lock().unwrap_or_else(|e| e.into_inner());
    guard.get_mut(&provider)?.child.take()
}

fn store_managed_child(provider: LocalProvider, child: Child) {
    // Recover the guard on poison just like `take_managed_child` does. An
    // `if let Ok(..)` here would silently drop the `Child` (killing the server
    // via `kill_on_drop`) and leave the registry out of sync with the process
    // state that `stop_*` and the status probes rely on.
    let mut guard = MANAGED_PROCESSES.lock().unwrap_or_else(|e| e.into_inner());
    guard.entry(provider).or_insert_with(|| ManagedProcess { child: None }).child = Some(child);
}

fn is_managed_running(provider: LocalProvider) -> bool {
    MANAGED_PROCESSES
        .lock()
        .ok()
        .and_then(|guard| guard.get(&provider).map(|p| p.child.is_some()))
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

pub async fn probe_all() -> Vec<LocalServerStatus> {
    let mut statuses = Vec::with_capacity(LocalProvider::all().len());
    for &provider in LocalProvider::all() {
        statuses.push(probe(provider).await);
    }
    statuses
}

pub async fn probe(provider: LocalProvider) -> LocalServerStatus {
    probe_with_config(&LocalServerConfig::from_env(provider)).await
}

pub(crate) async fn probe_with_config(config: &LocalServerConfig) -> LocalServerStatus {
    match config.provider {
        LocalProvider::Ollama => probe_ollama(config).await,
        LocalProvider::LmStudio => probe_lmstudio(config).await,
        LocalProvider::LlamaCpp => probe_llamacpp(config).await,
    }
}

pub async fn start(provider: LocalProvider) -> Result<String> {
    match provider {
        LocalProvider::Ollama => start_ollama().await,
        LocalProvider::LmStudio => start_lmstudio().await,
        LocalProvider::LlamaCpp => start_llamacpp().await,
    }
}

pub async fn stop(provider: LocalProvider) -> Result<String> {
    match provider {
        LocalProvider::Ollama => stop_ollama().await,
        LocalProvider::LmStudio => stop_lmstudio().await,
        LocalProvider::LlamaCpp => stop_llamacpp().await,
    }
}

pub fn capabilities(provider: LocalProvider) -> LocalServerCapabilities {
    match provider {
        LocalProvider::Ollama => caps_ollama(),
        LocalProvider::LmStudio => caps_lmstudio(),
        LocalProvider::LlamaCpp => caps_llamacpp(),
    }
}

pub fn env_config(provider: LocalProvider) -> Vec<EnvVarInfo> {
    provider
        .backend()
        .env_vars
        .iter()
        .map(|var| EnvVarInfo {
            name: var.name,
            current_value: std::env::var(var.name).ok(),
            description: var.description,
        })
        .collect()
}

/// Shared setup copy for `/local configure` and Desktop settings.
#[must_use]
pub fn setup_guide(provider: LocalProvider) -> Vec<String> {
    local_backends::setup_guide(provider.backend(), |name| std::env::var(name).ok())
}

pub fn troubleshoot(status: &LocalServerStatus, caps: &LocalServerCapabilities) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("{} Troubleshoot", status.provider.display_name()));
    lines.push(String::new());

    if status.running {
        lines.push("Server is running and responding.".to_string());
        if status.available_models.is_empty() {
            lines.push("No models are currently available.".to_string());
            match status.provider {
                LocalProvider::Ollama => {
                    lines.push("  Pull a model: ollama pull gemma3".to_string());
                }
                LocalProvider::LmStudio => {
                    lines.push("  Download a model in LM Studio or run: lms get <model>".to_string());
                }
                LocalProvider::LlamaCpp => {
                    lines.push(format!("  Set {}=/path/to/model.gguf and restart", env_vars::LLAMACPP_MODEL_PATH));
                }
            }
        }
        return lines;
    }

    lines.push("Status: Not running".to_string());
    if let Some(err) = &status.error {
        lines.push(format!("Error: {err}"));
    }
    lines.push(String::new());

    match status.provider {
        LocalProvider::Ollama => {
            if !caps.binary_found {
                lines.push("Ollama is not installed.".to_string());
                lines.push("  Install: brew install ollama".to_string());
                lines.push("  Or: https://github.com/ollama/ollama?tab=readme-ov-file".to_string());
            } else {
                lines.push("Ollama is installed but the server is not running.".to_string());
                lines.push("  Start: ollama serve".to_string());
                lines.push("  Or: /local start ollama".to_string());
            }
            lines.push("  Logs: ~/.ollama/logs/server.log".to_string());
        }
        LocalProvider::LmStudio => {
            if !caps.binary_found {
                lines.push("LM Studio CLI (lms) not found.".to_string());
                lines.push("  Install LM Studio: https://lmstudio.ai/download".to_string());
                lines.push("  The lms CLI ships with LM Studio.".to_string());
            } else {
                lines.push("LM Studio server is not running.".to_string());
                lines.push("  Start: lms server start".to_string());
                lines.push("  Or: /local start lmstudio".to_string());
                lines.push("  Status: lms server status --json".to_string());
            }
        }
        LocalProvider::LlamaCpp => {
            if !caps.binary_found {
                lines.push("llama-server binary not found.".to_string());
                lines.push("  Install: https://llama.app".to_string());
                lines.push(format!("  Or set {}=/path/to/llama-server", env_vars::LLAMACPP_BINARY_PATH));
            } else {
                lines.push("llama.cpp server is not running.".to_string());
                let model_path = std::env::var(env_vars::LLAMACPP_MODEL_PATH).ok();
                if model_path.is_none() {
                    lines.push(format!("  Set {}=/path/to/model.gguf for auto-start", env_vars::LLAMACPP_MODEL_PATH));
                }
                lines.push("  Or: /local start llamacpp".to_string());
            }
        }
    }

    lines
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Returns true when `base_url` points at a loopback/local endpoint.
///
/// Shared by local providers so the "is this localhost?" check lives in one
/// place. Accepts `localhost`, `127.0.0.1` (and the whole `127.0.0.0/8`
/// subnet via prefix match), `::1`, and `0.0.0.0` over http/https.
pub(crate) fn is_local_base_url(base_url: &str) -> bool {
    let lowered = base_url.trim().to_ascii_lowercase();
    const LOCAL_PREFIXES: &[&str] = &[
        "http://localhost",
        "https://localhost",
        "http://127.",
        "https://127.",
        "http://0.0.0.0",
        "https://0.0.0.0",
        "http://[::1]",
        "https://[::1]",
    ];
    if LOCAL_PREFIXES.iter().any(|prefix| lowered.starts_with(*prefix)) {
        return true;
    }
    if let Ok(parsed) = url::Url::parse(lowered.trim_end_matches('/'))
        && let Some(host) = parsed.host_str()
    {
        return matches!(host, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0");
    }
    false
}

fn strip_path_suffix(url: &str) -> String {
    // Strip /v1 or /api/v1 suffix to get the host root
    let trimmed = url.trim_end_matches('/');
    if let Some(pos) = trimmed.rfind("/v1") {
        trimmed[..pos].to_string()
    } else {
        trimmed.to_string()
    }
}

fn extract_port(url: &str) -> Option<u16> {
    let stripped = strip_path_suffix(url);
    url::Url::parse(&stripped).ok().and_then(|u| u.port())
}

fn find_binary(name: &str) -> (bool, Option<String>) {
    which::which(name)
        .map(|p| (true, Some(p.to_string_lossy().into_owned())))
        .unwrap_or((false, None))
}

fn find_lms_fallback() -> Option<(bool, Option<String>)> {
    let home = std::env::var("HOME").ok()?;
    let fallback = format!("{home}/.lmstudio/bin/lms");
    if std::path::Path::new(&fallback).exists() {
        Some((true, Some(fallback)))
    } else {
        None
    }
}

async fn wait_for_ready(provider: LocalProvider, timeout: Duration) -> Result<()> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut last_error = String::new();

    while tokio::time::Instant::now() < deadline {
        let status = probe(provider).await;
        if status.running {
            return Ok(());
        }
        if let Some(err) = &status.error {
            last_error = err.clone();
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    anyhow::bail!(
        "Timed out waiting for {} to start after {}s. Last: {}",
        provider.display_name(),
        timeout.as_secs(),
        last_error
    )
}

// Response types

#[derive(Deserialize)]
struct OllamaTagsResponse {
    models: Vec<OllamaModelSummary>,
}

#[derive(Deserialize)]
struct OllamaModelSummary {
    name: String,
}

#[derive(Deserialize)]
struct OllamaPsResponse {
    models: Vec<OllamaRunningModel>,
}

#[derive(Deserialize)]
struct OllamaRunningModel {
    name: String,
}

#[derive(Deserialize)]
struct OllamaVersionResponse {
    version: Option<String>,
}

#[derive(Deserialize)]
struct LlamaCppModelsResponse {
    data: Vec<LlamaCppModel>,
}

#[derive(Deserialize)]
struct LlamaCppModel {
    id: String,
}

// Helper: parse response as JSON, returning None on failure
async fn parse_json_opt<T: serde::de::DeserializeOwned>(resp: Option<reqwest::Response>) -> Option<T> {
    let resp = resp?;
    if !resp.status().is_success() {
        return None;
    }
    vtcode_commons::http_body::read_json_limited(resp, vtcode_commons::http_body::API_BODY_LIMIT_BYTES)
        .await
        .ok()
}

#[cfg(test)]
mod tests;
