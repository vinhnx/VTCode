//! ATIF v2.0 `"trajectories"` NDJSON projection of the internal v1.4 fold.
//!
//! One root trajectory per document (root `trajectory_id` may equal
//! `session_id`). Record order obeys the spec: line-1 `meta` (with a
//! lightweight manifest preview), `session`, `trajectory`, then ascending
//! `step` records. Subagent/branch sibling splitting needs actor-grouped
//! folding the v1 builder does not do; `actor_id` is preserved per step as
//! `agent_name` instead of fabricating lineage.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::canonical::CanonicalAction;

/// Wire schema version emitted by this projection.
const ATIF_V2_SCHEMA_VERSION: &str = "ATIF-v2.0";
/// Inline preview ceiling for oversized text fields (spec recommendation).
const INLINE_PREVIEW_BYTES: usize = 16 * 1024;
/// Namespaced extension key preserving the v1 payload losslessly.
const VTCODE_V1_EXTENSION: &str = "io.vtcode.v1";

pub type Extensions = BTreeMap<String, Value>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DocumentMeta {
    schema_version: String,
    document_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    create_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manifest: Option<DocumentManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DocumentManifest {
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    sessions: Vec<AtifRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    trajectories: Vec<AtifRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentMetadata {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ErrorInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Session {
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_metrics: Option<FinalMetrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrajectoryMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<AgentMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_step_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_metrics: Option<FinalMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

/// Inclusive token accounting: `input_tokens` already contains cache
/// read/write tokens; `output_tokens` contains reasoning tokens. VT Code's
/// `normalized_turn_usage` guarantees this upstream (Anthropic/Minimax
/// exclusive counts are summed there); the `max` guard only keeps the
/// emitted document spec-valid if a future producer regresses.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StepMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FinalMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    total_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_cost_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_steps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TruncationInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    original_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    strategy: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FieldModification {
    #[serde(skip_serializing_if = "Option::is_none")]
    truncation: Option<TruncationInfo>,
}

pub type ModifiedFields = BTreeMap<String, FieldModification>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompactionInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    trigger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReasoningContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContentPart {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    part_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<ReasoningContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    modified_fields: Option<ModifiedFields>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Action {
    action_id: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    action_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arguments: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<Vec<ContentPart>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    errored: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ErrorInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canonical: Option<CanonicalAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Step {
    step_id: u64,
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compaction: Option<CompactionInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    content: Vec<ContentPart>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    actions: Vec<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metrics: Option<StepMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

/// One NDJSON line envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AtifRecord {
    Meta {
        meta: DocumentMeta,
    },
    Session {
        session_id: String,
        session: Session,
    },
    Trajectory {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        trajectory_id: String,
        trajectory: TrajectoryMeta,
    },
    Step {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        trajectory_id: String,
        step: Step,
    },
}

mod project;
#[cfg(test)]
mod tests;

pub use project::project;
