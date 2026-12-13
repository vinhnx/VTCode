//! Skill execution as Tool trait implementation
//!
//! Bridges Agent Skills to VT Code's tool system by implementing the Tool trait
//! for skills, enabling them to execute with full access to VT Code's permissions,
//! caching, and audit systems.
//!
//! ## LLM Sub-Calls (Phase 5)
//!
//! Skills can now execute with full LLM support via `execute_skill_with_sub_llm()`:
//! 1. Skill instructions become the system prompt
//! 2. User input is the first message
//! 3. All available tools are passed to the LLM
//! 4. Tool calls are executed and results are fed back
//! 5. Final response is returned

use crate::config::VTCodeConfig;
use crate::config::constants::tools as tool_constants;
use crate::config::models::ModelId;
use crate::core::agent::runner::{AgentRunner, RunnerSettings};
use crate::core::agent::task::Task;
use crate::core::agent::types::AgentType;
use crate::metrics::MetricsCollector;
use crate::skills::types::Skill;
use crate::tool_policy::ToolPolicy;
use crate::tools::ToolRegistry;
use crate::tools::registry::{ToolErrorType, ToolExecutionError};
use crate::tools::traits::Tool;
use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tracing::{debug, info};

use super::skill_policy::{filter_registered_tools_for_skill, merge_skill_command_permissions};

pub use super::skill_policy::filter_tools_for_skill;

mod sub_llm;

pub use sub_llm::execute_skill_with_sub_llm;

type SkillToolArgTransform = dyn Fn(&str, Value) -> Value + Send + Sync;

const EMPTY_SKILL_INPUT_PROMPT: &str =
    "No explicit user input was provided. Follow the skill instructions using their default behavior for empty input.";
const SKILL_TOOL_FREE_SYNTHESIS_PROMPT: &str =
    "Do not make any more tool calls. Provide the best final answer you can using the information already gathered.";
const MAX_SKILL_LLM_ITERATIONS: usize = 10;

fn skill_tool_free_synthesis_prompt(reason: &str) -> String {
    format!("{reason}\n\n{SKILL_TOOL_FREE_SYNTHESIS_PROMPT}")
}

fn should_force_tool_free_synthesis(error: &ToolExecutionError) -> bool {
    matches!(error.error_type, ToolErrorType::ToolNotFound)
}

fn ensure_visible_skill_content(skill: &Skill, content: String) -> Result<String> {
    if content.trim().is_empty() {
        return Err(anyhow!("Skill '{}' completed without a visible final response", skill.name()));
    }

    Ok(content)
}

#[derive(Debug, Clone)]
pub struct ForkSkillRuntimeConfig {
    pub workspace: PathBuf,
    pub model: String,
    pub api_key: String,
    pub vt_cfg: Option<VTCodeConfig>,
}

#[async_trait]
pub trait ForkSkillExecutor: Send + Sync {
    async fn execute(&self, skill: &Skill, user_input: Value) -> Result<Value>;
}

#[derive(Clone)]
pub struct ChildAgentSkillExecutor {
    tool_registry: Arc<ToolRegistry>,
    runtime: ForkSkillRuntimeConfig,
}

impl ChildAgentSkillExecutor {
    pub fn new(tool_registry: Arc<ToolRegistry>, runtime: ForkSkillRuntimeConfig) -> Self {
        Self { tool_registry, runtime }
    }

    async fn build_runner(&self, skill: &Skill, session_id: String) -> Result<AgentRunner> {
        let model = self
            .runtime
            .model
            .parse::<ModelId>()
            .with_context(|| format!("invalid model for forked skill '{}'", skill.name()))?;

        let mut runner = if let Some(vt_cfg) = self.runtime.vt_cfg.clone() {
            Box::pin(AgentRunner::new_with_bootstrap(
                fork_agent_type(skill),
                model,
                self.runtime.api_key.clone(),
                self.runtime.workspace.clone(),
                session_id,
                RunnerSettings::default(),
                None,
                crate::core::threads::ThreadBootstrap::new(None),
                Some(vt_cfg),
            ))
            .await?
        } else {
            Box::pin(AgentRunner::new_with_bootstrap(
                fork_agent_type(skill),
                model,
                self.runtime.api_key.clone(),
                self.runtime.workspace.clone(),
                session_id,
                RunnerSettings::default(),
                None,
                crate::core::threads::ThreadBootstrap::new(None),
                None,
            ))
            .await?
        };
        runner.set_quiet(true);
        // Fork children must not load skills themselves: nested fork
        // execution has no depth bound in this runtime, so `load_skill`
        // is unregistered in the child (one fork level maximum). The
        // child also starts a fresh registry, so parent preapprovals and
        // completion-verification waivers intentionally do not propagate.
        // Unregistration (not a policy Deny) because `set_tool_policy`
        // persists to the workspace config.
        runner
            .tool_registry()
            .unregister_tool(crate::config::constants::tools::LOAD_SKILL)
            .await?;
        Ok(runner)
    }
}

