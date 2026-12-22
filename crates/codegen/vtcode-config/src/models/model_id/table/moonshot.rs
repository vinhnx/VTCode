//! `moonshot` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_moonshot,
        display: table_display_moonshot,
        description: table_description_moonshot,
        provider: table_provider_moonshot,
        parse: parse_table_moonshot,
    },
    MoonshotKimiK31Pro {
        provider: Moonshot,
        id: models::moonshot::KIMI_K3_1_PRO,
        display: "Kimi K3.1 Pro (Moonshot)",
        description: "Kimi K3.1 Pro - Moonshot.ai's 3T-class open-weight flagship with 1M context and always-on reasoning",
    },
    MoonshotKimiK32Flash {
        provider: Moonshot,
        id: models::moonshot::KIMI_K3_2_FLASH,
        display: "Kimi K3.2 Flash (Moonshot)",
        description: "Kimi K3.2 Flash - Moonshot.ai's fast, efficient K3 family model with 1M context, native image/video input, and always-on reasoning",
    },
    MoonshotKimiK3 {
        provider: Moonshot,
        id: models::moonshot::KIMI_K3,
        display: "Kimi K3 (Moonshot)",
        description: "Kimi K3 - Moonshot.ai's 2.8T parameter flagship with Delta Attention, native vision, 1M context, and always-on deep reasoning",
    },
    // OpenCode Zen models (parse only via the `opencode/`/`opencode-zen/` prefix)
    // OpenCode Go models (parse only via the `opencode-go/` prefix)
}
