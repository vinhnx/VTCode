//! Core LLM types shared across the project

mod persistent_deadline;

pub use persistent_deadline::PersistentDeadline;

use serde::{Deserialize, Serialize, ser::SerializeStruct};
use std::fmt;

use crate::sanitizer::sanitize_provider_diagnostic;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackendKind {
    Gemini,
    OpenAI,
    Anthropic,
    DeepSeek,
    Meta,
    Mistral,
    OpenRouter,
    Ollama,
    LlamaCpp,
    ZAI,
    Moonshot,
    HuggingFace,
    Minimax,
    MiMo,
    Qwen,
    StepFun,
    Xai,
    Nvidia,
    MergeGateway,
    Vercel,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
    pub cached_prompt_tokens: Option<u32>,
    pub cache_creation_tokens: Option<u32>,
    pub cache_read_tokens: Option<u32>,
    /// Per-iteration token usage for Anthropic server-side fallback, advisor,
    /// and compaction passes. Each entry represents one sampling pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<Vec<serde_json::Value>>,
}

/// Usage totals across every provider sampling iteration.
///
/// Anthropic's compaction response reports only the final message iteration in
/// the top-level fields. Keeping this as a named shape avoids making callers
/// reconstruct the billing totals from an untyped JSON array.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageTotals {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
    pub cache_read_tokens: u32,
    pub cache_creation_tokens: u32,
}

impl Usage {
    #[inline]
    pub fn billable_totals(&self) -> UsageTotals {
        let mut totals = UsageTotals::default();
        let mut recognized_iteration = false;
        let mut saw_iteration_cache_read = false;
        let mut saw_iteration_cache_creation = false;

        if let Some(iterations) = &self.iterations {
            for iteration in iterations {
                let Some(object) = iteration.as_object() else {
                    continue;
                };
                let Some(iteration_type) = object.get("type").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                if !matches!(iteration_type, "message" | "fallback_message" | "advisor_message" | "compaction") {
                    continue;
                }

                recognized_iteration = true;
                totals.prompt_tokens = totals.prompt_tokens.saturating_add(json_u32(object.get("input_tokens")));
                totals.completion_tokens =
                    totals.completion_tokens.saturating_add(json_u32(object.get("output_tokens")));

                if let Some(cache_read) = object.get("cache_read_input_tokens").and_then(serde_json::Value::as_u64) {
                    saw_iteration_cache_read = true;
                    totals.cache_read_tokens = totals.cache_read_tokens.saturating_add(saturating_u32(cache_read));
                }
                if let Some(cache_creation) =
                    object.get("cache_creation_input_tokens").and_then(serde_json::Value::as_u64)
                {
                    saw_iteration_cache_creation = true;
                    totals.cache_creation_tokens =
                        totals.cache_creation_tokens.saturating_add(saturating_u32(cache_creation));
                }
            }
        }

        if !recognized_iteration {
            totals.prompt_tokens = self.prompt_tokens;
            totals.completion_tokens = self.completion_tokens;
            totals.cache_read_tokens = self.cache_read_tokens_or_fallback();
            totals.cache_creation_tokens = self.cache_creation_tokens_or_zero();
        } else {
            // Some Anthropic streaming events carry iteration token counts but
            // leave cache metrics only at the top level. Use those fields when
            // no iteration supplied the corresponding metric, without
            // double-counting a metric that was present in an iteration.
            if !saw_iteration_cache_read {
                totals.cache_read_tokens = self.cache_read_tokens_or_fallback();
            }
            if !saw_iteration_cache_creation {
                totals.cache_creation_tokens = self.cache_creation_tokens_or_zero();
            }
        }

        totals.total_tokens = totals.prompt_tokens.saturating_add(totals.completion_tokens);
        totals
    }