fn skill_runs_in_fork(skill: &Skill) -> bool {
    skill.manifest.context.as_deref() == Some("fork")
}

fn skill_tool_arg_transform(skill: Skill) -> Arc<SkillToolArgTransform> {
    Arc::new(move |tool_name, tool_args| merge_skill_command_permissions(&skill, tool_name, tool_args))
}

fn fork_agent_type(skill: &Skill) -> AgentType {
    match skill.manifest.agent.as_deref() {
        Some("explore") => AgentType::Explore,
        Some("plan") => AgentType::Plan,
        Some("general") => AgentType::General,
        _ => AgentType::General,
    }
}

fn format_skill_user_input(user_input: &Value) -> String {
    match user_input {
        Value::String(text) => normalized_skill_user_input(text),
        other => other.to_string(),
    }
}

fn normalized_skill_user_input(user_input: &str) -> String {
    if user_input.trim().is_empty() {
        EMPTY_SKILL_INPUT_PROMPT.to_string()
    } else {
        user_input.to_string()
    }
}

fn child_session_id(parent_session_id: &str, skill_name: &str) -> String {
    format!(
        "{}-skill-{}-{}",
        crate::utils::session_debug::sanitize_debug_component(parent_session_id, "session"),
        crate::utils::session_debug::sanitize_debug_component(skill_name, "skill"),
        Utc::now().format("%Y%m%dT%H%M%SZ")
    )
}

fn blocked_handoff_paths(events: &[crate::exec::events::ThreadEvent]) -> Vec<String> {
    let mut paths = Vec::new();
    for event in events {
        let crate::exec::events::ThreadEvent::ItemCompleted(completed) = event else {
            continue;
        };
        let crate::exec::events::ThreadItemDetails::Harness(harness) = &completed.item.details else {
            continue;
        };
        if harness.event == crate::exec::events::HarnessEventKind::BlockedHandoffWritten
            && let Some(path) = harness.path.as_ref()
            && !paths.iter().any(|existing| existing == path)
        {
            paths.push(path.clone());
        }
    }
    paths
}

#[async_trait]
impl ForkSkillExecutor for ChildAgentSkillExecutor {
    async fn execute(&self, skill: &Skill, user_input: Value) -> Result<Value> {
        let parent_session_id = self.tool_registry.harness_context_snapshot().session_id;
        let session_id = child_session_id(&parent_session_id, skill.name());
        let mut runner = Box::pin(self.build_runner(skill, session_id.clone())).await?;

        let restricted_tools =
            filter_registered_tools_for_skill(skill, runner.build_universal_tools().await?, &self.tool_registry);
        let allowed_tools = restricted_tools
            .iter()
            .map(|tool| tool.function_name().to_string())
            .collect::<Vec<_>>();
        runner.set_tool_definitions_override(restricted_tools);
        runner.restrict_to_local_tools();
        runner.set_tool_arg_transform(skill_tool_arg_transform(skill.clone()));
        runner.enable_full_auto(&allowed_tools).await;

        let mut task = Task::new(
            format!("fork-skill-{}", skill.name()),
            format!("Skill {}", skill.name()),
            format_skill_user_input(&user_input),
        );
        task.instructions = Some(vtcode_skills::trust::render_activation_for_skill(skill));

        let results = Box::pin(runner.execute_task(&task, &[])).await?;
        let mut artifact_paths = results.modified_files.clone();
        let handoff_paths = blocked_handoff_paths(&results.thread_events);
        for path in handoff_paths {
            if !artifact_paths.iter().any(|existing| existing == &path) {
                artifact_paths.push(path);
            }
        }

        Ok(serde_json::json!({
            "execution_context": "fork",
            "status": results.outcome.code(),
            "summary": if results.summary.trim().is_empty() {
                results.outcome.description()
            } else {
                results.summary
            },
            "artifact_paths": artifact_paths,
            "delegate_session_id": session_id,
        }))
    }
}

