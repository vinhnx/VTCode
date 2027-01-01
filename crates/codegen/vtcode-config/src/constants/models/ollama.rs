const DEFAULT_LOCAL_MODEL: &str = INKLING_2_MINI_26B_A5B;
pub(crate) const DEFAULT_CLOUD_MODEL: &str = INKLING_2_SMALL_CLOUD;
pub const DEFAULT_MODEL: &str = DEFAULT_LOCAL_MODEL;
pub(crate) const SUPPORTED_CLOUD_MODELS: &[&str] = &[
    DEFAULT_CLOUD_MODEL,
    GPT_OSS_20B_CLOUD,
    GPT_OSS_120B_CLOUD,
    GLM_5_3_CLOUD,
    GLM_5_3_FLASH_CLOUD,
    MISTRAL_LARGE_4_CLOUD,
    MUSE_SPARK_OPEN_CLOUD,
    GEMINI_3_1_PRO_PREVIEW_LATEST_CLOUD,
    MINIMAX_M3_CLOUD,
    MINIMAX_M3_1_FLASH_CLOUD,
    KIMI_K3_CLOUD,
    DEEPSEEK_V4_1_FLASH_CLOUD,
];
pub const SUPPORTED_MODELS: &[&str] = &[
    DEFAULT_LOCAL_MODEL,
    GPT_OSS_20B,
    QWEN4_35B_A3B,
    QWEN3_8_27B,
    GEMMA_4_E4B,
    GEMMA_4_26B,
    DEFAULT_CLOUD_MODEL,
    GPT_OSS_20B_CLOUD,
    GPT_OSS_120B_CLOUD,
    GLM_5_3_CLOUD,
    GLM_5_3_FLASH_CLOUD,
    MISTRAL_LARGE_4_CLOUD,
    MUSE_SPARK_OPEN_CLOUD,
    GEMINI_3_1_PRO_PREVIEW_LATEST_CLOUD,
    MINIMAX_M3_CLOUD,
    MINIMAX_M3_1_FLASH_CLOUD,
    KIMI_K3_CLOUD,
    DEEPSEEK_V4_1_FLASH_CLOUD,
];

/// Models that emit structured reasoning traces when `think` is enabled
pub const REASONING_MODELS: &[&str] = &[
    GPT_OSS_20B,
    QWEN4_35B_A3B,
    QWEN3_8_27B,
    GEMMA_4_E4B,
    GEMMA_4_26B,
    INKLING_2_MINI_26B_A5B,
    INKLING_2_SMALL_CLOUD,
    GPT_OSS_20B_CLOUD,
    GPT_OSS_120B_CLOUD,
    GLM_5_3_CLOUD,
    GLM_5_3_FLASH_CLOUD,
    MISTRAL_LARGE_4_CLOUD,
    MUSE_SPARK_OPEN_CLOUD,
    GEMINI_3_1_PRO_PREVIEW_LATEST_CLOUD,
    MINIMAX_M3_CLOUD,
    MINIMAX_M3_1_FLASH_CLOUD,
    KIMI_K3_CLOUD,
    DEEPSEEK_V4_1_FLASH_CLOUD,
];

/// Models that require an explicit reasoning effort level instead of boolean toggle
pub const REASONING_LEVEL_MODELS: &[&str] = &[
    GPT_OSS_20B,
    QWEN4_35B_A3B,
    QWEN3_8_27B,
    INKLING_2_SMALL_CLOUD,
    GPT_OSS_20B_CLOUD,
    GPT_OSS_120B_CLOUD,
    GLM_5_3_CLOUD,
    GLM_5_3_FLASH_CLOUD,
];

pub const GPT_OSS_20B: &str = "gpt-oss:20b";
pub const GPT_OSS_20B_CLOUD: &str = "gpt-oss:20b-cloud";
pub const GPT_OSS_120B_CLOUD: &str = "gpt-oss:120b-cloud";
pub(crate) const INKLING_2_SMALL_CLOUD: &str = "inkling-2-small:cloud";
pub const GLM_5_3_CLOUD: &str = "glm-5.3:cloud";
pub(crate) const GLM_5_3_FLASH_CLOUD: &str = "glm-5.3-flash:cloud";
pub(crate) const MISTRAL_LARGE_4_CLOUD: &str = "mistral-large-4:cloud";
pub(crate) const MUSE_SPARK_OPEN_CLOUD: &str = "muse-spark-open:cloud";
const GEMINI_3_1_PRO_PREVIEW_LATEST_CLOUD: &str = "gemini-3.1-pro-preview:latest";
pub const MINIMAX_M3_CLOUD: &str = "minimax-m3:cloud";
pub(crate) const MINIMAX_M3_1_FLASH_CLOUD: &str = "minimax-m3.1-flash:cloud";
pub(crate) const KIMI_K3_CLOUD: &str = "kimi-k3:cloud";
pub(crate) const QWEN4_35B_A3B: &str = "qwen4:35b-a3b";
pub(crate) const QWEN3_8_27B: &str = "qwen3.8:27b";
pub(crate) const GEMMA_4_E4B: &str = "gemma4:e4b";
pub(crate) const GEMMA_4_26B: &str = "gemma4:26b";
pub(crate) const INKLING_2_MINI_26B_A5B: &str = "inkling-2-mini:26b-a5b";
pub(crate) const DEEPSEEK_V4_1_FLASH_CLOUD: &str = "deepseek-v4.1-flash:cloud";