    /// Billable output with presence semantics, mirroring the cache counters:
    /// `Some` only when a provider reporting channel establishes that output
    /// was actually reported. `completion_tokens` is a non-Option `u32`, so a
    /// provider that omits output is indistinguishable from a genuine zero
    /// beyond these channels: positive billable totals, an iteration payload
    /// carrying an explicit `output_tokens` key (including zero), or a
    /// positive top-level count when iterations carry no output keys.
    #[inline]
    #[must_use]
    pub fn reported_output_tokens(&self) -> Option<u32> {
        let totals = self.billable_totals();
        if totals.completion_tokens > 0 {
            return Some(totals.completion_tokens);
        }
        // Mirror billable_totals recognition: only an object iteration of a
        // recognized sampling-pass type carrying a numeric output count
        // establishes presence (including an explicit zero).
        let iteration_output_seen = self.iterations.as_ref().is_some_and(|iterations| {
            iterations.iter().any(|iteration| {
                let Some(object) = iteration.as_object() else {
                    return false;
                };
                let Some(kind) = object.get("type").and_then(serde_json::Value::as_str) else {
                    return false;
                };
                matches!(kind, "message" | "fallback_message" | "advisor_message" | "compaction")
                    && object.get("output_tokens").and_then(serde_json::Value::as_u64).is_some()
            })
        });
        if iteration_output_seen {
            return Some(totals.completion_tokens);
        }
        (self.completion_tokens > 0).then_some(self.completion_tokens)
    }

    #[inline]
    fn has_cache_read_metric(&self) -> bool {
        self.cache_read_tokens.is_some() || self.cached_prompt_tokens.is_some()
    }

    /// Whether the provider reported any cache metric on this sample,
    /// including an explicit zero. Presence distinguishes a measurable
    /// cache miss (`Some(0)`) from a provider that does not report cache
    /// metrics at all (`None`), which the zero-collapsing totals cannot.
    #[inline]
    #[must_use]
    pub fn has_any_cache_metrics(&self) -> bool {
        self.has_cache_read_metric() || self.cache_creation_tokens.is_some()
    }

    #[inline]
    pub fn cache_read_tokens_or_fallback(&self) -> u32 {
        self.cache_read_tokens.or(self.cached_prompt_tokens).unwrap_or(0)
    }

    #[inline]
    pub fn cache_creation_tokens_or_zero(&self) -> u32 {
        self.cache_creation_tokens.unwrap_or(0)
    }

    #[inline]
    pub fn cache_hit_rate(&self) -> Option<f64> {
        if !self.has_any_cache_metrics() {
            return None;
        }
        let read = self.cache_read_tokens_or_fallback() as f64;
        let creation = self.cache_creation_tokens_or_zero() as f64;
        let total = read + creation;
        if total > 0.0 {
            Some((read / total) * 100.0)
        } else {
            None
        }
    }

    #[inline]
    pub fn is_cache_hit(&self) -> Option<bool> {
        self.has_any_cache_metrics().then(|| self.cache_read_tokens_or_fallback() > 0)
    }

    #[inline]
    pub fn is_cache_miss(&self) -> Option<bool> {
        self.has_any_cache_metrics()
            .then(|| self.cache_creation_tokens_or_zero() > 0 && self.cache_read_tokens_or_fallback() == 0)
    }

    #[inline]
    pub fn total_cache_tokens(&self) -> u32 {
        let read = self.cache_read_tokens_or_fallback();
        let creation = self.cache_creation_tokens_or_zero();
        read + creation
    }

    #[inline]
    pub fn cache_savings_ratio(&self) -> Option<f64> {
        if !self.has_cache_read_metric() {
            return None;
        }
        let read = self.cache_read_tokens_or_fallback() as f64;
        let prompt = self.prompt_tokens as f64;
        if prompt > 0.0 { Some(read / prompt) } else { None }
    }
}

/// Provider-agnostic balance information for account status display.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BalanceInfo {
    /// Human-readable balance string (e.g. "100.00¥", "$50.00").
    pub display: String,
    /// Whether the account has sufficient balance for API calls.
    pub is_available: bool,
}

