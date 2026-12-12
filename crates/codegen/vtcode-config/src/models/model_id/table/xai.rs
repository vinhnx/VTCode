//! `xai` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_xai,
        display: table_display_xai,
        description: table_description_xai,
        provider: table_provider_xai,
        parse: parse_table_xai,
    },
    XaiGrok46 {
        provider: XAI,
        id: models::xai::GROK_4_6,
        display: "Grok 4.6",
        description: "xAI's flagship reasoning model with reasoning_effort support (500k context)",
    },
    XaiGrok47 {
        provider: XAI,
        id: models::xai::GROK_4_7,
        display: "Grok 4.7",
        description: "xAI's flagship reasoning model with reasoning_effort support (500k context)",
    },
    // Vercel AI Gateway models (ids use the gateway's native `vendor/model` format)
}
