use super::*;
use std::fs;
use std::path::PathBuf;

/// Walk up from `CARGO_MANIFEST_DIR` to the directory whose `Cargo.toml`
/// contains `[workspace]`. Hardcoding `parent()` breaks when crates are
/// nested (e.g. `crates/codegen/<crate>` — three levels deep, not one).
fn find_workspace_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut current = manifest.as_path();
    while let Some(parent) = current.parent() {
        let cargo_toml = parent.join("Cargo.toml");
        if cargo_toml.is_file() && fs::read_to_string(&cargo_toml).is_ok_and(|c| c.contains("[workspace]")) {
            return parent.to_path_buf();
        }
        current = parent;
    }
    panic!("could not find workspace root from CARGO_MANIFEST_DIR");
}

#[test]
fn prompt_caching_defaults_align_with_constants() {
    let cfg = PromptCachingConfig::default();
    assert!(cfg.enabled);
    assert_eq!(cfg.max_entries, prompt_cache::DEFAULT_MAX_ENTRIES);
    assert_eq!(cfg.max_age_days, prompt_cache::DEFAULT_MAX_AGE_DAYS);
    assert!((cfg.min_quality_threshold - prompt_cache::DEFAULT_MIN_QUALITY_THRESHOLD).abs() < f64::EPSILON);
    assert_eq!(cfg.cache_friendly_prompt_shaping, prompt_cache::DEFAULT_CACHE_FRIENDLY_PROMPT_SHAPING);
    assert!(cfg.providers.openai.enabled);
    assert_eq!(cfg.providers.openai.min_prefix_tokens, prompt_cache::OPENAI_MIN_PREFIX_TOKENS);
    assert_eq!(cfg.providers.openai.prompt_cache_key_mode, OpenAIPromptCacheKeyMode::Session);
    assert_eq!(cfg.providers.anthropic.extended_ttl_seconds, Some(prompt_cache::ANTHROPIC_EXTENDED_TTL_SECONDS));
    assert_eq!(cfg.providers.gemini.mode, GeminiPromptCacheMode::Implicit);
    assert!(cfg.providers.moonshot.enabled);
    assert_eq!(cfg.providers.openai.prompt_cache_retention, None);
    assert_eq!(cfg.providers.openai.stable_prefix_ttl, None);
}

#[test]
fn prompt_cache_retention_deserializes_valid_values() {
    let cfg: OpenAIPromptCacheSettings = toml::from_str(
        r#"
        prompt_cache_retention = "in_memory"
        "#,
    )
    .unwrap();
    assert_eq!(cfg.prompt_cache_retention, Some(PromptCacheRetention::InMemory));

    let cfg2: OpenAIPromptCacheSettings = toml::from_str(
        r#"
        prompt_cache_retention = "24h"
        "#,
    )
    .unwrap();
    assert_eq!(cfg2.prompt_cache_retention, Some(PromptCacheRetention::H24));
}

#[test]
fn prompt_cache_retention_unknown_values_deserialize_as_unknown() {
    let cfg: OpenAIPromptCacheSettings = toml::from_str(
        r#"
        prompt_cache_retention = "5m"
        "#,
    )
    .unwrap();
    assert_eq!(cfg.prompt_cache_retention, Some(PromptCacheRetention::Unknown));
}

/// `PromptCacheRetention` exposes the same value through `as_str()`/
/// `Display` and the serde wire form. Both the config table and the OpenAI
/// API wire format read this enum, so a one-sided change (e.g. a bare
/// `#[serde(other)]` that serializes `Unknown` as `"Unknown"`) would desync
/// them. Pin every variant.
#[test]
fn prompt_cache_retention_as_str_matches_serde() {
    for retention in [
        PromptCacheRetention::InMemory,
        PromptCacheRetention::H24,
        PromptCacheRetention::Unknown,
    ] {
        assert_eq!(
            serde_json::to_value(retention).unwrap(),
            serde_json::json!(retention.as_str()),
            "serde wire form drifted from as_str() for {retention:?}"
        );
    }
}

#[test]
fn validate_prompt_cache_rejects_unknown_retention() {
    let mut cfg = PromptCachingConfig::default();
    cfg.providers.openai.prompt_cache_retention = Some(PromptCacheRetention::Unknown);
    assert!(cfg.validate().is_err());
}

