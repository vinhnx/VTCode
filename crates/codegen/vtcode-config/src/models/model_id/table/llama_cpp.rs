//! `llama_cpp` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_llama_cpp,
        display: table_display_llama_cpp,
        description: table_description_llama_cpp,
        provider: table_provider_llama_cpp,
        parse: parse_table_llama_cpp,
    },
    LlamaCppQwen435bA3b {
        provider: LlamaCpp,
        id: models::llamacpp::QWEN4_35B_A3B,
        display: "Qwen4 35B A3B (llama.cpp)",
        description: "Qwen's newest efficient open model for coding, agents, and vision with a 1M-token context",
    },
    LlamaCppQwen3827b {
        provider: LlamaCpp,
        id: models::llamacpp::QWEN3_8_27B,
        display: "Qwen3.8 27B (llama.cpp)",
        description: "Dense Qwen3.8 model for coding and long-horizon agentic work",
    },
    LlamaCppGemma426bA4b {
        provider: LlamaCpp,
        id: models::llamacpp::GEMMA_4_26B_A4B,
        display: "Gemma 4 26B A4B (llama.cpp)",
        description: "Gemma 4 desktop MoE model served through llama.cpp with strong reasoning and fast local inference",
    },
    LlamaCppGemma4E4b {
        provider: LlamaCpp,
        id: models::llamacpp::GEMMA_4_E4B,
        display: "Gemma 4 E4B (llama.cpp)",
        description: "Tiny-footprint Gemma 4 local model served through llama.cpp for phones and low-end laptops",
    },
    LlamaCppGptOss20b {
        provider: LlamaCpp,
        id: models::llamacpp::GPT_OSS_20B,
        display: "GPT-OSS 20B (llama.cpp)",
        description: "OpenAI's open-weight GPT-OSS 20B model served locally through llama.cpp",
    },
    LlamaCppInkling2Mini {
        provider: LlamaCpp,
        id: models::llamacpp::INKLING_2_MINI,
        display: "Inkling 2 Mini (llama.cpp)",
        description: "Compact coding and computer-use model with a 1M-token context",
    },
    // MiniMax models
}
