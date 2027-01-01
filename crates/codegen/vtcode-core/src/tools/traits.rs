//! Core traits for the composable tool system

use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;

use crate::tool_policy::ToolPolicy;

/// Core trait for all agent tools.
///
/// Dispatch note: tools live behind `Arc<dyn Tool>` in the registry, caches,
/// and CGP facades because the tool set is heterogeneous and resolved at
/// runtime — dynamic dispatch is required there. Where the concrete tool type
/// is known at the call site (e.g. inside a tool's own module), call it
/// directly so the compiler can use static dispatch instead of a vtable
/// lookup. Do not add further `Box<dyn Tool>`/`Arc<dyn Tool>` layers around an
/// already-boxed tool.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Execute the tool with given arguments
    async fn execute(&self, args: Value) -> Result<Value>;

    /// Get the tool's name
    fn name(&self) -> &str;

    /// Get the tool's description
    fn description(&self) -> &str;

    /// Validate arguments before execution
    fn validate_args(&self, _args: &Value) -> Result<()> {
        // Default implementation - tools can override for specific validation
        Ok(())
    }

    /// Optional JSON schema for the tool's parameters, if available.
    fn parameter_schema(&self) -> Option<Value> {
        None
    }

    /// Default execution policy for this tool.
    fn default_permission(&self) -> ToolPolicy {
        ToolPolicy::Prompt
    }

    /// Whether this tool mutates state (files, environment, etc).
    ///
    /// Mutating tools require more careful policy evaluation and typically
    /// cannot be run in parallel with other tools that touch the same resources.
    ///
    /// Default: true (conservative — assume mutation unless overridden).
    ///
    /// Per the Rust Patterns guide (Ch 7 — "accept the weakest bound your API
    /// needs"), read-only tools SHOULD override this to return `false`. The
    /// conservative default exists because accidentally treating a mutating tool
    /// as read-only is worse than the reverse.
    fn is_mutating(&self) -> bool {
        true
    }
}
