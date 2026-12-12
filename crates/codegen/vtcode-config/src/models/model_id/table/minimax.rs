//! `minimax` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_minimax,
        display: table_display_minimax,
        description: table_description_minimax,
        provider: table_provider_minimax,
        parse: parse_table_minimax,
    },
    MinimaxM4 {
        provider: Minimax,
        id: models::minimax::MINIMAX_M4,
        display: "MiniMax M4",
        description: "2.74T-parameter natively multimodal flagship with 66B active parameters per token and a 1M-token context window",
    },
    MinimaxM3 {
        provider: Minimax,
        id: models::minimax::MINIMAX_M3,
        display: "MiniMax-M3",
        description: "Frontier multimodal coding model with 1M context window",
    },
    MinimaxM31Flash {
        provider: Minimax,
        id: models::minimax::MINIMAX_M3_1_FLASH,
        display: "MiniMax-M3.1-Flash",
        description: "Latest ultra-efficient multimodal model with 1M context and tunable thinking depth",
    },
    // xAI models
}
