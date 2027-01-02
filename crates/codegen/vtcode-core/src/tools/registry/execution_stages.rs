//! Extracted pipeline stages from `execute_tool_ref_internal`.
//!
//! Name resolution, argument preparation, and routing. `execution_facade`
//! orchestrates these stages; planning-workflow enforcement lives there and in
//! `execution_kernel`, on the already-classified intent.

use anyhow::Result;
use serde_json::Value;
use std::borrow::Cow;
use tracing::warn;

use crate::mcp::McpToolExecutor;
use crate::tools::mcp::legacy_mcp_tool_name;

use crate::tools::{output_limits, tool_intent};

use super::{ToolRegistry, execution_kernel};

/// Normalized handler arguments and independently resolved preview metadata.
pub(super) struct ExecutionArgs<'a> {
    pub(super) handler_args: Cow<'a, Value>,
    pub(super) output_budget: super::spool_processing::OutputBudget,
    pub(super) is_verification_command: bool,
}

/// Resolved tool name information.
pub struct ResolvedToolName {
    /// Canonical tool name (after alias resolution).
    pub canonical: String,
    /// Display name for error messages (includes alias info).
    pub display: String,
    /// Whether the name was resolved from an alias.
    pub is_alias: bool,
}

impl ToolRegistry {
    /// Resolve a requested tool name to its canonical form.
    ///
    /// Handles alias resolution through the inventory's registration lookup.
    /// If the name is not found, it's used as-is (for MCP tools or error handling).
    pub fn resolve_tool_name_with_display(&self, name: &str) -> ResolvedToolName {
        if let Some(registration) = self.inventory.registration_for(name) {
            let canonical = registration.name().to_string();
            let display = if canonical == name {
                canonical.clone()
            } else {
                format!("{name} (alias for {canonical})")
            };
            ResolvedToolName {
                canonical,
                display,
                is_alias: name != registration.name(),
            }
        } else {
            ResolvedToolName {
                canonical: name.to_string(),
                display: name.to_string(),
                is_alias: false,
            }
        }
    }

    /// Prepare arguments without granting preflight, policy, or safety admission.
    pub(super) fn prepare_execution_args<'a>(&self, tool_name: &str, args: &'a Value) -> Result<ExecutionArgs<'a>> {
        let parameter_schema = self
            .inventory
            .registration_for(tool_name)
            .and_then(|registration| registration.parameter_schema().cloned());
        let normalized_args = execution_kernel::normalize_tool_args(tool_name, args, parameter_schema.as_ref())?;
        // Classify before stripping output metadata: verification calls retain
        // full preview budgets and must remain exempt from result reuse.
        let is_verification_command = self.is_completion_verifier_call(tool_name, normalized_args.as_ref())
            || matches!(
                tool_intent::classify_shell_activity(tool_name, normalized_args.as_ref()),
                tool_intent::ShellActivity::Verification
            );
        let max_output_tokens = output_limits::resolve_max_output_tokens(
            normalized_args.as_ref(),
            self.is_planning_active(),
            is_verification_command,
        )?;
        // Host-owned metadata is stripped per field: a handler that declares
        // its own `output_fields` keeps it and disables host projection for
        // the call; the token cap is judged independently, as before.
        let strip_token_cap = !output_limits::handler_accepts_output_metadata(parameter_schema.as_ref());
        let handler_owns_fields = output_limits::handler_accepts_field(
            parameter_schema.as_ref(),
            vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD,
        );
        let output_budget = super::spool_processing::OutputBudget {
            tokens: max_output_tokens,
            explicit: output_limits::has_explicit_max_output_tokens(normalized_args.as_ref()),
            output_fields: if handler_owns_fields {
                Vec::new()
            } else {
                output_limits::output_fields(normalized_args.as_ref())?
            },
        };
        // Borrowed args stay borrowed when nothing actually needs stripping
        // (handler owns the field, or the model did not send it) — the clone
        // is only paid when a host-owned key is present in the payload.
        let strip_token_cap_present = strip_token_cap
            && normalized_args
                .get(vtcode_utility_tool_specs::MAX_OUTPUT_TOKENS_FIELD)
                .is_some();
        let strip_fields_present =
            !handler_owns_fields && normalized_args.get(vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD).is_some();
        let handler_args = if strip_token_cap_present || strip_fields_present {
            Cow::Owned(output_limits::args_without_named_output_metadata(
                normalized_args.as_ref(),
                strip_token_cap,
                !handler_owns_fields,
            ))
        } else {
            normalized_args
        };
        Ok(ExecutionArgs {
            handler_args,
            output_budget,
            is_verification_command,
        })
    }

    /// Route a tool from its name alone. A canonical MCP name wins over a local
    /// registration with the same name.
    fn resolve_tool_route(&self, tool_name: &str) -> ToolRoute {
        if let Some((provider, tool)) = crate::utils::tool_name_parsing::parse_canonical_mcp_tool_name(tool_name) {
            return ToolRoute::Mcp {
                tool: tool.to_string(),
                provider: Some(provider.to_string()),
            };
        }
        match self.inventory.registration_for(tool_name) {
            Some(_) => ToolRoute::Local,
            None => ToolRoute::Missing { lookup_error: None },
        }
    }

    /// Resolve the route after policy constraints, asking connected MCP servers
    /// about names that are not canonical MCP names. Records and executes nothing.
    pub(super) async fn resolve_execution_route(&self, requested_name: &str, tool_name: &str) -> ToolRoute {
        let route = self.resolve_tool_route(tool_name);
        if matches!(route, ToolRoute::Mcp { .. }) {
            return route;
        }
        let Some(mcp_client) = self.mcp_client.read().clone() else {
            return route;
        };
        let requested = legacy_mcp_tool_name(requested_name).unwrap_or(tool_name);
        let tool = self
            .resolve_mcp_tool_alias(requested)
            .await
            .unwrap_or_else(|| requested.to_string());

        match mcp_client.has_mcp_tool(&tool).await {
            Ok(true) => ToolRoute::Mcp {
                provider: self.find_mcp_provider(&tool).await,
                tool,
            },
            Ok(false) => route,
            Err(err) => {
                warn!("Error checking MCP tool '{tool}': {err}");
                match route {
                    ToolRoute::Missing { .. } => ToolRoute::Missing { lookup_error: Some(err) },
                    ToolRoute::Local | ToolRoute::Mcp { .. } => route,
                }
            }
        }
    }
}

/// Shared full-auto denial message so every enforcement site names the same
/// remediation: the canonical tool name to add to the allow-list.
pub(super) fn full_auto_denial_message(tool_name: &str, display_name: &str) -> String {
    format!(
        "Tool '{display_name}' is not permitted while full-auto permission review is active; add '{tool_name}' to [automation.full_auto] allowed_tools in vtcode.toml to permit it"
    )
}

/// Where a call executes.
#[derive(Debug)]
pub(super) enum ToolRoute {
    /// No local registration or MCP tool has this name. `lookup_error` is set
    /// when MCP discovery failed, so the tool may still exist.
    Missing {
        lookup_error: Option<anyhow::Error>,
    },
    Local,
    /// Remote tool name and, when known, its provider. Always needs a PTY session.
    Mcp {
        tool: String,
        provider: Option<String>,
    },
}

#[cfg(test)]
mod tests;
