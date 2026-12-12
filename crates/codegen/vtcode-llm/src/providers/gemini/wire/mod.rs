//! Gemini wire types and transport helpers owned by the provider tree.

pub mod client;
pub mod function_calling;
pub mod interactions;
pub mod models;
mod parts;
pub mod streaming;

pub use client::{Client, ClientConfig};
pub use function_calling::{FunctionCall, FunctionCallingConfig, FunctionResponse};
pub(crate) use interactions::{
    Interaction, InteractionContent, InteractionInput, InteractionOutput, InteractionRequest, InteractionResult,
    InteractionTool, InteractionToolChoice, InteractionTurn, InteractionTurnContent,
};
pub use models::request::{GenerationConfig, ThinkingConfig};
pub use models::{
    Candidate, Content, FunctionDeclaration, GenerateContentRequest, GenerateContentResponse, InlineData, Part,
    ServerToolCall, ServerToolResponse, SystemInstruction, Tool, ToolConfig, UsageMetadata,
};
pub use parts::{GEMINI_PRESERVED_PARTS_PREFIX, parts_from_message_content, preserved_parts_from_message};
pub use streaming::{
    StreamingCandidate, StreamingConfig, StreamingError, StreamingMetrics, StreamingProcessor, StreamingResponse,
};
