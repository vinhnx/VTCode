#![allow(
    clippy::collapsible_if,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]

use self::wire::function_calling::FunctionCall as GeminiFunctionCall;
use self::wire::{
    Candidate, Content, FunctionDeclaration, GenerateContentRequest, GenerateContentResponse, Interaction,
    InteractionContent, InteractionInput, InteractionOutput, InteractionRequest, InteractionResult, InteractionTool,
    InteractionToolChoice, InteractionTurn, InteractionTurnContent, Part, StreamingCandidate, StreamingConfig,
    StreamingError, StreamingProcessor, StreamingResponse, SystemInstruction, Tool, ToolConfig, UsageMetadata,
};
use self::wire::{FunctionCallingConfig, FunctionResponse};
use crate::client::LLMClient;
use crate::error_display;
use crate::provider::{
    FinishReason, FunctionCall, LLMError, LLMNormalizedStream, LLMProvider, LLMRequest, LLMResponse, LLMStream,
    LLMStreamEvent, Message, MessageRole, NormalizedStreamEvent, ReasoningSource, ToolCall, ToolChoice,
};
use async_stream::try_stream;
use async_trait::async_trait;
use futures::StreamExt;
use hashbrown::HashMap;
use reqwest::Client as HttpClient;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing;
use vtcode_config::TimeoutsConfig;
use vtcode_config::constants::{env_vars, models, urls};
use vtcode_config::core::{AnthropicConfig, GeminiPromptCacheMode, GeminiPromptCacheSettings, PromptCachingConfig};
use vtcode_config::types::ReasoningEffortLevel;

pub(crate) const UNSUPPORTED_MEDIA_OUTPUT_MESSAGE: &str =
    "Gemini returned non-text media output, which VT Code cannot surface yet.";

use super::common::{extract_prompt_cache_settings, override_base_url, resolve_model};
use super::error_handling::{format_network_error, is_rate_limit_error, transient_rate_limit_error};

mod client;
mod explicit_cache;
pub(crate) mod helpers;
mod llm_provider;
mod provider;
mod sanitize;
#[cfg(test)]
mod tests;
pub mod wire;

pub use provider::GeminiProvider;
pub(crate) use sanitize::sanitize_function_parameters;
