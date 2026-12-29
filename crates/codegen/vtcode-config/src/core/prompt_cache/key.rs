//! Prompt-cache key derivation and session-affinity routing.

use super::OpenAIPromptCacheKeyMode;
use vtcode_commons::utils::calculate_sha256;

/// Longest `prompt_cache_key` OpenAI accepts. Longer keys fail the request with
/// `string_above_max_length`.
const MAX_CACHE_KEY_BYTES: usize = 64;

/// Hex digits kept from the lineage digest: 160 bits, and short enough that
/// every namespace still fits [`MAX_CACHE_KEY_BYTES`].
const LINEAGE_DIGEST_HEX: usize = 40;

/// Format `vtcode:{namespace}:{lineage}` within [`MAX_CACHE_KEY_BYTES`].
///
/// A lineage that fits is sent as is. A longer one (a child session id carries
/// its parent's id) is replaced by a digest of the whole lineage, so siblings
/// that share a long prefix keep distinct keys.
fn namespaced_key(namespace: &str, lineage: &str) -> String {
    let key = format!("vtcode:{namespace}:{lineage}");
    if key.len() <= MAX_CACHE_KEY_BYTES {
        return key;
    }
    let mut digest = calculate_sha256(lineage.as_bytes());
    digest.truncate(LINEAGE_DIGEST_HEX);
    format!("vtcode:{namespace}:{digest}")
}

/// Build a stable OpenAI `prompt_cache_key` for requests that should share
/// provider-side cache routing.
#[must_use]
pub fn build_openai_prompt_cache_key(
    prompt_cache_enabled: bool,
    prompt_cache_key_mode: &OpenAIPromptCacheKeyMode,
    lineage_id: Option<&str>,
) -> Option<String> {
    if !prompt_cache_enabled {
        return None;
    }

    let lineage_id = lineage_id.map(str::trim).filter(|value| !value.is_empty());
    match prompt_cache_key_mode {
        OpenAIPromptCacheKeyMode::Session => lineage_id.map(|lineage_id| namespaced_key("openai", lineage_id)),
        OpenAIPromptCacheKeyMode::Off => None,
    }
}

/// Wire namespace for a provider's session-affinity key (`vtcode:{namespace}:{lineage}`).
/// `None` means the provider carries no session lineage. Single source of truth
/// for the affinity provider set: the gate and key builders below derive
/// membership from this instead of repeating provider lists.
fn affinity_namespace(provider_name: &str) -> Option<&'static str> {
    match provider_name.trim().to_ascii_lowercase().as_str() {
        "openai" => Some("openai"),
        "merge-gateway" => Some("merge"),
        "openrouter" => Some("openrouter"),
        "xai" => Some("xai"),
        _ => None,
    }
}

/// Rewrite an OpenAI-style cache key for routes that share the wire shape but
/// need distinct routing stickiness. Keeps the stable session identifier while
/// namespacing gateway/session-affinity traffic apart from native OpenAI.
#[must_use]
pub fn map_prompt_cache_key_for_provider(provider_name: &str, key: String) -> String {
    match (affinity_namespace(provider_name), key.strip_prefix("vtcode:openai:")) {
        (Some(namespace), Some(lineage)) => namespaced_key(namespace, lineage),
        _ => key,
    }
}

/// Providers that send lineage-stable session/cache identity on the wire.
#[must_use]
pub fn session_affinity_provider(provider_name: &str) -> bool {
    affinity_namespace(provider_name).is_some()
}

/// Whether `LLMRequest.prompt_cache_key` should carry session lineage for this provider.
///
/// OpenAI/Merge keep the OpenAI prompt-cache enablement gate.
/// OpenRouter/xAI/OpenCode Go need lineage for documented session affinity even
/// when the OpenAI-specific cache block is off (global prompt-cache master
/// switch still applies). OpenCode Go rejects requests without its session
/// header, so its lineage must not depend on the OpenAI cache flag.
#[must_use]
pub fn session_affinity_key_enabled(
    provider_name: &str,
    global_prompt_cache_enabled: bool,
    openai_prompt_cache_enabled: bool,
) -> bool {
    if !global_prompt_cache_enabled {
        return false;
    }
    let provider = provider_name.trim().to_ascii_lowercase();
    match provider.as_str() {
        "openai" | "merge-gateway" => openai_prompt_cache_enabled,
        _ => affinity_namespace(&provider).is_some(),
    }
}

/// Build the namespaced session-affinity / prompt-cache key for a request.
///
/// OpenAI/Merge honor [`OpenAIPromptCacheKeyMode`]. OpenRouter/xAI/OpenCode Go
/// always use a stable session namespace when the affinity gate is on: sticky
/// routing is independent of the OpenAI prompt-cache key mode.
#[must_use]
pub fn build_session_affinity_prompt_cache_key(
    provider_name: &str,
    session_affinity_enabled: bool,
    prompt_cache_key_mode: &OpenAIPromptCacheKeyMode,
    lineage_id: Option<&str>,
) -> Option<String> {
    if !session_affinity_enabled {
        return None;
    }
    let provider = provider_name.trim().to_ascii_lowercase();
    let lineage = lineage_id.map(str::trim).filter(|value| !value.is_empty())?;
    match provider.as_str() {
        "openai" | "merge-gateway" => match prompt_cache_key_mode {
            OpenAIPromptCacheKeyMode::Session => {
                affinity_namespace(&provider).map(|namespace| namespaced_key(namespace, lineage))
            }
            OpenAIPromptCacheKeyMode::Off => None,
        },
        _ => affinity_namespace(&provider).map(|namespace| namespaced_key(namespace, lineage)),
    }
}
