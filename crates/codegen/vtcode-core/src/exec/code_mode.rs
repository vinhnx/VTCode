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
use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;
use vtcode_commons::{VtCodePaths, sanitizer};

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
    /// Origin flag: true only for curated builtins. Summary capping keys
    /// off origin, never the provider string — an MCP server literally
    /// named `builtin` must still get the untrusted-text cap.
    pub builtin: bool,
}

impl From<&McpToolInfo> for ToolDescriptor {
    fn from(info: &McpToolInfo) -> Self {
        Self {
            name: info.name.clone(),
            description: info.description.clone(),
            provider: info.provider.clone(),
            input_schema: info.input_schema.clone(),
            builtin: false,
        }
    }
}

impl From<&BuiltinToolInfo> for ToolDescriptor {
    fn from(info: &BuiltinToolInfo) -> Self {
        Self {
            name: info.name.clone(),
            description: info.description.clone(),
            provider: "builtin".to_string(),
            input_schema: info.input_schema.clone(),
            builtin: true,
        }
    }
}

/// Model-visible one-line summary for a descriptor: MCP server text gets the
/// same 512-char catalog cap (it is untrusted and resent per turn), builtins
/// get the progressive sentence cap. Search/describe must never leak the raw
/// server description that catalog compaction already bounds. Capping keys
/// off descriptor origin (`builtin`), never the provider string — a server
/// named `builtin` still gets the untrusted cap — and raw server text goes
/// through the unframed trim so a forged policy-fence tag cannot echo past
/// the cap.
fn summary_description(descriptor: &ToolDescriptor) -> String {
    if descriptor.builtin {
        crate::tools::handlers::compact::compact_tool_description(
            &descriptor.description,
            crate::config::ToolDocumentationMode::Progressive,
            None,
        )
    } else {
        crate::tools::handlers::compact::compact_unframed_description(
            &descriptor.description,
            crate::tools::handlers::compact::MCP_TOOL_DESCRIPTION_MAX_LEN,
        )
    }
}

/// Names of curated builtin tools visible to snippets.
///
/// Inner dispatch prefers builtins over same-named MCP tools, so an MCP
/// descriptor colliding with one of these names is unreachable: discovery
/// and SDK generation must not advertise it (search would show a tool
/// `describe` and execution would silently route elsewhere).
pub(crate) fn builtin_name_set(
    builtin_executor: Option<&Arc<dyn BuiltinToolExecutor>>,
) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    if let Some(builtin) = builtin_executor
        && let Ok(tools) = builtin.list_builtin_tools()
    {
        names.extend(tools.into_iter().map(|tool| tool.name));
    }
    names
}

/// Prepare host `output_fields` handling for one in-snippet MCP call:
/// returns the args to forward (field stripped unless the server tool
/// declares its own `output_fields`) and the validated projection paths
/// to apply to the raw inner result. Invalid shapes error like a direct
/// call's preflight rejection. Ownership is judged against the server
/// tool's advertised schema (listing is provider-cached).
pub(crate) async fn prepare_inner_mcp_call(
    mcp_client: &Arc<dyn McpToolExecutor>,
    tool_name: &str,
    args: &Value,
) -> Result<(Value, Vec<String>)> {
    let fields = crate::tools::output_limits::output_fields(args)?;
    // Presence, not non-emptiness, decides stripping (mirroring the direct
    // path): an empty or null `output_fields` is still host metadata a
    // strict server schema may reject when forwarded verbatim.
    if args.get(vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD).is_none() {
        return Ok((args.clone(), Vec::new()));
    }
    let handler_owns_fields = mcp_client.list_mcp_tools().await.ok().is_some_and(|tools| {
        tools.iter().filter(|tool| tool.name == tool_name).any(|tool| {
            crate::tools::output_limits::handler_accepts_field(
                Some(&tool.input_schema),
                vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD,
            )
        })
    });
    if handler_owns_fields {
        Ok((args.clone(), Vec::new()))
    } else {
        Ok((crate::tools::output_limits::args_without_named_output_metadata(args, false, true), fields))
    }
}

