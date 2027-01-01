use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::fmt::Write;
use std::sync::Arc;
use vtcode_commons::is_context_capacity_message;
use vtcode_commons::llm::FinishReason;

use crate::config::types::{ReasoningEffortLevel, VerbosityLevel};
use crate::exec::events::CompactionMode;
use crate::llm::reasoning_effort::ReasoningEffortMapper;
use crate::llm::utils::truncate_to_token_limit;
use crate::llm::{
    collect_single_response,
    provider::{
        LLMProvider, LLMRequest, LLMResponse, Message, MessageContent, MessageRole, ResponsesCompactionOptions,
        ToolChoice, ToolDefinition,
    },
};

pub mod auto;
pub mod memory_envelope;

pub use crate::compaction::memory_envelope::{effective_context_budget, effective_session_context_budget};

mod config;
mod continuity;
mod history_bounds;
mod history_build;
mod native_inline;
mod retention;
mod strategy;
mod summarize;

pub use config::*;
pub use continuity::*;
pub(crate) use history_bounds::*;
pub(crate) use history_build::*;
pub(crate) use retention::*;
pub use strategy::*;
pub use summarize::*;

#[cfg(test)]
mod local_summary_budget_tests;

#[cfg(test)]
mod summarization_fork_bounds_tests;

#[cfg(test)]
mod tests;
