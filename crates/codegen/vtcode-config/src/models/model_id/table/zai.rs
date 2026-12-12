//! `zai` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_zai,
        display: table_display_zai,
        description: table_description_zai,
        provider: table_provider_zai,
        parse: parse_table_zai,
    },
    ZaiGlm53 {
        provider: ZAI,
        id: models::zai::GLM_5_3,
        display: "GLM 5.3",
        description: "Z.ai flagship coding model with frontier long-horizon agentic performance and 1M-token context",
    },
    ZaiGlm53Flash {
        provider: ZAI,
        id: models::zai::GLM_5_3_FLASH,
        display: "GLM 5.3 Flash",
        description: "Z.ai efficient multimodal model with hybrid sparse+linear attention, 320B total / 18B active, 1M context and native vision",
    },
    ZaiGlm53Flashx {
        provider: ZAI,
        id: models::zai::GLM_5_3_FLASHX,
        display: "GLM 5.3 FlashX",
        description: "Z.ai high-speed Flash variant with faster inference (up to 200 tok/s), 320B total / 18B active, 1M context and native vision",
    },
    ZaiGlm54 {
        provider: ZAI,
        id: models::zai::GLM_5_4,
        display: "GLM 5.4",
        description: "Z.ai flagship Loop Transformer model with generalized coding, 1M context and native vision",
    },
    // MiMo models
}
