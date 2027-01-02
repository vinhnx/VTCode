//! LLM integration layer: the provider trait, the provider factory, and model routing.

/// Provider capability declarations and feature detection.
pub mod capabilities;
/// Simplified LLM client trait and adapter.
pub mod client;
/// Human-readable error formatting for LLM errors.
pub mod error_display;
/// LLM provider factory and global registry.
pub mod factory;
/// Shared HTTP client utilities for provider implementations.
pub mod http_client;
/// Lightweight (cheap/fast) model routing for auxiliary features.
pub mod lightweight_routing;
/// Model resolution, availability checks, and dynamic metadata.
pub mod model_resolver;
/// Core LLM provider trait and error types.
pub mod provider;
/// Re-exported provider implementations.
pub mod providers;
/// Shared idle-gap tracker for detecting when the provider prompt cache has
/// likely expired between dispatched LLM requests.
pub mod request_gap;
/// Adapter for the Rig agent framework.
pub mod rig_adapter;
pub use vtcode_llm::reasoning_effort;
mod single_response;
/// LLM request/response types, errors, and backend kind.
pub mod types;
/// Provider-normalized usage accumulation and cache-aware session cost estimation.
pub mod usage_cost;
/// Shared utilities for request/response processing.
pub mod utils;

// Re-export main types for backward compatibility
pub use capabilities::ProviderCapabilities;
pub use client::{AnyClient, ProviderClientAdapter, make_client};
pub use factory::{create_provider_with_config, get_factory, infer_provider_from_model};
pub use lightweight_routing::{
    LightweightFeature, LightweightRouteResolution, LightweightRouteSource, ModelRoute, auto_lightweight_model,
    create_provider_for_model_route, lightweight_model_choices, resolve_lightweight_route,
};
pub use model_resolver::{DynamicModelMeta, DynamicModelRef, ModelAvailability, ModelResolver, ResolvedModel};
pub use provider::{FinishReason, LLMStream, LLMStreamEvent, Usage};
pub use providers::{
    AnthropicProvider, GeminiProvider, HuggingFaceProvider, MergeGatewayProvider, MetaProvider, OllamaProvider,
    OpenAIProvider, ZAIProvider,
};
pub use single_response::collect_single_response;

pub use types::{LLMError, LLMResponse};