#[test]
fn prompt_cache_key_mode_parses_from_toml() {
    let parsed: PromptCachingConfig = toml::from_str(
        r#"
[providers.openai]
prompt_cache_key_mode = "off"
"#,
    )
    .expect("prompt cache config should parse");

    assert_eq!(parsed.providers.openai.prompt_cache_key_mode, OpenAIPromptCacheKeyMode::Off);
}

#[test]
fn build_session_affinity_prompt_cache_key_namespaces_providers() {
    let mode = OpenAIPromptCacheKeyMode::Session;
    assert_eq!(
        build_session_affinity_prompt_cache_key("openai", true, &mode, Some("lineage-1")).as_deref(),
        Some("vtcode:openai:lineage-1")
    );
    assert_eq!(
        build_session_affinity_prompt_cache_key("merge-gateway", true, &mode, Some("lineage-1")).as_deref(),
        Some("vtcode:merge:lineage-1")
    );
    assert_eq!(
        build_session_affinity_prompt_cache_key("openrouter", true, &mode, Some("lineage-1")).as_deref(),
        Some("vtcode:openrouter:lineage-1")
    );
    assert_eq!(
        build_session_affinity_prompt_cache_key("xai", true, &mode, Some("lineage-1")).as_deref(),
        Some("vtcode:xai:lineage-1")
    );
    // OpenAI/Merge honor Off mode; OpenRouter/xAI ignore it for sticky routing.
    assert_eq!(
        build_session_affinity_prompt_cache_key("openai", true, &OpenAIPromptCacheKeyMode::Off, Some("lineage-1")),
        None
    );
    assert_eq!(
        build_session_affinity_prompt_cache_key("openrouter", true, &OpenAIPromptCacheKeyMode::Off, Some("lineage-1"))
            .as_deref(),
        Some("vtcode:openrouter:lineage-1")
    );
    // Disabled gate or blank lineage yields None.
    assert_eq!(build_session_affinity_prompt_cache_key("openrouter", false, &mode, Some("lineage-1")), None);
    assert_eq!(build_session_affinity_prompt_cache_key("openrouter", true, &mode, Some("  ")), None);
    assert_eq!(build_session_affinity_prompt_cache_key("anthropic", true, &mode, Some("lineage-1")), None);
}

#[test]
fn provider_enablement_respects_global_and_provider_flags() {
    let mut cfg = PromptCachingConfig { enabled: true, ..PromptCachingConfig::default() };
    cfg.providers.openai.enabled = true;
    assert!(cfg.is_provider_enabled("openai"));
    assert!(cfg.is_provider_enabled("merge-gateway"));

    cfg.enabled = false;
    assert!(!cfg.is_provider_enabled("openai"));
    assert!(!cfg.is_provider_enabled("merge-gateway"));
}

#[test]
fn provider_enablement_handles_aliases_and_modes() {
    let mut cfg = PromptCachingConfig { enabled: true, ..PromptCachingConfig::default() };

    cfg.providers.anthropic.enabled = true;
    assert!(cfg.is_provider_enabled("minimax"));

    cfg.providers.gemini.enabled = true;
    cfg.providers.gemini.mode = GeminiPromptCacheMode::Off;
    assert!(!cfg.is_provider_enabled("gemini"));
}

#[test]
fn prompt_shaping_defaults_on_for_providers_without_settings_block() {
    let mut cfg = PromptCachingConfig { enabled: true, ..PromptCachingConfig::default() };
    cfg.cache_friendly_prompt_shaping = true;

    // Unlisted providers (xAI, custom endpoints) have no
    // per-provider cache settings: cache enablement stays off for advisory
    // surfaces, but wire-safe shaping defaults on so automatic upstream
    // prefix caches are not busted by volatile-in-prefix layout.
    for provider in ["xai", "custom-endpoint"] {
        assert!(!cfg.is_provider_enabled(provider), "{provider}");
        assert!(cfg.is_prompt_shaping_enabled(provider), "{provider}");
    }

    // Listed providers still respect their own flag.
    cfg.providers.openai.enabled = false;
    assert!(!cfg.is_prompt_shaping_enabled("openai"));
    cfg.providers.openai.enabled = true;
    assert!(cfg.is_prompt_shaping_enabled("openai"));

    // Global switches gate shaping for every provider.
    cfg.enabled = false;
    assert!(!cfg.is_prompt_shaping_enabled("xai"));
    cfg.enabled = true;
    cfg.cache_friendly_prompt_shaping = false;
    assert!(!cfg.is_prompt_shaping_enabled("xai"));
}

