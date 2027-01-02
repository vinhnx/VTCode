use serde::{Deserialize, Serialize};
use vtcode_macros::StringNewtype;

/// Session identifier for conversation persistence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, StringNewtype)]
pub struct SessionId(String);

impl SessionId {
    /// Generate a new random session identifier.
    pub fn generate() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
}

impl Default for SessionId {
    fn default() -> Self {
        Self::generate()
    }
}
