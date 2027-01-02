//! Unified tool invocation tracking
//!
//! Provides a unique `ToolInvocationId` that flows through the entire tool execution
//! pipeline, enabling correlation of logs, metrics, and state across different tracking
//! mechanisms (execution_context, execution_tracker, tool_ledger, execution_history).

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Unique identifier for a tool invocation.
///
/// UUID-based for global uniqueness across sessions and processes.
/// Implements Display for logging and correlation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolInvocationId(Uuid);

impl ToolInvocationId {
    /// Create a new unique invocation ID.
    #[inline]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    /// Parse from a string representation.
    pub fn parse(s: &str) -> Result<Self, uuid::Error> {
        Uuid::parse_str(s).map(Self)
    }

    /// Convert to a short 8-character prefix for compact logging.
    #[inline]
    pub fn short(&self) -> String {
        self.0.hyphenated().to_string()[..8].to_string()
    }
}

impl Default for ToolInvocationId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ToolInvocationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

impl From<Uuid> for ToolInvocationId {
    fn from(uuid: Uuid) -> Self {
        Self(uuid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_invocation_id_display() {
        let id = ToolInvocationId::new();
        let display = id.to_string();
        assert_eq!(display.len(), 36); // UUID hyphenated format
        assert!(display.contains('-'));
    }

    #[test]
    fn test_invocation_id_short() {
        let id = ToolInvocationId::new();
        let short = id.short();
        assert_eq!(short.len(), 8);
    }

    #[test]
    fn test_invocation_id_parse() {
        let id = ToolInvocationId::new();
        let s = id.to_string();
        let parsed = ToolInvocationId::parse(&s).unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn test_serde_roundtrip() {
        let id = ToolInvocationId::new();
        let json = serde_json::to_string(&id).unwrap();
        let parsed: ToolInvocationId = serde_json::from_str(&json).unwrap();
        assert_eq!(id, parsed);
    }
}
