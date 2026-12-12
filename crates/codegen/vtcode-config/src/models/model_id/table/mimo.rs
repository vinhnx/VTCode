//! `mimo` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_mimo,
        display: table_display_mimo,
        description: table_description_mimo,
        provider: table_provider_mimo,
        parse: parse_table_mimo,
    },
    MiMoV26Pro {
        provider: MiMo,
        id: models::mimo::MIMO_V2_6_PRO,
        display: "MiMo V2.6 Pro",
        description: "Xiaomi's flagship reasoning model with advanced capabilities (1M context)",
    },
    MiMoV26Flash {
        provider: MiMo,
        id: models::mimo::MIMO_V2_6_FLASH,
        display: "MiMo V2.6 Flash",
        description: "Xiaomi's efficient high-volume model for professional office scenarios (1M context)",
    },
    MiMoV26ProUltraspeed {
        provider: MiMo,
        id: models::mimo::MIMO_V2_6_PRO_ULTRASPEED,
        display: "MiMo V2.6 Pro UltraSpeed",
        description: "Xiaomi's fastest flagship variant for real-time production scenarios (1M context)",
    },
    // Moonshot models
}
