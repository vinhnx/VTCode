#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)]
//! Consistency checks between the curated model constants and `docs/models.json`.
//!
//! The two lists are deliberately not equal. `SUPPORTED_MODELS` is the curated picker list, while the catalog also
//! carries metadata for models that the picker omits, and local providers list models that the catalog does not
//! describe. What must hold is that every catalog provider resolves to constants and has a usable default.
use serde_json::Value;
use std::fs;
use vtcode_core::config::constants::{model_helpers, models};

#[test]
fn every_catalog_provider_resolves_to_a_usable_default() {
    let json = fs::read_to_string("docs/models.json").expect("read docs/models.json from the workspace root");
    let catalog: Value = serde_json::from_str(&json).expect("docs/models.json is valid JSON");
    let providers = catalog.as_object().expect("docs/models.json is an object");

    for expected in [
        "openai",
        "anthropic",
        "google",
        "openrouter",
        "deepseek",
        "zai",
        "vercel",
    ] {
        assert!(providers.contains_key(expected), "docs/models.json lost provider '{expected}'");
    }

    for (provider, spec) in providers {
        let catalog_models = spec
            .get("models")
            .and_then(Value::as_object)
            .unwrap_or_else(|| panic!("provider '{provider}' has no models object"));
        assert!(!catalog_models.is_empty(), "provider '{provider}' has no catalog models");

        let supported = model_helpers::supported_for(provider)
            .unwrap_or_else(|| panic!("catalog provider '{provider}' has no SUPPORTED_MODELS"));
        let default = model_helpers::default_for(provider)
            .unwrap_or_else(|| panic!("catalog provider '{provider}' has no DEFAULT_MODEL"));
        assert!(supported.contains(&default), "default '{default}' is not in SUPPORTED_MODELS for '{provider}'");
        for model in supported {
            assert!(model_helpers::is_valid(provider, model), "'{provider}' rejects its own model '{model}'");
        }
    }
}

#[test]
fn model_helpers_validation_edge_cases() {
    // Test invalid provider
    assert_eq!(model_helpers::supported_for("nonexistent"), None);
    assert_eq!(model_helpers::default_for("nonexistent"), None);
    assert!(!model_helpers::is_valid("nonexistent", "any-model"));

    // Test invalid models for valid providers
    assert!(!model_helpers::is_valid("openai", "invalid-model-id"));
    assert!(!model_helpers::is_valid("anthropic", "invalid-model-id"));
    assert!(!model_helpers::is_valid("google", "invalid-model-id"));
    assert!(!model_helpers::is_valid("openrouter", "invalid-model-id"));

    // Test valid models for valid providers
    assert!(model_helpers::is_valid("openai", models::openai::DEFAULT_MODEL));
    assert!(model_helpers::is_valid("anthropic", models::anthropic::DEFAULT_MODEL));
    assert!(model_helpers::is_valid("google", models::google::DEFAULT_MODEL));
    assert!(model_helpers::is_valid("openrouter", models::openrouter::DEFAULT_MODEL));
    assert!(model_helpers::is_valid("zai", models::zai::DEFAULT_MODEL));
}

#[test]
fn backwards_compatibility_constants() {
    // Ensure old constant names still work
    assert!(!models::GEMINI_3_FLASH_PREVIEW.is_empty());
    assert!(!models::GPT_5.is_empty());
    assert!(!models::CLAUDE_SONNET_5.is_empty());
    assert!(!models::CLAUDE_SONNET_5.is_empty());

    // Test that backwards compatibility constants match the new structure
    assert_eq!(models::GEMINI_3_FLASH_PREVIEW, models::google::GEMINI_3_FLASH_PREVIEW);
    assert_eq!(models::GPT_5, models::openai::GPT_5);
    assert_eq!(models::CLAUDE_SONNET_5, models::anthropic::CLAUDE_SONNET_5);
    assert_eq!(models::CLAUDE_SONNET_5, models::anthropic::CLAUDE_SONNET_5);
}
