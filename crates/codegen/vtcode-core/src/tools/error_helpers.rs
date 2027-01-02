//! Shared error helpers to reduce repetitive .with_context() patterns

use anyhow::{Context, Result};
use std::fmt::Display;
use std::path::Path;

// ---------------------------------------------------------------------------
// Shared guidance constants — single source of truth for tool-facing messages
// ---------------------------------------------------------------------------

/// Standard hint when the model sends a patch payload to the wrong tool.
pub(crate) const PATCH_PARAMETER_HINT: &str = "(use 'input' or 'patch' parameter)";

/// Canonical guidance for routing large edits away from edit_file.
pub(crate) const USE_PATCH_FOR_LARGE_EDITS: &str = "For larger edits, use apply_patch instead.";

/// Canonical guidance for routing large-file edits away from edit_file.
pub(crate) const USE_PATCH_OR_WRITE_FOR_LARGE_FILES: &str =
    "For large files, use apply_patch or a dedicated write operation.";

/// Wrap a file operation result with standardized path context.
/// Works with any `Result<T, E>` where `E` implements `std::error::Error`.
pub(crate) fn with_file_context<T, E>(
    result: std::result::Result<T, E>,
    operation: impl Display,
    path: &Path,
) -> Result<T>
where
    E: std::error::Error + Send + Sync + 'static,
{
    result.with_context(|| format!("Failed to {operation} '{}'", path.display()))
}

/// Deserialize JSON tool arguments into a typed struct with a consistent error message.
///
/// Replaces the repeated pattern of `serde_json::from_value(args).context("Error: Invalid 'X' arguments...")`
/// scattered across tool implementations.
pub(crate) fn deserialize_tool_args<T: serde::de::DeserializeOwned>(
    args: &serde_json::Value,
    tool_name: &str,
) -> Result<T> {
    serde_json::from_value(args.clone()).map_err(|e| anyhow::anyhow!("Error: Invalid '{tool_name}' arguments: {e}"))
}