/// Canonicalize a textual tool name emitted inside skill sub-LLM content.
///
/// Gateway-served models (e.g. `zai/glm-5.3-flash`) sometimes emit
/// `<tool_call>bash ...` markup instead of native function calls. This maps
/// shell aliases to `exec_command` and normalizes separators the same way the
/// interactive runloop does, without pulling the binary-only `text_tools`
/// parsers into `vtcode-core`.
fn canonicalize_skill_textual_tool_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|ch| matches!(ch, '"' | '\'' | '`'));
    if trimmed.is_empty() {
        return None;
    }
    let mut normalized = String::with_capacity(trimmed.len());
    let mut last_was_separator = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch.to_ascii_lowercase());
            last_was_separator = false;
        } else if ch == '_' {
            normalized.push('_');
            last_was_separator = false;
        } else if matches!(ch, ' ' | '\t' | '\n' | '-' | ':' | '.') && !last_was_separator && !normalized.is_empty() {
            normalized.push('_');
            last_was_separator = true;
        }
    }
    let normalized = normalized.trim_matches('_').to_string();
    if normalized.is_empty() {
        return None;
    }
    if matches!(
        normalized.as_str(),
        "run"
            | "runcmd"
            | "runcommand"
            | "terminalrun"
            | "terminalcmd"
            | "terminalcommand"
            | "command"
            | "shell"
            | "bash"
            | "container_exec"
            | "exec"
            | "exec_command"
    ) {
        return Some(tool_constants::EXEC_COMMAND.to_string());
    }
    Some(normalized)
}

fn read_skill_tag_text(input: &str) -> (String, &str) {
    let trimmed = input.trim_start();
    if trimmed.is_empty() {
        return (String::new(), "");
    }
    if let Some(idx) = trimmed.find('<') {
        let (value, rest) = trimmed.split_at(idx);
        (value.trim().to_string(), rest)
    } else {
        (trimmed.trim().to_string(), "")
    }
}

fn parse_skill_scalar_value(raw: &str) -> Value {
    serde_json::from_str::<Value>(raw.trim()).unwrap_or_else(|_| vtcode_commons::json_extract::parse_loose_scalar(raw))
}

/// Find the index of the `}` matching the `{` at `start`, string-aware so
/// braces inside quoted strings do not affect depth. Returns `None` when
/// unbalanced.
fn find_skill_json_end(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    for (relative, ch) in text[start..].char_indices() {
        if let Some(delimiter) = in_string {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == delimiter {
                in_string = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_string = Some(ch);
            continue;
        }
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            if depth == 0 {
                return None;
            }
            depth -= 1;
            if depth == 0 {
                return Some(start + relative);
            }
        }
    }
    None
}