/// Execute one in-snippet MCP call with host `output_fields` handling:
/// validate and strip the field before forwarding (unless the server
/// tool declares its own), then project the raw inner result. Invalid
/// field shapes fail the call like a direct preflight rejection.
pub(crate) async fn execute_inner_mcp_call(
    mcp_client: &Arc<dyn McpToolExecutor>,
    tool_name: &str,
    args: &Value,
) -> Result<Value> {
    let (forward_args, fields) = prepare_inner_mcp_call(mcp_client, tool_name, args).await?;
    let result = mcp_client.execute_mcp_tool(tool_name, &forward_args).await?;
    Ok(crate::tools::output_limits::project_output_fields(result, &fields))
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
    let shadowed = builtin_name_set(builtin_executor);
    let mcp_tools = mcp_client
        .list_mcp_tools()
        .await
        .context("failed to list MCP tools for code mode discovery")?;
    descriptors.extend(
        mcp_tools
            .iter()
            .map(ToolDescriptor::from)
            .filter(|descriptor| !shadowed.contains(&descriptor.name)),
    );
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
///
/// Ranking reuses the session catalog's BM25 engine
/// (`ToolEmbeddingIndex`) — the same ranker behind `search_tools` — instead
/// of a private substring scorer, so all three discovery surfaces rank a
/// query consistently. An empty query lists descriptors in collection order.
pub async fn search_tools(
    mcp_client: &Arc<dyn McpToolExecutor>,
    builtin_executor: Option<&Arc<dyn BuiltinToolExecutor>>,
    query: &str,
    limit: usize,
) -> Result<Vec<Value>> {
    use crate::llm::provider::ToolDefinition;
    use crate::tools::registry::{ToolEmbeddingIndex, ToolSearchEngine};

    let descriptors = collect_descriptors(mcp_client, builtin_executor).await?;
    let limit = if limit == 0 { 10 } else { limit.min(50) };
    let summaries: Vec<String> = descriptors.iter().map(summary_description).collect();

    let summary_json = |index: usize| {
        json!({
            "name": descriptors[index].name,
            "description": summaries[index],
            "provider": descriptors[index].provider,
        })
    };

    if query.split_whitespace().next().is_none() {
        return Ok((0..descriptors.len().min(limit)).map(summary_json).collect());
    }

    // Index the bounded summaries (what the model will read), folding the
    // provider in as the namespace so a server-name query boosts its tools,
    // exactly like the session-catalog index.
    let definitions: Vec<ToolDefinition> = descriptors
        .iter()
        .enumerate()
        .map(|(index, descriptor)| {
            let mut definition =
                ToolDefinition::function(descriptor.name.clone(), summaries[index].clone(), json!({"type": "object"}));
            definition.namespace = Some(crate::llm::provider::ToolNamespace {
                name: descriptor.provider.clone(),
                description: String::new(),
            });
            definition
        })
        .collect();
    // Route matches by build position (`result.index`), never by name: a
    // builtin and an MCP tool can share a name, and name-keyed routing
    // would attach the wrong provider/description to a hit.
    let engine = ToolEmbeddingIndex::build(&definitions, 0);
    Ok(engine
        .search(query, limit)
        .into_iter()
        .filter_map(|result| descriptors.get(result.index).map(|_| summary_json(result.index)))
        .collect())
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
                "description": summary_description(&descriptor),
                "provider": descriptor.provider,
                "input_schema": descriptor.input_schema,
            }));
        }
    }
    anyhow::bail!("unknown tool '{tool_name}': not exposed to code snippets");
}

/// IPC tool name behind the generated SDKs' `search()` method.
pub const SEARCH_TOOL_NAME: &str = "codemode.search";
/// IPC tool name behind the generated SDKs' `describe()` method.
pub const DESCRIBE_TOOL_NAME: &str = "codemode.describe";

/// Serve a snippet's discovery call (`search` / `describe`) locally.
///
/// Returns `None` for any other tool name, so the caller routes it to the
/// built-in executor or the MCP client as usual.
pub async fn dispatch_discovery_call(
    tool_name: &str,
    args: &Value,
    mcp_client: &Arc<dyn McpToolExecutor>,
    builtin_executor: Option<&Arc<dyn BuiltinToolExecutor>>,
) -> Option<Result<Value>> {
    match tool_name {
        SEARCH_TOOL_NAME => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or_default();
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .and_then(|limit| usize::try_from(limit).ok())
                .unwrap_or(0);
            Some(search_tools(mcp_client, builtin_executor, query, limit).await.map(Value::Array))
        }
        DESCRIBE_TOOL_NAME => Some(match args.get("name").and_then(Value::as_str) {
            Some(name) => describe_tool(mcp_client, builtin_executor, name).await,
            None => Err(anyhow!("{DESCRIBE_TOOL_NAME} requires a string 'name' argument")),
        }),
        _ => None,
    }
}

