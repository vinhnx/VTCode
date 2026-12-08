pub const DEFAULT_MODEL: &str = INKLING_2_MINI;
pub const SUPPORTED_MODELS: &[&str] = &[
    QWEN4_35B_A3B,
    QWEN3_8_27B,
    GEMMA_4_E4B,
    GEMMA_4_26B_A4B,
    GPT_OSS_20B,
    INKLING_2_MINI,
];
/// Only models with a native thinking channel advertise reasoning;
/// the rest still run via their chat template without an effort field.
pub const REASONING_MODELS: &[&str] = &[QWEN4_35B_A3B, QWEN3_8_27B, GPT_OSS_20B, INKLING_2_MINI];

pub const QWEN4_35B_A3B: &str = "unsloth/Qwen4-35B-A3B-GGUF";
pub const QWEN3_8_27B: &str = "unsloth/Qwen3.8-27B-GGUF";
pub const GEMMA_4_E4B: &str = "unsloth/gemma-4-E4B-it-GGUF";
pub const GEMMA_4_26B_A4B: &str = "unsloth/gemma-4-26B-A4B-it-GGUF";
pub const GPT_OSS_20B: &str = "unsloth/gpt-oss-20b-GGUF";
pub const INKLING_2_MINI: &str = "unsloth/Inkling-2-Mini-GGUF";