/// Parse `<tool_call>name<arg_key>k</arg_key><arg_value>v</arg_value>...`
/// markup from skill sub-LLM text into a native-equivalent tool call.
///
/// Returns `None` when no parseable markup is present so callers fall back to
/// treating the text as the final answer. Only the first `<tool_call>` block
/// is converted; the loop drives subsequent calls one iteration at a time.
/// Parse tool-call markup from skill sub-LLM text into a native-equivalent
/// tool call.
///
/// Returns `None` when no parseable markup is present so callers fall back to
/// treating the text as the final answer. Only the first **unfenced** clean
/// tagged block is converted; the loop drives subsequent calls one iteration
/// at a time. Markup inside fenced code blocks is documentation (skill docs,
/// quoted examples) and is never executed. Mid-prose mentions that yield a
/// non-identifier name are skipped.
fn parse_textual_skill_tool_call(text: &str) -> Option<(String, Value)> {
    const TOOL_TAG: &str = "<tool_call>";
    const ARG_KEY_TAG: &str = "<arg_key>";
    const ARG_VALUE_TAG: &str = "<arg_value>";
    const ARG_KEY_CLOSE: &str = "</arg_key>";
    const ARG_VALUE_CLOSE: &str = "</arg_value>";

    let mut search_from = 0usize;
    loop {
        let start = vtcode_commons::text_fence::find_unfenced_from(text, TOOL_TAG, search_from)?;
        let rest_initial = &text[start + TOOL_TAG.len()..];
        let name_end = rest_initial
            .find(|c: char| c == '<' || c == '{' || c.is_whitespace())
            .unwrap_or(rest_initial.len());
        let raw_name = rest_initial[..name_end].trim();
        if !vtcode_commons::text_fence::is_clean_tool_name(raw_name) {
            search_from = start + TOOL_TAG.len();
            continue;
        }
        let Some(canonical) = canonicalize_skill_textual_tool_name(raw_name) else {
            search_from = start + TOOL_TAG.len();
            continue;
        };
        if let Some(parsed) = finish_parse_textual_skill_tool_call(
            rest_initial,
            name_end,
            canonical,
            ARG_KEY_TAG,
            ARG_VALUE_TAG,
            ARG_KEY_CLOSE,
            ARG_VALUE_CLOSE,
            TOOL_TAG,
        ) {
            return Some(parsed);
        }
        search_from = start + TOOL_TAG.len();
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Tag constants passed from the outer scanner loop."
)]
fn finish_parse_textual_skill_tool_call(
    rest_initial: &str,
    name_end: usize,
    canonical: String,
    arg_key_tag: &str,
    arg_value_tag: &str,
    arg_key_close: &str,
    arg_value_close: &str,
    tool_tag: &str,
) -> Option<(String, Value)> {
    let mut rest = &rest_initial[name_end..];
    let mut object = serde_json::Map::new();
    let mut found_arg_tags = false;

    while let Some(key_index) = rest.find(arg_key_tag) {
        found_arg_tags = true;
        rest = &rest[key_index + arg_key_tag.len()..];
        // Keys never legitimately contain `<`, but values can (e.g. shell
        // redirections or `<verified-target>` placeholders), so always read
        // up to the explicit close tag when present instead of stopping at
        // the next `<` (which would truncate the value).
        let (raw_key, after_key) = match rest.find(arg_key_close) {
            Some(close_index) => (rest[..close_index].trim().to_string(), &rest[close_index + arg_key_close.len()..]),
            None => {
                let (key, after) = read_skill_tag_text(rest);
                if key.is_empty() {
                    rest = after;
                    continue;
                }
                (key, after)
            }
        };
        if raw_key.is_empty() {
            rest = after_key;
            continue;
        }
        rest = after_key;
        let Some(value_index) = rest.find(arg_value_tag) else {
            break;
        };
        rest = &rest[value_index + arg_value_tag.len()..];
        let (raw_value, after_value) = match rest.find(arg_value_close) {
            Some(close_index) => (rest[..close_index].trim().to_string(), &rest[close_index + arg_value_close.len()..]),
            None => {
                let (value, after) = read_skill_tag_text(rest);
                (value, after)
            }
        };
        rest = after_value;
        object.insert(raw_key.trim().to_string(), parse_skill_scalar_value(raw_value.trim()));
    }

    if !found_arg_tags {
        let after_name = &rest_initial[name_end..];
        let content_end = after_name
            .find(tool_tag)
            .or_else(|| after_name.find("</tool_call>"))
            .unwrap_or(after_name.len());
        let content = after_name[..content_end].trim();
        if content.is_empty() {
            return None;
        }
        if let Some(json_start) = content.find('{') {
            if let Some(json_end) = find_skill_json_end(content, json_start)
                && let Ok(Value::Object(parsed)) = serde_json::from_str::<Value>(&content[json_start..=json_end])
            {
                for (key, value) in parsed {
                    object.insert(key, value);
                }
            }
        }
        if object.is_empty() {
            return None;
        }
    }

    if canonical == tool_constants::EXEC_COMMAND {
        let needs_default = match object.get("action") {
            None => true,
            Some(Value::String(action)) => action.is_empty(),
            Some(Value::Null) => true,
            Some(_) => false,
        };
        if needs_default {
            object.insert("action".to_string(), Value::String("run".to_string()));
        }
    }
    Some((canonical, Value::Object(object)))
}

/// Adapter implementing Tool trait for a Skill
#[derive(Clone)]
pub struct SkillToolAdapter {
    skill: Skill,
    fork_executor: Option<Arc<dyn ForkSkillExecutor>>,
    metrics: Option<Arc<MetricsCollector>>,
}