/// Render a typed Python wrapper for one descriptor.
///
/// Emits an explicit keyword signature derived from the `properties` of an
/// object input schema, falling back to `**kwargs` when the schema carries
/// no properties.
pub fn render_python_wrapper(descriptor: &ToolDescriptor) -> String {
    let fn_name = python_identifier(&descriptor.name);
    let docstring = format!(
        "{} (provider: {})",
        escape_docstring(&descriptor.description),
        escape_docstring(&descriptor.provider)
    );
    let name = python_string_literal(&descriptor.name);
    let params = python_params(&descriptor.input_schema);
    if params.is_empty() {
        return format!(
            "\ndef {fn_name}(**kwargs):\n    \"\"\"{docstring}\"\"\"\n    return mcp._call_tool({name}, kwargs)\n"
        );
    }

    // Required parameters first (Python forbids non-default args after
    // default args); unset optional parameters are omitted from the call
    // instead of being sent as `null`. Arguments are keyed by the schema's
    // original property names, not the sanitized Python identifiers.
    let mut signature_params: Vec<String> = params
        .iter()
        .map(|param| {
            if param.required {
                param.ident.clone()
            } else {
                format!("{}=None", param.ident)
            }
        })
        .collect();
    // Host-owned `output_fields` is not in raw server/registration
    // schemas, so typed wrappers would reject it as an unexpected
    // argument (JS args-object wrappers pass it through). Append it as an
    // optional synthetic parameter — omitted from the call when unset —
    // unless the schema already declares the field (handler-owned) or a
    // sanitized parameter collides with the name.
    let synthetic_output_fields = !params
        .iter()
        .any(|param| param.ident == vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD);
    if synthetic_output_fields {
        signature_params.push(format!("{}=None", vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD));
    }
    let signature = signature_params.join(", ");
    let required_entries = params
        .iter()
        .filter(|param| param.required)
        .map(|param| format!("{}: {}", python_string_literal(&param.key), param.ident))
        .collect::<Vec<_>>()
        .join(", ");
    let mut body = format!("    {PYTHON_ARGS_VAR} = {{{required_entries}}}\n");
    for param in params.iter().filter(|param| !param.required) {
        body.push_str(&format!(
            "    if {ident} is not None:\n        {PYTHON_ARGS_VAR}[{key}] = {ident}\n",
            ident = param.ident,
            key = python_string_literal(&param.key),
        ));
    }
    if synthetic_output_fields {
        body.push_str(&format!(
            "    if {field} is not None:\n        {PYTHON_ARGS_VAR}[{key}] = {field}\n",
            field = vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD,
            key = python_string_literal(vtcode_utility_tool_specs::OUTPUT_FIELDS_FIELD),
        ));
    }
    format!(
        "\ndef {fn_name}({signature}):\n    \"\"\"{docstring}\"\"\"\n{body}    return mcp._call_tool({name}, {PYTHON_ARGS_VAR})\n"
    )
}

/// Render a typed JavaScript wrapper for one descriptor.
pub fn render_javascript_wrapper(descriptor: &ToolDescriptor) -> String {
    let fn_name = sanitize_code_ident(&descriptor.name);
    format!(
        "\nasync function {fn_name}(args) {{\n  // {description} (provider: {provider})\n  return await mcp.callTool({name}, args || {{}});\n}}\n",
        description = javascript_line_comment_text(&descriptor.description),
        provider = javascript_line_comment_text(&descriptor.provider),
        name = javascript_string_literal(&descriptor.name),
    )
}

/// JavaScript line terminators end a `//` comment, so any of them in tool
/// metadata would turn the rest of the text into code.
fn javascript_line_comment_text(text: &str) -> String {
    text.replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ")
}

