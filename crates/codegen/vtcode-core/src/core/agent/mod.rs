//! Agent system for intelligent conversation management

pub mod blocked_handoff;
pub mod cache_health;
pub(crate) mod compaction_checkpoint;
pub mod completion;
pub mod context_reset;
pub mod harness_artifacts;
pub mod harness_kernel;

pub mod config;
pub(crate) mod conversation;
pub mod error_recovery;
pub mod events;
pub mod features;
pub mod hash_utils;
pub mod hypothesis;
pub mod progress_monitor;
pub mod refusal;
pub mod request_envelope;
pub mod result_reducers;
pub mod runner;
pub mod runtime;
pub mod session;
pub mod session_config;
pub mod snapshots;
pub mod state;
pub mod steering;
pub mod task;
pub mod tool_batching;
pub mod tool_catalog;
pub mod types;

// Re-export main types for convenience
pub use blocked_handoff::{
    BlockedHandoffArtifacts, BlockedHandoffInfo, BlockedHandoffResume, clear_current_blocked_handoff_for_session,
    read_current_blocked_handoff, write_blocked_handoff_with_resume,
};
pub use features::{FeatureGate, FeatureSet, FeatureStage, OpenResponsesFeature};
pub use hypothesis::{MismatchEvidence, MismatchKind, append_revision_guidance, classify_mismatch, revision_guidance};
pub use session_config::ResolvedSessionConfig;

pub use types::*;