/// DeepSeek-specific balance info from GET /user/balance
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeepSeekBalanceResponse {
    is_available: bool,
    balance_infos: Vec<DeepSeekCurrencyBalance>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeepSeekCurrencyBalance {
    currency: String,
    total_balance: String,
    #[serde(default)]
    granted_balance: String,
    #[serde(default)]
    topped_up_balance: String,
}

impl From<DeepSeekBalanceResponse> for BalanceInfo {
    fn from(resp: DeepSeekBalanceResponse) -> Self {
        let display = resp
            .balance_infos
            .first()
            .map(|b| {
                let symbol = match b.currency.as_str() {
                    "CNY" => "¥",
                    "USD" => "$",
                    _ => &b.currency,
                };
                format!("{}{}", b.total_balance, symbol)
            })
            .unwrap_or_else(|| "N/A".to_string());
        BalanceInfo { display, is_available: resp.is_available }
    }
}

#[inline]
fn saturating_u32(value: u64) -> u32 {
    u32::try_from(value.min(u64::from(u32::MAX))).unwrap_or(u32::MAX)
}

#[inline]
fn json_u32(value: Option<&serde_json::Value>) -> u32 {
    value.and_then(serde_json::Value::as_u64).map_or(0, saturating_u32)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FinishReason {
    #[default]
    Stop,
    Length,
    ToolCalls,
    ContentFilter,
    Pause,
    Refusal,
    Error(String),
}

/// Universal tool call that matches OpenAI/Anthropic/Gemini specifications
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Unique identifier for this tool call (e.g., "call_123")
    pub id: String,

    /// The type of tool call: "function", "custom" (GPT-5 freeform), or other
    #[serde(rename = "type")]
    pub call_type: String,

    /// Function call details (for function-type tools)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<FunctionCall>,

    /// Raw text payload (for custom freeform tools in GPT-5)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,

    /// Gemini-specific thought signature for maintaining reasoning context
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

/// Function call within a tool call
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionCall {
    /// Optional namespace for grouped or deferred tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,

    /// The name of the function to call
    pub name: String,

    /// The arguments to pass to the function, as a JSON string
    pub arguments: String,
}

impl FunctionCall {
    /// Parse the arguments the way execution does: strict JSON first, then
    /// the same repairs (embedded or tag-polluted JSON, or missing closing
    /// brackets). A value that was cut off is an error. History keeps the raw
    /// model text, so readers that re-parse it must use this to see the
    /// arguments the call actually ran with.
    pub fn parsed_arguments(&self) -> Result<serde_json::Value, serde_json::Error> {
        parse_tool_arguments(&self.arguments)
    }
}

impl ToolCall {
    /// Create a new function tool call
    pub fn function(id: String, name: String, arguments: String) -> Self {
        Self::function_with_namespace(id, None, name, arguments)
    }

    /// Create a new function tool call with an optional namespace.
    pub fn function_with_namespace(id: String, namespace: Option<String>, name: String, arguments: String) -> Self {
        Self {
            id,
            call_type: "function".to_owned(),
            function: Some(FunctionCall { namespace, name, arguments }),
            text: None,
            thought_signature: None,
        }
    }

    /// Create a new custom tool call with raw text payload (GPT-5 freeform)
    pub fn custom(id: String, name: String, text: String) -> Self {
        Self {
            id,
            call_type: "custom".to_owned(),
            function: Some(FunctionCall { namespace: None, name, arguments: text.clone() }),
            text: Some(text),
            thought_signature: None,
        }
    }

    /// Returns true when this tool call uses GPT-5 custom/freeform semantics.
    pub fn is_custom(&self) -> bool {
        self.call_type == "custom"
    }

    /// Returns the tool name when the call includes function details.
    pub fn tool_name(&self) -> Option<&str> {
        self.function.as_ref().map(|function| function.name.as_str())
    }

    /// Returns the raw payload text exactly as emitted by the model.
    pub fn raw_input(&self) -> Option<&str> {
        self.text
            .as_deref()
            .or_else(|| self.function.as_ref().map(|function| function.arguments.as_str()))
    }

    /// Parse the arguments as JSON Value (for function-type tools)
    pub fn parsed_arguments(&self) -> Result<serde_json::Value, serde_json::Error> {
        if let Some(ref func) = self.function {
            func.parsed_arguments()
        } else {
            // Return an error by trying to parse invalid JSON
            serde_json::from_str("")
        }
    }

    /// Returns the execution payload for this tool call.
    ///
    /// Function tools keep their JSON semantics. Custom tools execute with their
    /// raw text payload wrapped as a JSON string value so freeform inputs can
    /// flow through the existing tool pipeline.
    pub fn execution_arguments(&self) -> Result<serde_json::Value, serde_json::Error> {
        if self.is_custom() {
            return Ok(serde_json::Value::String(self.raw_input().unwrap_or_default().to_string()));
        }

        self.parsed_arguments()
    }

    /// Validate that this tool call is properly formed
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty() {
            return Err("Tool call ID cannot be empty".to_owned());
        }

        match self.call_type.as_str() {
            "function" => {
                if let Some(func) = &self.function {
                    if func.name.is_empty() {
                        return Err("Function name cannot be empty".to_owned());
                    }
                    // Validate that arguments is valid JSON for function tools
                    if let Err(e) = self.parsed_arguments() {
                        return Err(format!("Invalid JSON in function arguments: {e}"));
                    }
                } else {
                    return Err("Function tool call missing function details".to_owned());
                }
            }
            "custom" => {
                // For custom tools, we allow raw text payload without JSON validation
                if let Some(func) = &self.function {
                    if func.name.is_empty() {
                        return Err("Custom tool name cannot be empty".to_owned());
                    }
                } else {
                    return Err("Custom tool call missing function details".to_owned());
                }
            }
            _ => return Err(format!("Unsupported tool call type: {}", self.call_type)),
        }

        Ok(())
    }
}

fn parse_tool_arguments(raw_arguments: &str) -> Result<serde_json::Value, serde_json::Error> {
    let trimmed = raw_arguments.trim();
    match serde_json::from_str(trimmed) {
        Ok(parsed) => Ok(parsed),
        Err(primary_error) => {
            if let Some(candidate) = extract_balanced_json(trimmed)
                && let Ok(parsed) = serde_json::from_str(candidate)
            {
                return Ok(parsed);
            }
            if let Some(candidate) = repair_tag_polluted_json(trimmed)
                && let Ok(parsed) = serde_json::from_str(&candidate)
            {
                return Ok(parsed);
            }
            if let Some(closed) = close_incomplete_json_prefix(trimmed)
                && let Ok(parsed) = serde_json::from_str(&closed.json)
            {
                // Only the closing brackets may be missing. A value that stops
                // midway was cut off, usually by the output limit, and running
                // it would write half a file or a shortened command.
                if closed.cut_in_string {
                    return Err(serde::de::Error::custom(
                        "the arguments were cut off inside a text value, so the call did not run; \
                         send it again with less text, or split it into smaller calls",
                    ));
                }
                return Ok(parsed);
            }
            Err(primary_error)
        }
    }
}

fn extract_balanced_json(input: &str) -> Option<&str> {
    let start = input.find(['{', '['])?;
    let opening = input.as_bytes().get(start).copied()?;
    let closing = match opening {
        b'{' => b'}',
        b'[' => b']',
        _ => return None,
    };

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for (offset, ch) in input.get(start..)?.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_string = false;
            }
            continue;
        }

        match ch {
            '"' => in_string = true,
            _ if ch as u32 == opening as u32 => depth += 1,
            _ if ch as u32 == closing as u32 => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let end = start + offset + ch.len_utf8();
                    return input.get(start..end);
                }
            }
            _ => {}
        }
    }

    None
}