/// Render `value` as a single-quoted JavaScript string literal.
fn javascript_string_literal(value: &str) -> String {
    let mut literal = String::with_capacity(value.len() + 2);
    literal.push('\'');
    for c in value.chars() {
        match c {
            '\\' => literal.push_str("\\\\"),
            '\'' => literal.push_str("\\'"),
            '\n' => literal.push_str("\\n"),
            '\r' => literal.push_str("\\r"),
            '\u{2028}' => literal.push_str("\\u2028"),
            '\u{2029}' => literal.push_str("\\u2029"),
            c if c.is_control() => literal.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => literal.push(c),
        }
    }
    literal.push('\'');
    literal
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

/// Append a redacted audit record using the shared private-file policy.
pub(crate) fn write_audit_record(path: &Path, record: &CodeAuditRecord) -> Result<()> {
    let mut redacted = record.clone();
    redacted.code = sanitizer::redact_secrets(redacted.code);
    for call in &mut redacted.inner_calls {
        call.tool_name = sanitizer::redact_secrets(std::mem::take(&mut call.tool_name));
        sanitizer::redact_json_value(&mut call.args);
    }
    let json = serde_json::to_string(&redacted).context("failed to serialize redacted code audit record")?;
    let mut file = VtCodePaths::open_private_append_file(path).context("failed to open private code audit log")?;
    writeln!(file, "{json}").context("failed to write code audit record")?;
    file.flush().context("failed to flush code audit record")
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
];

/// Fail closed when a snippet requests a denied inner call.
///
/// Matching is case-insensitive and also matches namespaced variants
/// (`mcp::<provider>::execute_code`, `code.search::execute_code`) so a
/// provider prefix cannot smuggle a denied tool past the gate.
pub fn ensure_inner_call_allowed(tool_name: &str) -> Result<()> {
    let normalized = tool_name.trim().to_lowercase();
    let short = normalized.rsplit("::").next().unwrap_or(&normalized);
    // Session and subprocess lifecycle tools run outside the audited IPC
    // channel; the subagent tool-name table covers the canonical `agent`
    // tool and every legacy alias, so a new alias cannot reopen the gate.
    if DENIED_INNER_CALLS.contains(&short) || crate::subagents::is_subagent_tool(short) {
        return Err(anyhow!(
            "inner call to '{tool_name}' is denied inside Code Mode snippets: nested code execution and session-lifecycle tools cannot run under the outer plan approval"
        ));
    }
    Ok(())
}

/// Local name for the argument dict inside generated Python wrappers; the
/// dunder-style prefix keeps it clear of sanitized schema property names.
const PYTHON_ARGS_VAR: &str = "__vtcode_args";

/// Python hard keywords, which cannot be used as identifiers.
const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
    "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal",
    "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

/// One schema property rendered as a Python parameter.
struct PythonParam {
    /// Valid, unique Python identifier used in the signature.
    ident: String,
    /// Original schema property name sent to the tool.
    key: String,
    required: bool,
}

/// Sanitize `name` into a valid Python identifier: separators become `_`,
/// a leading digit (or an empty name) gets a `_` prefix, and keywords get a
/// `_` suffix.
fn python_identifier(name: &str) -> String {
    let mut ident = sanitize_code_ident(name);
    if ident.is_empty() || ident.starts_with(|c: char| c.is_ascii_digit()) {
        ident.insert(0, '_');
    }
    if PYTHON_KEYWORDS.contains(&ident.as_str()) {
        ident.push('_');
    }
    ident
}

/// Render `value` as a single-quoted Python string literal.
fn python_string_literal(value: &str) -> String {
    let mut literal = String::with_capacity(value.len() + 2);
    literal.push('\'');
    for c in value.chars() {
        match c {
            '\\' => literal.push_str("\\\\"),
            '\'' => literal.push_str("\\'"),
            '\n' => literal.push_str("\\n"),
            '\r' => literal.push_str("\\r"),
            c if c.is_control() => literal.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => literal.push(c),
        }
    }
    literal.push('\'');
    literal
}

/// Make arbitrary text safe inside a `"""` docstring: backslashes would
/// otherwise form escapes (`\U` is a syntax error), and quotes or line
/// breaks could end the docstring early.
fn escape_docstring(description: &str) -> String {
    description.replace('\\', "\\\\").replace('\"', "'").replace(['\n', '\r'], " ")
}

/// Parameters for an object input schema: required first, then optional,
/// each group sorted by identifier for stable output. Empty when the schema
/// has no properties (the wrapper then takes `**kwargs`).
fn python_params(input_schema: &Value) -> Vec<PythonParam> {
    let Some(properties) = input_schema.get("properties").and_then(Value::as_object) else {
        return Vec::new();
    };
    let required: Vec<&str> = input_schema
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut params: Vec<PythonParam> = properties
        .keys()
        .map(|key| PythonParam {
            ident: python_identifier(key),
            key: key.clone(),
            required: required.contains(&key.as_str()),
        })
        .collect();
    params.sort_by(|a, b| b.required.cmp(&a.required).then_with(|| a.ident.cmp(&b.ident)));
    // Distinct properties can sanitize to the same identifier (`a-b`, `a_b`);
    // duplicate parameter names are a Python syntax error. A parameter must
    // also never shadow the wrapper's own `mcp` global or argument dict.
    let mut used: std::collections::HashSet<String> = ["mcp", PYTHON_ARGS_VAR].into_iter().map(str::to_owned).collect();
    for param in &mut params {
        let base = param.ident.clone();
        let mut suffix = 1_usize;
        while !used.insert(param.ident.clone()) {
            suffix += 1;
            param.ident = format!("{base}_{suffix}");
        }
    }
    params
}

#[cfg(test)]
mod tests;