impl SkillToolAdapter {
    /// Create a new skill tool adapter
    pub fn new(skill: Skill) -> Self {
        SkillToolAdapter { skill, fork_executor: None, metrics: None }
    }

    pub fn with_fork_executor(skill: Skill, fork_executor: Arc<dyn ForkSkillExecutor>) -> Self {
        SkillToolAdapter {
            skill,
            fork_executor: Some(fork_executor),
            metrics: None,
        }
    }

    /// Attach a metrics collector so executions feed the skill health report.
    /// Without one, executions run unrecorded.
    #[must_use]
    pub fn with_metrics(mut self, metrics: Arc<MetricsCollector>) -> Self {
        self.metrics = Some(metrics);
        self
    }

    /// Get reference to underlying skill
    pub fn skill(&self) -> &Skill {
        &self.skill
    }

    /// Get mutable reference to underlying skill
    pub fn skill_mut(&mut self) -> &mut Skill {
        &mut self.skill
    }

    /// Execute skill by invoking LLM with skill instructions as system prompt
    async fn execute_skill_with_lm(&self, user_input: Value) -> Result<Value> {
        debug!("Executing skill: {}", self.skill.name());

        // Return structured result with skill instructions and context
        // The agent harness will use this to invoke an LLM sub-call with:
        // 1. Skill instructions as system prompt
        // 2. User input in the message
        // 3. Available tools for the skill to use
        Ok(serde_json::json!({
            "skill_name": self.skill.name(),
            "status": "executing",
            "description": self.skill.description(),
            "instructions": vtcode_skills::trust::render_activation_for_skill(&self.skill),
            "resources_available": self.skill.list_resources(),
            "user_input": user_input,
        }))
    }

    async fn execute_forked_skill(&self, user_input: Value) -> Result<Value> {
        let executor = self
            .fork_executor
            .as_ref()
            .ok_or_else(|| anyhow!("forked skill execution is not configured for this session"))?;
        executor.execute(&self.skill, user_input).await
    }
}

#[async_trait]
impl Tool for SkillToolAdapter {
    async fn execute(&self, args: Value) -> Result<Value> {
        info!("Skill tool executing: {}", self.skill.name());

        let started = Instant::now();
        let result = if skill_runs_in_fork(&self.skill) {
            self.execute_forked_skill(args).await
        } else {
            self.execute_skill_with_lm(args).await
        };
        if let Some(metrics) = &self.metrics {
            let duration_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
            metrics.record_skill_execution(self.skill.name().to_string(), duration_ms, result.is_ok());
        }

        result
    }

    fn name(&self) -> &str {
        "traditional_skill_tool"
    }

    fn description(&self) -> &str {
        "Traditional VT Code skill adapter"
    }

    fn validate_args(&self, args: &Value) -> Result<()> {
        // Skills are flexible; accept any args
        // The skill instructions will guide the LLM on what to do with them
        if args.is_null() {
            return Ok(());
        }
        Ok(())
    }

    fn parameter_schema(&self) -> Option<Value> {
        // Skills are flexible, accept any input
        Some(serde_json::json!({
            "type": "object",
            "description": "Flexible input for skill execution",
            "additionalProperties": true,
        }))
    }

    fn default_permission(&self) -> ToolPolicy {
        // Skills require explicit permission due to potential resource usage
        ToolPolicy::Prompt
    }

    fn allow_patterns(&self) -> Option<&'static [&'static str]> {
        // Skills can define their own patterns, but by default none
        None
    }

    fn deny_patterns(&self) -> Option<&'static [&'static str]> {
        None
    }

    fn prompt_path(&self) -> Option<Cow<'static, str>> {
        // Skills can bundle companion prompts
        Some(Cow::Borrowed("skills/skill_instructions.md"))
    }
}

/// Skill execution context passed to sub-LLM calls
pub struct SkillExecutionContext {
    pub skill_name: String,
    pub instructions: String,
    pub available_tools: Vec<String>,
    pub user_input: Value,
}

impl SkillExecutionContext {
    pub fn new(skill: &Skill, user_input: Value, available_tools: Vec<String>) -> Self {
        SkillExecutionContext {
            skill_name: skill.name().to_string(),
            instructions: vtcode_skills::trust::render_activation_for_skill(skill),
            available_tools,
            user_input,
        }
    }
}

#[cfg(test)]
mod tests;
