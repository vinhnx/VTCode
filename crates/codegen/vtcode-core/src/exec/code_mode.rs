//! Code Mode pilot: progressive tool discovery for agent-written snippets.
//!
//! Cloudflare/Anthropic Code Mode lets the model write code against a typed
//! tool API instead of emitting one tool call per model round trip. The model
//! pulls tool definitions on demand (`search`/`describe`) rather than loading
//! the full catalog into context, and intermediate data stays in the sandbox.
//!
//! This module provides the discovery model used by generated SDKs:
//! - [`ToolDescriptor`]: a typed, JSON-schema-carrying tool summary.
//! - [`search_tools`]: keyword search over MCP + curated built-in tools.
//! - [`describe_tool`]: full definition lookup for a single tool (fail-closed).
//! - [`is_code_mode_enabled`]: opt-in experimental flag gate.
//! - [`CodeAuditRecord`]: replayable record of generated code + inner calls.
//!
//! The pilot is experimental and off by default. Direct tool calls remain the
//! default path; Code Mode only activates behind the flag.

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::exec::code_executor::{BuiltinToolExecutor, BuiltinToolInfo};
use crate::mcp::{McpToolExecutor, McpToolInfo};

/// Environment variable gating the Code Mode pilot.
///
/// Canonical value lives in
/// `vtcode_config::constants::env_vars::VTCODE_EXPERIMENTAL_CODE_MODE`;
/// this alias keeps call sites terse. Do not introduce a second literal.
pub const CODE_MODE_ENV_VAR: &str = "VTCODE_EXPERIMENTAL_CODE_MODE";

/// Returns `true` when the Code Mode pilot is explicitly enabled.
///
/// Opt-in only: unset, empty, `"0"`, `"false"`, `"no"`, and `"off"`
/// (case-insensitive) all mean disabled.
pub fn is_code_mode_enabled() -> bool {
    env_flag_enabled()
}

/// Reads the process environment directly. Prefer the registry-cached
/// [`crate::tools::registry::ToolRegistry::is_code_mode_enabled`] at runtime;
/// this helper exists for startup resolution and tests.
pub fn env_flag_enabled() -> bool {
    parse_code_mode_flag(std::env::var(CODE_MODE_ENV_VAR).ok().as_deref())
}

/// Pure parser behind [`is_code_mode_enabled`] (kept side-effect free so
/// tests never mutate process-global environment).
pub fn parse_code_mode_flag(raw: Option<&str>) -> bool {
    match raw {
        None => false,
        Some(v) => {
            let v = v.trim().to_ascii_lowercase();
            !(v.is_empty() || v == "0" || v == "false" || v == "no" || v == "off")
        }
    }
}

/// Typed descriptor for one tool callable from generated code.
///
/// Carries the JSON input schema so SDK wrappers can be emitted with typed
/// signatures instead of untyped `**kwargs`, plus the provider for routing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDescriptor {
    /// Canonical tool name (MCP `provider::tool` or built-in name).
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Provider (`"builtin"` for curated built-in tools).
    pub provider: String,
    /// JSON Schema for the tool's arguments.
    pub input_schema: Value,
}

impl From<&McpToolInfo> for ToolDescriptor {
    fn from(info: &McpToolInfo) -> Self {
        Self {
            name: info.name.clone(),
            description: info.description.clone(),
            provider: info.provider.clone(),
            input_schema: info.input_schema.clone(),
        }
    }
}

impl From<&BuiltinToolInfo> for ToolDescriptor {
    fn from(info: &BuiltinToolInfo) -> Self {
        Self {
            name: info.name.clone(),
            description: info.description.clone(),
            provider: "builtin".to_string(),
            input_schema: json!({"type": "object"}),
        }
    }
}

/// Collect descriptors for every tool visible to Code Mode snippets.
pub async fn collect_descriptors(
    mcp_client: &Arc<dyn McpToolExecutor>,
    builtin_executor: Option<&Arc<dyn BuiltinToolExecutor>>,
) -> Result<Vec<ToolDescriptor>> {
    let mut descriptors: Vec<ToolDescriptor> = Vec::new();
    if let Some(builtin) = builtin_executor {
        if let Ok(tools) = builtin.list_builtin_tools() {
            descriptors.extend(tools.iter().map(ToolDescriptor::from));
        }
    }
    let mcp_tools = mcp_client
        .list_mcp_tools()
        .await
        .context("failed to list MCP tools for code mode discovery")?;
    descriptors.extend(mcp_tools.iter().map(ToolDescriptor::from));
    Ok(descriptors)
}

