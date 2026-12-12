//! `mistral` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_mistral,
        display: table_display_mistral,
        description: table_description_mistral,
        provider: table_provider_mistral,
        parse: parse_table_mistral,
    },
    MistralLarge3 {
        provider: Mistral,
        id: models::mistral::MISTRAL_LARGE_3,
        display: "Mistral Large 3",
        description: "State-of-the-art open-weight general-purpose multimodal model with Mixture-of-Experts architecture",
    },
    MistralLarge4 {
        provider: Mistral,
        id: models::mistral::MISTRAL_LARGE_4,
        parse: [models::mistral::MISTRAL_LARGE_4, "mistral-large-2610", "mistral-large-4-0"],
        display: "Mistral Large 4",
        description: "Open-weight MoE flagship (49B active / 1.05T total) with 1M context and multimodal support",
    },
    // Hugging Face models
}
