use super::*;

#[test]
fn prompt_cache_shaping_mode_requires_global_opt_in_and_provider_cache() {
    let mut cfg = PromptCachingConfig {
        enabled: true,
        cache_friendly_prompt_shaping: true,
        ..PromptCachingConfig::default()
    };
    cfg.providers.openai.enabled = true;

    assert_eq!(resolve_prompt_cache_shaping_mode("openai", &cfg), PromptCacheShapingMode::TrailingRuntimeContext);

    cfg.cache_friendly_prompt_shaping = false;
    assert_eq!(resolve_prompt_cache_shaping_mode("openai", &cfg), PromptCacheShapingMode::Disabled);
}
#[test]
fn prompt_cache_shaping_mode_uses_block_mode_for_anthropic_family() {
    let mut cfg = PromptCachingConfig {
        enabled: true,
        cache_friendly_prompt_shaping: true,
        ..PromptCachingConfig::default()
    };
    cfg.providers.anthropic.enabled = true;

    assert_eq!(
        resolve_prompt_cache_shaping_mode("anthropic", &cfg),
        PromptCacheShapingMode::AnthropicBlockRuntimeContext
    );
    assert_eq!(
        resolve_prompt_cache_shaping_mode("minimax", &cfg),
        PromptCacheShapingMode::AnthropicBlockRuntimeContext
    );
}
#[test]
fn prompt_cache_shaping_mode_respects_gemini_mode_off() {
    let mut cfg = PromptCachingConfig {
        enabled: true,
        cache_friendly_prompt_shaping: true,
        ..PromptCachingConfig::default()
    };
    cfg.providers.gemini.enabled = true;
    cfg.providers.gemini.mode = vtcode_core::config::core::GeminiPromptCacheMode::Off;

    assert_eq!(resolve_prompt_cache_shaping_mode("gemini", &cfg), PromptCacheShapingMode::Disabled);
}
#[test]
fn prompt_cache_shaping_defaults_on_for_unlisted_providers() {
    // Providers without a dedicated prompt_cache settings block (xAI,
    // custom endpoints) still get trailing-runtime shaping so
    // automatic upstream prefix caches survive; listed-but-disabled
    // providers stay unshaped.
    let mut cfg = PromptCachingConfig {
        enabled: true,
        cache_friendly_prompt_shaping: true,
        ..PromptCachingConfig::default()
    };

    assert_eq!(resolve_prompt_cache_shaping_mode("xai", &cfg), PromptCacheShapingMode::TrailingRuntimeContext);
    assert_eq!(
        resolve_prompt_cache_shaping_mode("custom-endpoint", &cfg),
        PromptCacheShapingMode::TrailingRuntimeContext
    );
    // A listed provider with its flag off stays unshaped (default is on).
    cfg.providers.anthropic.enabled = false;
    assert_eq!(resolve_prompt_cache_shaping_mode("anthropic", &cfg), PromptCacheShapingMode::Disabled);
}
#[test]
fn session_affinity_prompt_cache_key_is_populated_for_sticky_routing_providers() {
    use vtcode_core::config::build_session_affinity_prompt_cache_key;

    // Production gate: sticky-routing providers get lineage when global prompt-cache is on.
    for provider in ["openrouter", "xai"] {
        assert!(is_session_affinity_key_enabled(provider, true, false), "{provider}");

        let key = build_session_affinity_prompt_cache_key(
            provider,
            is_session_affinity_key_enabled(provider, true, false),
            &OpenAIPromptCacheKeyMode::Off,
            Some("session-lineage-9"),
        );
        let expected = format!("vtcode:{provider}:session-lineage-9");
        assert_eq!(key.as_deref(), Some(expected.as_str()), "{provider}");
    }

    // Global prompt-cache off leaves production lineage unset.
    assert_eq!(
        build_session_affinity_prompt_cache_key(
            "openrouter",
            is_session_affinity_key_enabled("openrouter", false, true),
            &OpenAIPromptCacheKeyMode::Session,
            Some("session-lineage-9"),
        ),
        None
    );
}