/// Build descriptors from an already-fetched MCP tool list.
///
/// The SDK generators call this: they already hold the `Vec<McpToolInfo>`
/// from `list_mcp_tools`, so re-querying through the async collector would
/// double the round trip. Pure and allocation-free beyond the output vec.
#[must_use]
pub fn descriptors_from_mcp_tools(tools: &[McpToolInfo]) -> Vec<ToolDescriptor> {
    tools.iter().map(ToolDescriptor::from).collect()
}

/// Keyword search over tool names, descriptions, and providers.
///
/// Returns lightweight matches (name + description + provider) without the
/// full input schemas, so the model can discover tools without loading the
/// whole catalog into context. Mirrors `codemode.search()`.
pub async fn search_tools(
    mcp_client: &Arc<dyn McpToolExecutor>,
    builtin_executor: Option<&Arc<dyn BuiltinToolExecutor>>,
    query: &str,
    limit: usize,
) -> Result<Vec<Value>> {
    let query = query.to_lowercase();
    let keywords: Vec<&str> = query.split_whitespace().collect();
    let mut matches: Vec<(u32, Value)> = Vec::new();

    for descriptor in collect_descriptors(mcp_client, builtin_executor).await? {
        let haystack = format!(
            "{} {} {}",
            descriptor.name, descriptor.description, descriptor.provider
        )
        .to_lowercase();
        let score: u32 = keywords
            .iter()
            .map(|kw| haystack.matches(kw).count() as u32)
            .sum();
        if !keywords.is_empty() && score == 0 {
            continue;
        }
        matches.push((
            score,
            json!({
                "name": descriptor.name,
                "description": descriptor.description,
                "provider": descriptor.provider,
            }),
        ));
    }

    matches.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let limit = if limit == 0 { 10 } else { limit.min(50) };
    Ok(matches.into_iter().take(limit).map(|(_, v)| v).collect())
}

/// Full typed definition for one tool (fail-closed on unknown names).
///
/// Mirrors `codemode.describe()`: the model calls this after `search` to pull
/// the exact input schema before emitting a call.
pub async fn describe_tool(
    mcp_client: &Arc<dyn McpToolExecutor>,
    builtin_executor: Option<&Arc<dyn BuiltinToolExecutor>>,
    tool_name: &str,
) -> Result<Value> {
    for descriptor in collect_descriptors(mcp_client, builtin_executor).await? {
        if descriptor.name == tool_name {
            return Ok(json!({
                "name": descriptor.name,
                "description": descriptor.description,
                "provider": descriptor.provider,
                "input_schema": descriptor.input_schema,
            }));
        }
    }
    anyhow::bail!("unknown tool '{tool_name}': not exposed to code snippets");
}

