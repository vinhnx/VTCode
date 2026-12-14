pub mod ranking;
pub mod suggestions;

pub use ranking::SuggestionRanker;
pub use suggestions::CompletionSuggestion;

use serde::{Deserialize, Serialize};

/// Type of completion suggestion
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum CompletionKind {
    Function,
    Method,
    Variable,
    Class,
    Struct,
    Enum,
    Trait,
    Module,
    Keyword,
    Snippet,
    Import,
    Type,
}

/// Code completion engine
pub struct CompletionEngine {}

impl Default for CompletionEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl CompletionEngine {
    pub fn new() -> Self {
        Self {}
    }
}
