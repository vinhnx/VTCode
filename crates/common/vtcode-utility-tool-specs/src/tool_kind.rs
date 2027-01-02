//! Tool semantic taxonomy — the "what does this tool do" dimension.
//!
//! This is complementary to the surface-level `ToolKind` in `vtcode-core`
//! (Function / Mcp / Custom). These variants answer "what category of work
//! does this tool perform", which is useful for:
//! - capability negotiation ("does this session support LSP tools?")
//! - token-budget policy (search tools are cheap, goal tools are expensive)
//! - UI grouping (file tools vs shell tools vs web tools)

#[cfg(test)]
mod tests {}
