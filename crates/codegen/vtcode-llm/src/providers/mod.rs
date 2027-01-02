#![expect(
    unused_results,
    reason = "Provider adapters intentionally discard map replacement, stream-drain, builder, and background-task results after applying wire state."
)]

pub mod anthropic;
pub mod anthropic_types;
pub mod deepseek;
pub mod error_handling;
pub mod gemini;
pub mod huggingface;
pub mod llamacpp;
pub mod lmstudio;
pub mod local_readiness;
pub mod local_server;
pub mod merge_gateway;
pub mod meta;
pub mod mimo;
pub mod minimax;
pub mod mistral;
pub mod moonshot;
pub mod nvidia;
pub mod ollama;
pub mod openai;
mod openai_compat;
pub mod openresponses;
pub mod openrouter;
pub mod qwen;
pub mod stepfun;
pub mod vercel;
pub mod xai;
pub mod zai;

pub mod common;
#[cfg(feature = "copilot")]
pub mod copilot;
pub mod custom_provider;
pub mod reasoning;
pub mod shared;
pub use shared::TagStreamSanitizer;

#[cfg(test)]
mod stream_end_tests;
#[cfg(test)]
mod test_support;

// Re-export commonly used constants from vtcode-commons::tool_types
pub use vtcode_commons::tool_types::{ERROR_DETECTION_PATTERNS, MAX_SEARCH_RESULTS};

pub use reasoning::clean_reasoning_text;
pub use reasoning::{ReasoningBuffer, ReasoningSegment, extract_reasoning_trace, split_reasoning_from_text};

pub use anthropic::AnthropicProvider;
#[cfg(feature = "copilot")]
pub use copilot::CopilotProvider;
pub use custom_provider::CustomProviderBackendRouter;
pub use deepseek::DeepSeekProvider;
pub use gemini::GeminiProvider;
pub use huggingface::HuggingFaceProvider;
pub use llamacpp::LlamaCppProvider;
pub use lmstudio::LmStudioProvider;
pub use merge_gateway::MergeGatewayProvider;
pub use meta::MetaProvider;
pub use mimo::MiMoProvider;
pub use minimax::MinimaxProvider;
pub use mistral::MistralProvider;
pub use moonshot::MoonshotProvider;
pub use nvidia::NvidiaProvider;
pub use ollama::OllamaProvider;
pub use openai::OpenAIProvider;
pub use openresponses::OpenResponsesProvider;
pub use openrouter::OpenRouterProvider;
pub use qwen::QwenProvider;
pub use stepfun::StepFunProvider;
pub use vercel::VercelProvider;
pub use xai::XAIProvider;
pub use zai::ZAIProvider;
