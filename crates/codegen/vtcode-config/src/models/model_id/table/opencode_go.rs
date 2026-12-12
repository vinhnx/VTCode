//! `opencode_go` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_opencode_go,
        display: table_display_opencode_go,
        description: table_description_opencode_go,
        provider: table_provider_opencode_go,
        parse: parse_table_opencode_go,
    },
    OpenCodeGoGlm53 {
        provider: OpenCodeGo,
        id: models::opencode_go::GLM_5_3,
        parse: [],
        display: "GLM-5.3 (OpenCode Go)",
        description: "GLM-5.3 included with the OpenCode Go subscription for frontier long-horizon coding",
    },
    OpenCodeGoGpt56Luna {
        provider: OpenCodeGo,
        id: models::opencode_go::GPT_5_6_LUNA,
        parse: [],
        display: "GPT-5.6 Luna (OpenCode Go)",
        description: "GPT-5.6 Luna included with the OpenCode Go subscription for cost-sensitive workloads",
    },
    OpenCodeGoKimiK3 {
        provider: OpenCodeGo,
        id: models::opencode_go::KIMI_K3,
        parse: [],
        display: "Kimi K3 (OpenCode Go)",
        description: "Kimi K3 included with the OpenCode Go subscription for frontier agentic coding",
    },
    OpenCodeGoMinimaxM3 {
        provider: OpenCodeGo,
        id: models::opencode_go::MINIMAX_M3,
        parse: [],
        display: "MiniMax-M3 (OpenCode Go)",
        description: "MiniMax-M3 included with the OpenCode Go subscription for frontier agentic coding",
    },
    // Ollama models
}