#[test]
fn gap_threshold_uses_provider_defaults() {
    let cfg = PromptCachingConfig::default();
    assert_eq!(
        cfg.gap_threshold_secs_for_route("anthropic", "", None),
        Some(prompt_cache::ANTHROPIC_CACHE_GAP_WARNING_SECONDS)
    );
    assert_eq!(
        cfg.gap_threshold_secs_for_route("minimax", "", None),
        Some(prompt_cache::ANTHROPIC_CACHE_GAP_WARNING_SECONDS)
    );
    assert_eq!(
        cfg.gap_threshold_secs_for_route("openai", "", None),
        Some(prompt_cache::OPENAI_CACHE_GAP_WARNING_SECONDS)
    );
    assert_eq!(
        cfg.gap_threshold_secs_for_route("gemini", "", None),
        Some(prompt_cache::DEFAULT_CACHE_GAP_WARNING_SECONDS)
    );
}

#[test]
fn explicit_cache_models_reject_migration_aliases_and_auxiliary_mode_is_opt_in() {
    for model in [
        "gpt-5.4",
        "gpt-5-codex",
        "gpt",
        "gpt-5.1-mini",
        "openai/gpt-6-luna",
        "gpt-6-future",
    ] {
        assert!(!supports_openai_explicit_prompt_cache(model), "{model}");
    }
    for model in ["gpt-5.6", "gpt-5.6-terra", "gpt-6-astra", "gpt-6-sol"] {
        assert!(supports_openai_explicit_prompt_cache(model), "{model}");
    }
    let defaults: OpenAIPromptCacheSettings = toml::from_str("").unwrap();
    assert!(!defaults.auxiliary_explicit_cache);
    let configured: OpenAIPromptCacheSettings = toml::from_str("auxiliary_explicit_cache = true").unwrap();
    assert!(configured.auxiliary_explicit_cache);
}

#[test]
fn gap_threshold_respects_disable_switches() {
    let cfg = PromptCachingConfig { gap_warning_enabled: false, ..Default::default() };
    assert_eq!(cfg.gap_threshold_secs_for_route("anthropic", "", None), None);

    let mut cfg = PromptCachingConfig::default();
    cfg.providers.anthropic.enabled = false;
    assert_eq!(cfg.gap_threshold_secs_for_route("anthropic", "", None), None);
    assert_eq!(cfg.gap_threshold_secs_for_route("minimax", "", None), None);

    let cfg = PromptCachingConfig { enabled: false, ..Default::default() };
    assert_eq!(cfg.gap_threshold_secs_for_route("openai", "", None), None);
}

#[test]
fn gap_warning_fields_parse_from_toml() {
    let parsed: PromptCachingConfig = toml::from_str(
        r#"
gap_warning_enabled = false
gap_warning_threshold_secs = 120
"#,
    )
    .expect("prompt cache config should parse");

    assert!(!parsed.gap_warning_enabled);
    assert_eq!(parsed.gap_warning_threshold_secs, Some(120));

    let defaults: PromptCachingConfig = toml::from_str("").expect("empty config");
    assert!(defaults.gap_warning_enabled);
    assert_eq!(defaults.gap_warning_threshold_secs, None);
}