fn repair_tag_polluted_json(input: &str) -> Option<String> {
    let start = input.find(['{', '['])?;
    let candidate = input.get(start..)?;
    let boundary = find_provider_markup_boundary(candidate)?;
    if boundary == 0 || !is_closing_markup(candidate.get(boundary..)?) {
        return None;
    }

    // The markup replaced the closing quote, so the value before it is whole,
    // unless it stops inside an escape.
    close_incomplete_json_prefix(candidate.get(..boundary)?.trim_end())
        .filter(|closed| !closed.cut_in_escape)
        .map(|closed| closed.json)
}

fn find_provider_markup_boundary(input: &str) -> Option<usize> {
    const PROVIDER_MARKERS: &[&str] = &[
        "<</",
        "</parameter>",
        "</invoke>",
        "</minimax:tool_call>",
        "<minimax:tool_call>",
        "<parameter name=\"",
        "<invoke name=\"",
        "<tool_call>",
        "</tool_call>",
    ];

    input.char_indices().find_map(|(offset, _)| {
        let rest = input.get(offset..)?;
        PROVIDER_MARKERS.iter().any(|marker| rest.starts_with(marker)).then_some(offset)
    })
}

/// Whether `tail` holds only closing tags. After a complete one, the last may be
/// incomplete.
///
/// Any other text means that the marker is part of a value, as in a document
/// about tool calls, or that another parameter follows. Ending the value at the
/// marker would then lose the rest.
fn is_closing_markup(tail: &str) -> bool {
    const CLOSING_TAGS: &[&str] = &["</parameter>", "</invoke>", "</minimax:tool_call>", "</tool_call>"];

    let mut rest = tail.trim_start();
    let mut closed = false;
    while !rest.is_empty() {
        // Some models double the opening bracket: `<</invoke>`.
        let tag = rest.strip_prefix('<').filter(|inner| inner.starts_with('<')).unwrap_or(rest);
        if let Some(after) = CLOSING_TAGS.iter().find_map(|closing| tag.strip_prefix(closing)) {
            rest = after.trim_start();
            closed = true;
            continue;
        }
        // The quote and brackets that the markup pushed back.
        let is_json_end = rest
            .strip_prefix('"')
            .is_some_and(|end| end.chars().all(|ch| ch.is_whitespace() || matches!(ch, '}' | ']')));
        return closed && (is_json_end || CLOSING_TAGS.iter().any(|closing| closing.starts_with(tag)));
    }
    closed
}

