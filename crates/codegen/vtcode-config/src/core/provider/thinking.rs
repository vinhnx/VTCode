use serde::{Deserialize, Serialize};

/// Controls how thinking content is returned in Anthropic API responses.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingDisplayMode {
    /// Thinking blocks contain summarized thinking text (default on Claude 4 models).
    Summarized,
    /// Thinking blocks are returned with an empty `thinking` field (default on Claude Opus 4.7).
    Omitted,
    /// Only the short progress updates written between tool calls come back as
    /// text; reasoning stays hidden (Claude Sonnet 5.5, Claude Opus 5.5,
    /// Claude Fable 5.x). Sent with the `thinking-display-updates-2026-08-18`
    /// beta.
    Updates,
    /// Catch-all for unknown display modes added by the Anthropic API.
    #[serde(other)]
    Unknown,
}

impl ThinkingDisplayMode {
    /// Returns the string representation for the API wire format.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Summarized => "summarized",
            Self::Omitted => "omitted",
            Self::Updates => "updates",
            Self::Unknown => "unknown",
        }
    }
}

/// What the Claude API does with a replayed thinking block whose conversation
/// prefix (`system`, `tools`, earlier messages) changed since the block was
/// produced. Sent as `thinking.block_binding.prefix_mismatch_behavior` with
/// the `thinking-binding-controls-2026-08-01` beta.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingPrefixMismatchBehavior {
    /// Drop the first stale block and every later one, report each in the
    /// response's `input_transformations`, and keep serving the turn.
    #[default]
    DropBlock,
    /// Fail the request with a 400 that names the first changed message.
    /// Use in CI or evals so a history edit fails the run.
    Error,
    /// Send neither the field nor the beta header (the API's unset default:
    /// a stale block might or might not return a 400).
    Off,
}

impl ThinkingPrefixMismatchBehavior {
    /// The wire value, or `None` when nothing should be sent.
    pub const fn wire_value(self) -> Option<&'static str> {
        match self {
            Self::DropBlock => Some("drop_block"),
            Self::Error => Some("error"),
            Self::Off => None,
        }
    }
}
