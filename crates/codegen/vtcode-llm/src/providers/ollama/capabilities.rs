//! Cached Ollama model capability discovery through `/api/show`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;
use vtcode_config::types::ReasoningEffortLevel;

const CAPABILITY_CACHE_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub(super) struct OllamaModelCapabilities {
    pub(super) thinking_values: Option<Vec<Value>>,
    pub(super) thinking_default: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ShowResponse {
    #[serde(default)]
    thinking: Option<ThinkingControls>,
}

#[derive(Debug, Deserialize)]
struct ThinkingControls {
    #[serde(default)]
    values: Vec<Value>,
    #[serde(default)]
    default: Option<Value>,
}

type CapabilityKey = (String, String);
type CapabilityEntry = (Instant, OllamaModelCapabilities);

static CAPABILITY_CACHE: LazyLock<Mutex<HashMap<CapabilityKey, CapabilityEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

impl OllamaModelCapabilities {
    fn from_response(response: ShowResponse) -> Self {
        let (thinking_values, thinking_default) = response
            .thinking
            .map(|thinking| (Some(thinking.values), thinking.default))
            .unwrap_or((None, None));
        Self { thinking_values, thinking_default }
    }
}

pub(super) async fn prefetch(base_url: &str, api_key: Option<&str>, model: &str) {
    let key = (base_url.trim_end_matches('/').to_string(), model.to_string());
    {
        let cache = CAPABILITY_CACHE.lock().unwrap_or_else(|error| error.into_inner());
        if cache
            .get(&key)
            .is_some_and(|(cached_at, _)| cached_at.elapsed() < CAPABILITY_CACHE_TTL)
        {
            return;
        }
    }

    // Route through LocalServerConfig so endpoint resolution and the
    // loopback credential policy have exactly one owner.
    let config = crate::providers::local_server::LocalServerConfig::new(
        crate::providers::local_server::LocalProvider::Ollama,
        Some(base_url.to_string()),
        api_key.map(str::to_string),
    );
    let url = format!("{}/api/show", config.base_url().trim_end_matches('/'));
    let request = config.authorize(
        vtcode_commons::http::create_client_with_timeout(Duration::from_secs(5))
            .post(url)
            .json(&serde_json::json!({ "model": model })),
    );

    let Ok(response) = request.send().await else {
        return;
    };
    if !response.status().is_success() {
        return;
    }
    let Ok(parsed) =
        vtcode_commons::http_body::read_json_limited(response, vtcode_commons::http_body::API_BODY_LIMIT_BYTES).await
    else {
        return;
    };

    let capabilities = OllamaModelCapabilities::from_response(parsed);
    if let Ok(mut cache) = CAPABILITY_CACHE.lock() {
        cache.insert(key, (Instant::now(), capabilities));
    }
}

/// Drop any cached entry (e.g. after autopull installs a new revision).
pub(super) fn invalidate(base_url: &str, model: &str) {
    let key = (base_url.trim_end_matches('/').to_string(), model.to_string());
    if let Ok(mut cache) = CAPABILITY_CACHE.lock() {
        cache.remove(&key);
    }
}

pub(super) fn cached(base_url: &str, model: &str) -> Option<OllamaModelCapabilities> {
    let key = (base_url.trim_end_matches('/').to_string(), model.to_string());
    CAPABILITY_CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
        .filter(|(cached_at, _)| cached_at.elapsed() < CAPABILITY_CACHE_TTL)
        .map(|(_, capabilities)| capabilities.clone())
}

pub(super) fn select_thinking_value(values: &[Value], effort: ReasoningEffortLevel) -> Option<Value> {
    if values.is_empty() || effort == ReasoningEffortLevel::Unknown {
        return None;
    }
    if effort == ReasoningEffortLevel::None {
        return Some(Value::Bool(false));
    }

    let strings: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
    if strings.is_empty() {
        return values
            .iter()
            .any(|value| value.as_bool() == Some(true))
            .then(|| Value::Bool(true));
    }

    let candidates: &[&str] = match effort {
        ReasoningEffortLevel::Minimal => &["minimal", "low"],
        ReasoningEffortLevel::Low => &["low", "minimal"],
        ReasoningEffortLevel::Medium => &["medium"],
        ReasoningEffortLevel::High => &["high"],
        ReasoningEffortLevel::XHigh => &["xhigh", "max", "high"],
        ReasoningEffortLevel::Max => &["max", "xhigh", "high"],
        ReasoningEffortLevel::None | ReasoningEffortLevel::Unknown | ReasoningEffortLevel::Persistent => &[],
    };
    if let Some(candidate) = candidates.iter().find(|candidate| strings.contains(candidate)) {
        return Some(Value::String((*candidate).to_string()));
    }

    let target = match effort {
        ReasoningEffortLevel::Minimal | ReasoningEffortLevel::Low => 1,
        ReasoningEffortLevel::Medium => 2,
        ReasoningEffortLevel::High => 3,
        ReasoningEffortLevel::XHigh | ReasoningEffortLevel::Max => 4,
        ReasoningEffortLevel::None | ReasoningEffortLevel::Unknown | ReasoningEffortLevel::Persistent => return None,
    };
    strings
        .into_iter()
        .map(|value| (value, thinking_rank(value)))
        .filter(|(_, rank)| *rank > 0)
        .min_by_key(|(_, rank)| (rank - target).abs())
        .map(|(value, _)| Value::String(value.to_string()))
}

fn thinking_rank(value: &str) -> i8 {
    match value {
        "low" | "minimal" => 1,
        "medium" => 2,
        "high" => 3,
        "xhigh" | "max" => 4,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn thinking_values_use_exact_model_levels() {
        let values = vec![json!(false), json!("low"), json!("medium"), json!("xhigh")];
        assert_eq!(select_thinking_value(&values, ReasoningEffortLevel::Minimal), Some(json!("low")));
        assert_eq!(select_thinking_value(&values, ReasoningEffortLevel::XHigh), Some(json!("xhigh")));
        assert_eq!(select_thinking_value(&values, ReasoningEffortLevel::Max), Some(json!("xhigh")));
        assert_eq!(select_thinking_value(&values, ReasoningEffortLevel::None), Some(json!(false)));
    }

    #[test]
    fn boolean_thinking_models_map_enabled_efforts_to_true() {
        let values = vec![json!(false), json!(true)];
        assert_eq!(select_thinking_value(&values, ReasoningEffortLevel::High), Some(json!(true)));
        assert_eq!(select_thinking_value(&values, ReasoningEffortLevel::None), Some(json!(false)));
    }
}