/// JSON whose open string and brackets were closed, and where it had stopped.
struct ClosedJson {
    json: String,
    cut_in_string: bool,
    cut_in_escape: bool,
}

/// Close the open string and brackets of `prefix`.
fn close_incomplete_json_prefix(prefix: &str) -> Option<ClosedJson> {
    if prefix.is_empty() {
        return None;
    }

    let mut repaired = String::with_capacity(prefix.len() + 8);
    let mut expected_closers = Vec::new();
    let mut in_string = false;
    let mut escaped = false;

    for ch in prefix.chars() {
        repaired.push(ch);

        if in_string {
            if escaped {
                escaped = false;
                continue;
            }

            match ch {
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }

        match ch {
            '"' => in_string = true,
            '{' => expected_closers.push('}'),
            '[' => expected_closers.push(']'),
            '}' | ']' if expected_closers.pop() != Some(ch) => return None,
            '}' | ']' => {}
            _ => {}
        }
    }

    if in_string {
        // A trailing backslash would escape the added quote.
        if escaped {
            repaired.truncate(repaired.len() - '\\'.len_utf8());
        }
        repaired.push('"');
    }
    // Innermost container closes first: the stack unwinds in reverse.
    repaired.extend(expected_closers.iter().rev());

    Some(ClosedJson {
        json: repaired,
        cut_in_string: in_string,
        cut_in_escape: escaped,
    })
}

/// Universal LLM response structure
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LLMResponse {
    /// The response content text
    pub content: Option<String>,

    /// Tool calls made by the model
    pub tool_calls: Option<Vec<ToolCall>>,

    /// The model that generated this response
    pub model: String,

    /// Token usage statistics
    pub usage: Option<Usage>,

    /// Why the response finished
    pub finish_reason: FinishReason,

    /// Reasoning content (for models that support it)
    pub reasoning: Option<String>,

    /// Detailed reasoning traces (for models that support it)
    pub reasoning_details: Option<Vec<String>>,

    /// Tool references for context
    pub tool_references: Vec<String>,

    /// Request ID from the provider
    pub request_id: Option<String>,

    /// Organization ID from the provider
    pub organization_id: Option<String>,

    /// Compaction summary content from Anthropic's server-side compaction.
    /// Populated when `stop_reason` is `Pause` (from `"compaction"`).
    /// The caller should pass this back in subsequent requests so the API
    /// can drop prior messages before the compaction block.
    pub compaction: Option<String>,
}

impl LLMResponse {
    /// Create a new LLM response with mandatory fields
    pub fn new(model: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            content: Some(content.into()),
            tool_calls: None,
            model: model.into(),
            usage: None,
            finish_reason: FinishReason::Stop,
            reasoning: None,
            reasoning_details: None,
            tool_references: Vec::new(),
            request_id: None,
            organization_id: None,
            compaction: None,
        }
    }

    /// Get content or empty string
    pub fn content_text(&self) -> &str {
        self.content.as_deref().unwrap_or("")
    }

    /// Get content as String (clone)
    pub fn content_string(&self) -> String {
        self.content.clone().unwrap_or_default()
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct LLMErrorMetadata {
    provider: Option<String>,
    pub status: Option<u16>,
    pub code: Option<String>,
    request_id: Option<String>,
    organization_id: Option<String>,
    pub retry_after: Option<String>,
    pub message: Option<String>,
}

impl fmt::Debug for LLMErrorMetadata {
    // Derived `Debug` implies `#[inline]`; this metadata is nested inside every
    // `LLMError` and formatted on failure paths, so keep it outlined rather than
    // letting it inline into each `?err` call site.
    #[inline(never)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LLMErrorMetadata")
            .field("provider", &self.provider)
            .field("status", &self.status)
            .field("code", &self.code)
            .field("request_id", &self.request_id)
            .field("organization_id", &self.organization_id)
            .field("retry_after", &self.retry_after)
            .field(
                "message",
                &self
                    .message
                    .as_deref()
                    .map(|message| sanitize_provider_diagnostic(message.as_bytes())),
            )
            .finish()
    }
}

impl Serialize for LLMErrorMetadata {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut state = serializer.serialize_struct("LLMErrorMetadata", 7)?;
        state.serialize_field("provider", &self.provider)?;
        state.serialize_field("status", &self.status)?;
        state.serialize_field("code", &self.code)?;
        state.serialize_field("request_id", &self.request_id)?;
        state.serialize_field("organization_id", &self.organization_id)?;
        state.serialize_field("retry_after", &self.retry_after)?;
        let message = self
            .message
            .as_deref()
            .map(|message| sanitize_provider_diagnostic(message.as_bytes()));
        state.serialize_field("message", &message)?;
        state.end()
    }
}

