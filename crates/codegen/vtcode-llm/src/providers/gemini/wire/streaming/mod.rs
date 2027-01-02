pub mod errors;
pub mod processor;

pub use errors::StreamingError;
pub use processor::{StreamingConfig, StreamingProcessor};

use serde::{Deserialize, Serialize};

/// Streaming metrics for monitoring and debugging
#[derive(Debug, Clone, Default)]
pub struct StreamingMetrics {
    total_chunks: usize,
    total_bytes: usize,
    total_requests: usize,

    error_count: usize,
}

/// Streaming response structure
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamingResponse {
    pub(crate) candidates: Vec<StreamingCandidate>,
    pub(crate) usage_metadata: Option<super::models::UsageMetadata>,
}

/// Streaming candidate structure
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamingCandidate {
    pub(crate) content: super::models::Content,
    pub(crate) finish_reason: Option<String>,
    pub(crate) index: Option<usize>,
}