/// Render a typed Python wrapper for one descriptor.
///
/// Emits an explicit keyword signature derived from the `properties` of an
/// object input schema, falling back to `**kwargs` when the schema carries
/// no properties.
pub fn render_python_wrapper(descriptor: &ToolDescriptor) -> String {
    let fn_name = sanitize_code_ident(&descriptor.name);
    let params = python_params(&descriptor.input_schema);
    let kwargs_expr = if params == "**kwargs" {
        "kwargs".to_string()
    } else {
        params
            .split(',')
            .map(|p| {
                let ident = p.split(':').next().unwrap_or(p).trim();
                format!("{ident}={ident}")
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "\ndef {fn_name}({params}):\n    \"\"\"{description} (provider: {provider})\"\"\"\n    return mcp._call_tool('{name}', {{{kwargs_expr}}})\n",
        description = escape_docstring(&descriptor.description),
        provider = descriptor.provider,
        name = descriptor.name,
    )
}

/// Render a typed JavaScript wrapper for one descriptor.
pub fn render_javascript_wrapper(descriptor: &ToolDescriptor) -> String {
    let fn_name = sanitize_code_ident(&descriptor.name);
    format!(
        "\nasync function {fn_name}(args) {{\n  // {description} (provider: {provider})\n  return await mcp.callTool('{name}', args || {{}});\n}}\n",
        description = descriptor.description.replace('\n', " "),
        provider = descriptor.provider,
        name = descriptor.name,
    )
}

/// Replayable audit record for one code snippet execution.
///
/// Captures the generated code plus every inner tool call (name, args,
/// success, duration) so runs can be replayed and attributed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeAuditRecord {
    /// Language of the snippet (`python3` / `javascript`).
    pub language: String,
    /// The exact generated code that ran.
    pub code: String,
    /// Inner tool calls in dispatch order.
    pub inner_calls: Vec<CodeInnerCall>,
    /// Total wall-clock time in milliseconds.
    pub duration_ms: u128,
}

/// One inner tool call made from a running snippet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeInnerCall {
    /// Tool name as requested by the snippet.
    pub tool_name: String,
    /// Arguments passed to the tool.
    pub args: Value,
    /// Whether the call succeeded.
    pub success: bool,
    /// Dispatch duration in milliseconds.
    pub duration_ms: u128,
}

impl CodeAuditRecord {
    /// Serialize the record as pretty JSON for audit logs.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).context("failed to serialize code audit record")
    }
}

/// Sanitize a tool name into a valid Python/JS identifier.
pub fn sanitize_code_ident(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' })
        .collect()
}

/// Inner-call names that a code snippet must never invoke directly.
///
/// Rationale: a snippet's inner calls run under the outer `execute_code`
/// approval — the user approves the plan, not each step. Tools that would
/// let the snippet escape that framing (nested snippet execution, session
/// lifecycle control, raw PTY/subprocess spawning outside the audited IPC
/// channel) are denied fail-closed. Direct agent use of these tools is
/// unaffected; only the in-snippet path is gated.
pub const DENIED_INNER_CALLS: &[&str] = &[
    // Nested Code Mode: a snippet must not launch another snippet (no
    // recursive plan execution outside the outer approval + audit record).
    "execute_code",
    "exec_command",
    // Session / subprocess lifecycle outside the audited IPC channel.
    "spawn_agent",
    "spawn_background_subprocess",
    "close_agent",
    "send_input",
    "wait_agent",
];

/// Fail closed when a snippet requests a denied inner call.
///
/// Matching is case-insensitive and also matches namespaced variants
/// (`mcp::<provider>::execute_code`, `code.search::execute_code`) so a
/// provider prefix cannot smuggle a denied tool past the gate.
pub fn ensure_inner_call_allowed(tool_name: &str) -> Result<()> {
    let normalized = tool_name.trim().to_lowercase();
    let short = normalized.rsplit("::").next().unwrap_or(&normalized);
    if DENIED_INNER_CALLS.contains(&short) {
        return Err(anyhow!(
            "inner call to '{tool_name}' is denied inside Code Mode snippets: nested code execution and session-lifecycle tools cannot run under the outer plan approval"
        ));
    }
    Ok(())
}

fn escape_docstring(description: &str) -> String {
    description.replace('\"', "'").replace('\n', " ")
}

fn python_params(input_schema: &Value) -> String {
    let Some(properties) = input_schema.get("properties").and_then(Value::as_object) else {
        return "**kwargs".to_string();
    };
    let required: Vec<&str> = input_schema
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // Required parameters first (Python forbids non-default args after
    // default args), then optional ones; each group sorted for stability.
    let mut required_params: Vec<String> = Vec::new();
    let mut optional_params: Vec<String> = Vec::new();
    for key in properties.keys() {
        let ident = sanitize_code_ident(key);
        if required.iter().any(|r| *r == key) {
            required_params.push(ident);
        } else {
            optional_params.push(format!("{ident}=None"));
        }
    }
    required_params.sort();
    optional_params.sort();
    let mut params = required_params;
    params.extend(optional_params);
    if params.is_empty() {
        "**kwargs".to_string()
    } else {
        params.join(", ")
    }
}

#[cfg(test)]
mod tests;
