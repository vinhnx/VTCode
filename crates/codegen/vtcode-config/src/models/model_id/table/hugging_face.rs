//! `hugging_face` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_hugging_face,
        display: table_display_hugging_face,
        description: table_description_hugging_face,
        provider: table_provider_hugging_face,
        parse: parse_table_hugging_face,
    },
    HuggingFaceOpenAIGptOss20b {
        provider: HuggingFace,
        id: models::huggingface::OPENAI_GPT_OSS_20B_MODEL_ID,
        // Bare id stays parseable for persisted profiles; the HF provider
        // strips the synthetic suffix before sending on the wire.
        parse: [models::huggingface::OPENAI_GPT_OSS_20B_MODEL_ID, models::huggingface::OPENAI_GPT_OSS_20B],
        display: "GPT-OSS 20B (HF)",
        description: "OpenAI GPT-OSS 20B via Hugging Face router",
    },
    HuggingFaceOpenAIGptOss120b {
        provider: HuggingFace,
        id: models::huggingface::OPENAI_GPT_OSS_120B_MODEL_ID,
        // Bare id stays parseable for persisted profiles; see above.
        parse: [models::huggingface::OPENAI_GPT_OSS_120B_MODEL_ID, models::huggingface::OPENAI_GPT_OSS_120B],
        display: "GPT-OSS 120B (HF)",
        description: "OpenAI GPT-OSS 120B via Hugging Face router",
    },
    HuggingFaceGlm53FlashTogether {
        provider: HuggingFace,
        id: models::huggingface::ZAI_GLM_5_3_FLASH_TOGETHER,
        display: "GLM-5.3 Flash (Together)",
        description: "Z.ai GLM-5.3 Flash via Together inference provider on HuggingFace router. Efficient multimodal model with hybrid sparse+linear attention (320B/18B, 1M context, native vision).",
    },
    HuggingFaceGlm53Together {
        provider: HuggingFace,
        id: models::huggingface::ZAI_GLM_5_3_TOGETHER,
        display: "GLM-5.3 (Together)",
        description: "Z.ai GLM-5.3 via Together inference provider on HuggingFace router. Frontier coding model with 1M context.",
    },
    HuggingFaceKimiK3Together {
        provider: HuggingFace,
        id: models::huggingface::KIMI_K3_TOGETHER,
        display: "Kimi K3 (Together)",
        description: "Kimi K3 2.8T flagship with 1M context and native vision via Together inference provider on HuggingFace router.",
    },
    HuggingFaceMinimaxM3Novita {
        provider: HuggingFace,
        id: models::huggingface::MINIMAX_M3_NOVITA,
        display: "MiniMax-M3 (Novita)",
        description: "MiniMax-M3 model via Novita inference provider on HuggingFace router. Frontier multimodal coding model with 1M context window.",
    },
    HuggingFaceMuseSparkOpenBaseten {
        provider: HuggingFace,
        id: models::huggingface::META_MUSE_SPARK_OPEN_BASETEN,
        parse: [
            models::huggingface::META_MUSE_SPARK_OPEN_BASETEN,
            "meta-models/Muse-Spark-Open-816B-A42B",
        ],
        display: "Muse Spark Open (HF/Baseten)",
        description: "Meta Muse Spark Open 816B-A42B open-weight flagship for coding and agentic work with 1M context via Baseten on HuggingFace router.",
    },
    // StepFun models
}