#[test]
fn bundled_config_templates_match_prompt_cache_defaults() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let bootstrap_template =
        fs::read_to_string(manifest_dir.join("data/default_config.toml")).expect("bootstrap config template");
    let config: crate::VTCodeConfig = toml::from_str(&bootstrap_template).expect("parse bootstrap template");
    assert!(config.prompt_cache.enabled);
    assert!(config.prompt_cache.cache_friendly_prompt_shaping);
    assert!(bootstrap_template.contains("# prompt_cache_retention = \"24h\""));

    let workspace_root = find_workspace_root();
    let example_config = fs::read_to_string(workspace_root.join("vtcode.toml.example")).expect("vtcode.toml.example");
    if example_config.contains("[prompt_cache]") {
        assert!(example_config.contains("enabled = true"));
        assert!(example_config.contains("cache_friendly_prompt_shaping = true"));
        assert!(example_config.contains("# prompt_cache_retention = \"24h\""));
    }

    let prompt_cache_guide =
        fs::read_to_string(workspace_root.join("docs/tools/prompt_caching_guide.md")).expect("prompt caching guide");
    // The guide is markdownlint-wrapped, so sentences may be reflowed across
    // lines; match against whitespace-normalized text instead of raw lines.
    let normalized_guide = vtcode_commons::formatting::collapse_whitespace(&prompt_cache_guide);
    assert!(
        normalized_guide.contains("VT Code enables `prompt_cache.cache_friendly_prompt_shaping = true` by default.")
    );
    // The retention doc block (guide lines 44-48) states `prompt_cache_retention` is
    // opt-in for older supported Responses models; assert that intent survives doc rewrites.
    assert!(normalized_guide.contains("`prompt_cache_retention` is opt-in for older supported Responses models"));

    let field_reference = fs::read_to_string(workspace_root.join("docs/config/config_field_reference.md"))
        .expect("config field reference");
    assert!(field_reference.contains("`prompt_cache.cache_friendly_prompt_shaping`"));
    assert!(field_reference.contains("`prompt_cache.providers.openai.prompt_cache_retention`"));
}

#[test]
fn bundled_example_config_parses_and_validates() {
    // Guards the tracked template against stale keys and schema drift:
    // the shipped example must load as VTCodeConfig and pass validation.
    let workspace_root = find_workspace_root();
    let example = fs::read_to_string(workspace_root.join("vtcode.toml.example")).expect("vtcode.toml.example");
    let config: crate::VTCodeConfig = toml::from_str(&example).expect("example config should parse");
    config.validate().expect("example config should validate");
}

/// The shape of the child session ids that failed with `string_above_max_length`.
const CHILD_LINEAGE: &str =
    "session-vtcode-20261229T065408Z_403683-73754-agent-explorer-0b7c1a52-93de-4f7e-8a16-5c2f9d3e7b41";

fn session_key(provider: &str, lineage: &str) -> String {
    build_session_affinity_prompt_cache_key(provider, true, &OpenAIPromptCacheKeyMode::Session, Some(lineage))
        .expect("affinity key")
}

#[test]
fn long_lineage_keys_fit_the_openai_limit_for_every_namespace() {
    for (provider, prefix) in [
        ("openai", "vtcode:openai:"),
        ("merge-gateway", "vtcode:merge:"),
        ("openrouter", "vtcode:openrouter:"),
        ("xai", "vtcode:xai:"),
    ] {
        let key = session_key(provider, CHILD_LINEAGE);
        assert!(key.len() <= 64, "{provider} key is {} bytes: {key}", key.len());
        assert!(key.starts_with(prefix), "{provider} lost its namespace: {key}");
        assert_eq!(key, session_key(provider, CHILD_LINEAGE), "key must be stable across requests");
    }
}

#[test]
fn long_sibling_lineages_keep_distinct_keys() {
    let sibling = CHILD_LINEAGE.replace("7b41", "7b42");
    assert_ne!(session_key("openai", CHILD_LINEAGE), session_key("openai", &sibling));
}

#[test]
fn only_keys_over_the_limit_are_hashed() {
    // "vtcode:openai:" is 14 bytes.
    let fits = "a".repeat(50);
    assert_eq!(session_key("openai", &fits), format!("vtcode:openai:{fits}"));

    let over = "a".repeat(51);
    let key = session_key("openai", &over);
    assert!(key.len() <= 64);
    assert!(!key.contains(&over));
}

#[test]
fn session_affinity_key_gate_covers_sticky_routing_providers() {
    assert!(session_affinity_key_enabled("openrouter", true, false));
    assert!(session_affinity_key_enabled("xai", true, false));
    assert!(session_affinity_key_enabled("openai", true, true));
    assert!(!session_affinity_key_enabled("openai", true, false));
    assert!(!session_affinity_key_enabled("openrouter", false, true));
    assert!(!session_affinity_key_enabled("anthropic", true, true));
}