impl LLMErrorMetadata {
    /// Boxed constructor because metadata is always stored inside `Option<Box<LLMErrorMetadata>>`
    /// in the LLMError enum variants.
    #[must_use]
    pub fn new(
        provider: impl Into<String>,
        status: Option<u16>,
        code: Option<String>,
        request_id: Option<String>,
        organization_id: Option<String>,
        retry_after: Option<String>,
        message: Option<String>,
    ) -> Box<Self> {
        Box::new(Self {
            provider: Some(provider.into()),
            status,
            code,
            request_id,
            organization_id,
            retry_after,
            message: message.map(|message| sanitize_provider_diagnostic(message.as_bytes())),
        })
    }
}

/// LLM error types with optional provider metadata
#[derive(Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LLMError {
    Authentication {
        message: String,
        metadata: Option<Box<LLMErrorMetadata>>,
    },
    RateLimit {
        metadata: Option<Box<LLMErrorMetadata>>,
    },
    InvalidRequest {
        message: String,
        metadata: Option<Box<LLMErrorMetadata>>,
    },
    Network {
        message: String,
        metadata: Option<Box<LLMErrorMetadata>>,
    },
    Provider {
        message: String,
        metadata: Option<Box<LLMErrorMetadata>>,
    },
}

impl fmt::Debug for LLMError {
    // See `LLMErrorMetadata::fmt`: keep the nested error `Debug` outlined so it
    // does not inline into every `{:?}` / `?err` call site.
    #[inline(never)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Authentication { message, metadata } => formatter
                .debug_struct("Authentication")
                .field("message", &sanitize_provider_diagnostic(message.as_bytes()))
                .field("metadata", metadata)
                .finish(),
            Self::RateLimit { metadata } => formatter.debug_struct("RateLimit").field("metadata", metadata).finish(),
            Self::InvalidRequest { message, metadata } => formatter
                .debug_struct("InvalidRequest")
                .field("message", &sanitize_provider_diagnostic(message.as_bytes()))
                .field("metadata", metadata)
                .finish(),
            Self::Network { message, metadata } => formatter
                .debug_struct("Network")
                .field("message", &sanitize_provider_diagnostic(message.as_bytes()))
                .field("metadata", metadata)
                .finish(),
            Self::Provider { message, metadata } => formatter
                .debug_struct("Provider")
                .field("message", &sanitize_provider_diagnostic(message.as_bytes()))
                .field("metadata", metadata)
                .finish(),
        }
    }
}

