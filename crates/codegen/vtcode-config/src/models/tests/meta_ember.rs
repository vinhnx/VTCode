use std::str::FromStr;

use crate::constants::models;
use crate::models::{ModelId, Provider, model_catalog_entry};

#[test]
fn meta_muse_ember_models() {
    for (id, variant, generation, pricing) in [
        (models::meta::MUSE_EMBER_1_1, ModelId::MetaMuseEmber11, "Muse-Ember-1.1", (7e-8, 3.5e-7, 2e-9)),
        (models::meta::MUSE_EMBER_1_0, ModelId::MetaMuseEmber10, "Muse-Ember-1.0", (1e-7, 5e-7, 4e-9)),
    ] {
        assert_eq!(variant.as_str(), id);
        assert_eq!(ModelId::from_str(id).unwrap(), variant);
        assert_eq!(variant.provider(), Provider::Meta);
        assert!(variant.is_efficient_variant());
        assert!(!variant.is_top_tier());
        assert_eq!(variant.generation(), generation);
        assert!(models::meta::SUPPORTED_MODELS.contains(&id));
        assert!(models::meta::REASONING_MODELS.contains(&id));

        let catalog = model_catalog_entry("meta", id).expect("Meta Muse Ember catalog entry");
        assert_eq!(catalog.context_window, 1_048_576);
        assert!(catalog.reasoning);
        assert!(catalog.tool_call);
        assert_eq!(catalog.input_modalities, &["text", "image", "video", "audio", "pdf"]);
        assert_eq!(catalog.pricing.input, Some(pricing.0));
        assert_eq!(catalog.pricing.output, Some(pricing.1));
        assert_eq!(catalog.pricing.cache_read, Some(pricing.2));
    }
}
