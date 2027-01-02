//! Error type returned when a tool call is resolved or dispatched.

use vtcode_macros::DebugNoInline;

/// Error type for tool execution
///
/// `Debug` via [`DebugNoInline`]: the `Internal(anyhow::Error)` variant carries an
/// arbitrary source chain formatted on tool-failure paths.
#[derive(DebugNoInline, thiserror::Error)]
pub enum ToolCallError {
    /// Error that should be sent back to the model
    #[error("Tool error: {0}")]
    RespondToModel(String),

    /// Internal error that should not be sent to the model
    #[error("Internal error: {0}")]
    Internal(#[from] anyhow::Error),

    /// Tool was rejected by approval policy
    #[error("Tool rejected: {0}")]
    Rejected(String),

    /// Tool timed out
    #[error("Tool timed out after {0}ms")]
    Timeout(u64),
}

impl ToolCallError {
    /// Create an error to respond to the model
    pub(crate) fn respond(message: impl Into<String>) -> Self {
        Self::RespondToModel(message.into())
    }
}