impl fmt::Display for LLMError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Authentication { message, .. } => {
                write!(formatter, "Authentication failed: {}", sanitize_provider_diagnostic(message.as_bytes()))
            }
            Self::RateLimit { .. } => formatter.write_str("Rate limit exceeded"),
            Self::InvalidRequest { message, .. } => {
                write!(formatter, "Invalid request: {}", sanitize_provider_diagnostic(message.as_bytes()))
            }
            Self::Network { message, .. } => {
                write!(formatter, "Network error: {}", sanitize_provider_diagnostic(message.as_bytes()))
            }
            Self::Provider { message, .. } => {
                write!(formatter, "Provider error: {}", sanitize_provider_diagnostic(message.as_bytes()))
            }
        }
    }
}

impl std::error::Error for LLMError {}

impl LLMError {
    /// Borrow the provider metadata carried by this error, if any.
    ///
    /// Every variant stores an `Option<Box<LLMErrorMetadata>>`. This is the
    /// single accessor so callers that only need the metadata (retry-after,
    /// provider code, raw body, misconfiguration detection) never re-spell the
    /// five-variant match — a match that is easy to drift when a variant is
    /// added.
    #[inline]
    #[must_use]
    pub fn metadata(&self) -> Option<&LLMErrorMetadata> {
        match self {
            Self::Authentication { metadata, .. }
            | Self::RateLimit { metadata }
            | Self::InvalidRequest { metadata, .. }
            | Self::Network { metadata, .. }
            | Self::Provider { metadata, .. } => metadata.as_deref(),
        }
    }
}

impl Serialize for LLMError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Authentication { message, metadata } => {
                let mut state = serializer.serialize_struct("LLMError", 3)?;
                state.serialize_field("type", "authentication")?;
                state.serialize_field("message", &sanitize_provider_diagnostic(message.as_bytes()))?;
                state.serialize_field("metadata", metadata)?;
                state.end()
            }
            Self::RateLimit { metadata } => {
                let mut state = serializer.serialize_struct("LLMError", 2)?;
                state.serialize_field("type", "rate_limit")?;
                state.serialize_field("metadata", metadata)?;
                state.end()
            }
            Self::InvalidRequest { message, metadata } => {
                let mut state = serializer.serialize_struct("LLMError", 3)?;
                state.serialize_field("type", "invalid_request")?;
                state.serialize_field("message", &sanitize_provider_diagnostic(message.as_bytes()))?;
                state.serialize_field("metadata", metadata)?;
                state.end()
            }
            Self::Network { message, metadata } => {
                let mut state = serializer.serialize_struct("LLMError", 3)?;
                state.serialize_field("type", "network")?;
                state.serialize_field("message", &sanitize_provider_diagnostic(message.as_bytes()))?;
                state.serialize_field("metadata", metadata)?;
                state.end()
            }
            Self::Provider { message, metadata } => {
                let mut state = serializer.serialize_struct("LLMError", 3)?;
                state.serialize_field("type", "provider")?;
                state.serialize_field("message", &sanitize_provider_diagnostic(message.as_bytes()))?;
                state.serialize_field("metadata", metadata)?;
                state.end()
            }
        }
    }
}

#[cfg(test)]
mod tests;
