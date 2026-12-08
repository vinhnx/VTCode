use super::*;
use crate::constants::model_helpers;

#[test]
fn model_helpers_cover_every_builtin_provider() {
    for provider in Provider::all_providers() {
        if provider == Provider::Poolside {
            continue;
        }
        let supported =
            model_helpers::supported_for(provider.as_ref()).unwrap_or_else(|| panic!("missing models for {provider}"));
        let default =
            model_helpers::default_for(provider.as_ref()).unwrap_or_else(|| panic!("missing default for {provider}"));
        assert!(supported.contains(&default), "default {default} is not supported by {provider}");
        if catalog_provider_keys().iter().any(|key| *key == provider.as_ref()) {
            assert!(
                model_catalog_entry(provider.as_ref(), default).is_some(),
                "default {default} is missing from the {provider} catalog"
            );
        }
    }
}

#[test]
fn provider_defaults_match_their_provider() {
    for provider in Provider::all_providers() {
        assert_eq!(
            ModelId::default_orchestrator_for_provider(provider).provider(),
            provider,
            "orchestrator default for {provider}"
        );
        assert_eq!(
            ModelId::default_single_for_provider(provider).provider(),
            provider,
            "single-agent default for {provider}"
        );
    }
}
