//! MCP tool-name parsing utilities.
//!
//! Re-exports from vtcode-commons for backward compatibility.

pub use vtcode_commons::mcp_tool_names::*;
#[allow(deprecated, reason = "kept as public API for downstream users")]
pub use vtcode_commons::tool_types::canonical_tool_name;
