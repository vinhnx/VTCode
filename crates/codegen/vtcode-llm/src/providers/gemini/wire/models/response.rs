use super::Content;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerateContentResponse {
    pub(crate) candidates: Vec<Candidate>,
    #[serde(default, rename = "promptFeedback")]
    pub(crate) prompt_feedback: Option<Value>,
    #[serde(default, rename = "usageMetadata")]
    pub(crate) usage_metadata: Option<UsageMetadata>,
}

/// Token accounting for one `generateContent` call. `cachedContentTokenCount`
/// is the implicit/explicit cache-hit count the caching docs use to compute
/// the hit rate (`cached / prompt`), so it must reach `Usage` instead of
/// being dropped with the rest of the metadata.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageMetadata {
    #[serde(default)]
    pub(crate) prompt_token_count: Option<u32>,
    #[serde(default)]
    pub(crate) candidates_token_count: Option<u32>,
    #[serde(default)]
    pub(crate) total_token_count: Option<u32>,
    #[serde(default)]
    pub(crate) cached_content_token_count: Option<u32>,
    #[serde(default)]
    pub(crate) thoughts_token_count: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub(crate) content: Content,
    #[serde(default, rename = "finishReason")]
    pub(crate) finish_reason: Option<String>,
}
