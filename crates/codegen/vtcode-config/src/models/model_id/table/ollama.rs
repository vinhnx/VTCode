//! `ollama` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_ollama,
        display: table_display_ollama,
        description: table_description_ollama,
        provider: table_provider_ollama,
        parse: parse_table_ollama,
    },
    OllamaGptOss20b {
        provider: Ollama,
        id: models::ollama::GPT_OSS_20B,
        display: "GPT-OSS 20B (local)",
        description: "Local GPT-OSS 20B deployment served via Ollama with no external API dependency",
    },
    OllamaGptOss20bCloud {
        provider: OllamaCloud,
        id: models::ollama::GPT_OSS_20B_CLOUD,
        display: "GPT-OSS 20B (cloud)",
        description: "Cloud-hosted GPT-OSS 20B accessed through Ollama Cloud for efficient reasoning tasks",
    },
    OllamaGptOss120bCloud {
        provider: OllamaCloud,
        id: models::ollama::GPT_OSS_120B_CLOUD,
        display: "GPT-OSS 120B (cloud)",
        description: "Cloud-hosted GPT-OSS 120B accessed through Ollama Cloud for larger reasoning tasks",
    },
    OllamaMinimaxM3Cloud {
        provider: OllamaCloud,
        id: models::ollama::MINIMAX_M3_CLOUD,
        display: "MiniMax-M3 (cloud)",
        description: "Cloud-hosted MiniMax-M3 model served via Ollama Cloud",
    },
    OllamaMinimaxM31FlashCloud {
        provider: OllamaCloud,
        id: models::ollama::MINIMAX_M3_1_FLASH_CLOUD,
        display: "MiniMax M3.1 Flash (cloud)",
        description: "Cloud-hosted ultra-efficient MiniMax M3.1 Flash for agentic coding and computer use with native vision and thinking via Ollama Cloud",
    },
    OllamaGlm53Cloud {
        provider: OllamaCloud,
        id: models::ollama::GLM_5_3_CLOUD,
        display: "GLM-5.3 (cloud)",
        description: "Cloud-hosted GLM-5.3 flagship model for long-horizon tasks with 1M context via Ollama Cloud",
    },
    OllamaGlm53FlashCloud {
        provider: OllamaCloud,
        id: models::ollama::GLM_5_3_FLASH_CLOUD,
        display: "GLM-5.3 Flash (cloud)",
        description: "Cloud-hosted multimodal GLM-5.3 Flash model for coding and agentic workflows with 1M context via Ollama Cloud",
    },
    OllamaMistralLarge4Cloud {
        provider: OllamaCloud,
        id: models::ollama::MISTRAL_LARGE_4_CLOUD,
        display: "Mistral Large 4 (cloud)",
        description: "Cloud-hosted multimodal Mistral Large 4 model for coding and agentic workflows with 1M context via Ollama Cloud",
    },
    OllamaMuseSparkOpenCloud {
        provider: OllamaCloud,
        id: models::ollama::MUSE_SPARK_OPEN_CLOUD,
        display: "Muse Spark Open (cloud)",
        description: "Cloud-hosted multimodal Muse Spark Open model for coding, agentic workflows, and long-context reasoning via Ollama Cloud",
    },
    OllamaDeepSeekV41FlashCloud {
        provider: OllamaCloud,
        id: models::ollama::DEEPSEEK_V4_1_FLASH_CLOUD,
        display: "DeepSeek V4.1 Flash (cloud)",
        description: "Cloud-hosted multimodal DeepSeek V4.1 Flash model with 1M context via Ollama Cloud",
    },
    OllamaKimiK3Cloud {
        provider: OllamaCloud,
        id: models::ollama::KIMI_K3_CLOUD,
        display: "Kimi-K3 (cloud)",
        description: "Cloud-hosted Kimi K3 flagship model with 1M context and native vision via Ollama Cloud",
    },
    OllamaQwen435bA3b {
        provider: Ollama,
        id: models::ollama::QWEN4_35B_A3B,
        display: "Qwen4 35B A3B (Ollama)",
        description: "Qwen's newest efficient open model for coding, agents, and vision with a 1M-token context",
    },
    OllamaQwen3827b {
        provider: Ollama,
        id: models::ollama::QWEN3_8_27B,
        display: "Qwen3.8 27B (Ollama)",
        description: "Dense Qwen3.8 model for coding and long-horizon agentic work",
    },
    OllamaGemma4E4b {
        provider: Ollama,
        id: models::ollama::GEMMA_4_E4B,
        // Canonical id first (a parse list replaces the id arm); legacy `gemma4` keeps old configs parsing.
        parse: [models::ollama::GEMMA_4_E4B, "gemma4"],
        display: "Gemma 4 E4B (Ollama)",
        description: "Compact Gemma 4 model for local reasoning and multimodal coding",
    },
    OllamaGemma426bA4b {
        provider: Ollama,
        id: models::ollama::GEMMA_4_26B,
        display: "Gemma 4 26B A4B (Ollama)",
        description: "Gemma 4 workstation MoE for coding and agentic workflows",
    },
    OllamaInkling2Mini {
        provider: Ollama,
        id: models::ollama::INKLING_2_MINI_26B_A5B,
        display: "Inkling 2 Mini (Ollama)",
        description: "Compact coding and computer-use model with a 1M-token context",
    },
    OllamaInkling2SmallCloud {
        provider: OllamaCloud,
        id: models::ollama::INKLING_2_SMALL_CLOUD,
        display: "Inkling 2 Small (Ollama Cloud)",
        description: "Frontier agentic coding and knowledge model with vision and a 1M-token context",
    },
    // llama.cpp models
}
