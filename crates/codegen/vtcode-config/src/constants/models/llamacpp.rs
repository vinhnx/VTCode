pub const DEFAULT_MODEL: &str = INKLING_2_MINI;
pub const SUPPORTED_MODELS: &[&str] = &[
    QWEN4_35B_A3B,
    QWEN3_8_27B,
    GEMMA_4_E4B,
    GEMMA_4_26B_A4B,
    GPT_OSS_20B,
    INKLING_2_MINI,
];
/// Only models with a native thinking channel advertise reasoning effort;
/// the rest still reason via their chat template without an effort field.
pub const REASONING_MODELS: &[&str] = &[QWEN4_35B_A3B, QWEN3_8_27B, GPT_OSS_20B, INKLING_2_MINI];

pub(crate) const QWEN4_35B_A3B: &str = "qwen4-35b-a3b";
pub(crate) const QWEN3_8_27B: &str = "qwen3.8-27b";
pub(crate) const GEMMA_4_E4B: &str = "gemma-4-e4b";
pub(crate) const GEMMA_4_26B_A4B: &str = "gemma-4-26b-a4b";
pub(crate) const GPT_OSS_20B: &str = "gpt-oss-20b";
pub(crate) const INKLING_2_MINI: &str = "inkling-2-mini";
