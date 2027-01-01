use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::llm::provider as uni;
use vtcode_core::llm::{
    LightweightFeature, collect_single_response, create_provider_for_model_route, resolve_lightweight_route,
};
use vtcode_core::tools::ToolRegistry;

use anyhow::Result;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::git::GitStatusSummary;
use crate::agent::runloop::unified::state::SessionStats;
use crate::agent::runloop::unified::turn::Session;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PromptSuggestion {
    id: String,
    title: String,
    prompt: String,
    subtitle: Option<String>,
    badge: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptSuggestionSource {
    Llm,
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct InlinePromptSuggestion {
    pub(crate) prompt: String,
    pub(crate) source: PromptSuggestionSource,
}

const DEFAULT_PROMPT_SUGGESTION_TEMPERATURE: f32 = 0.4;

#[derive(Clone, Debug, PartialEq)]
struct PromptSuggestionRoute {
    provider_name: String,
    model: String,
    temperature: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct PromptSuggestionRoutes {
    primary: PromptSuggestionRoute,
    fallback: Option<PromptSuggestionRoute>,
    warning: Option<String>,
}

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
async fn generate_inline_prompt_suggestion(
    provider: &dyn uni::LLMProvider,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    workspace: &Path,
    history: &[uni::Message],
    session_stats: &SessionStats,
    tool_registry: &ToolRegistry,
    draft: &str,
) -> Option<InlinePromptSuggestion> {
    if !vt_cfg.map(|cfg| cfg.agent.prompt_suggestions.enabled).unwrap_or(true) {
        return None;
    }

    let routes = resolve_prompt_suggestion_routes(config, vt_cfg);
    log_prompt_suggestion_route_warning(&routes);
    if let Some(prompt) = llm_inline_prompt_suggestion(provider, config, vt_cfg, &routes, history, draft).await {
        return Some(InlinePromptSuggestion { prompt, source: PromptSuggestionSource::Llm });
    }

    deterministic_inline_prompt_suggestion(history, session_stats, tool_registry, draft, {
        // Pre-fetch git status off the async executor — `git_status_summary`
        // spawns two blocking `git` subprocesses; see the `# Blocking` docs in
        // `git.rs`.
        let workspace_buf = workspace.to_path_buf();
        match tokio::task::spawn_blocking(move || crate::agent::runloop::git::git_status_summary(&workspace_buf)).await
        {
            Ok(Ok(Some(summary))) => Some(summary),
            _ => None,
        }
    })
    .map(|prompt| InlinePromptSuggestion { prompt, source: PromptSuggestionSource::Local })
}

fn deterministic_prompt_suggestions(
    history: &[uni::Message],
    session_stats: &SessionStats,
    tool_registry: &ToolRegistry,
    git_summary: Option<&GitStatusSummary>,
) -> Vec<PromptSuggestion> {
    let mut suggestions = Vec::new();

    if tool_registry.is_planning_active() {
        suggestions.push(PromptSuggestion {
            id: "plan-refine".to_string(),
            title: "Refine the current plan".to_string(),
            prompt: "Refine the current plan, close any remaining open decisions, and keep it implementation-ready."
                .to_string(),
            subtitle: Some("Useful while Planning workflow is active.".to_string()),
            badge: Some("Plan".to_string()),
        });
    }

    if session_stats.task_panel_visible {
        suggestions.push(PromptSuggestion {
            id: "task-next".to_string(),
            title: "Advance the current tasks".to_string(),
            prompt: "Review the current task checklist, identify the top pending item, and continue with the smallest concrete next step.".to_string(),
            subtitle: Some("Uses the dedicated TODO/task panel state.".to_string()),
            badge: Some("Tasks".to_string()),
        });
    }

    if tool_registry.active_pty_sessions() > 0 {
        suggestions.push(PromptSuggestion {
            id: "jobs-check".to_string(),
            title: "Check running jobs".to_string(),
            prompt: "Inspect the active jobs, summarize which one matters most, and tell me the next action."
                .to_string(),
            subtitle: Some("Derived from active PTY sessions.".to_string()),
            badge: Some("Jobs".to_string()),
        });
    }

    if let Some(last_error) = history.iter().rev().find_map(last_error_like_message) {
        suggestions.push(PromptSuggestion {
            id: "last-error".to_string(),
            title: "Investigate the latest failure".to_string(),
            prompt: format!(
                "Investigate the latest failure and propose the smallest next fix. Context: {}",
                truncate_for_prompt(&last_error, 180)
            ),
            subtitle: Some("Based on the most recent error-like output.".to_string()),
            badge: Some("Debug".to_string()),
        });
    }

    let touched = session_stats.recent_touched_files();
    if !touched.is_empty() {
        suggestions.push(PromptSuggestion {
            id: "review-touched".to_string(),
            title: "Continue from recent files".to_string(),
            prompt: format!(
                "Review the recent changes in {} and continue with the next concrete step.",
                touched.join(", ")
            ),
            subtitle: Some("Uses the most recently touched files.".to_string()),
            badge: Some("Files".to_string()),
        });
    }

    if let Some(summary) = git_summary {
        let dirty_label = if summary.dirty { "dirty" } else { "clean" };
        suggestions.push(PromptSuggestion {
            id: "git-state".to_string(),
            title: "Review git state".to_string(),
            prompt: format!(
                "Review the current git state on branch `{}` ({}), highlight the most important change, and suggest the next action.",
                summary.branch, dirty_label
            ),
            subtitle: Some("Derived from the current git branch and dirty state.".to_string()),
            badge: Some("Git".to_string()),
        });
    }

    suggestions.push(PromptSuggestion {
        id: "review-diff".to_string(),
        title: "Review the current diff".to_string(),
        prompt: "Review the current diff, call out the highest-risk issue, and suggest the next change.".to_string(),
        subtitle: Some("General follow-up for active coding sessions.".to_string()),
        badge: Some("Review".to_string()),
    });

    dedupe_prompt_suggestions(suggestions)
}

fn deterministic_inline_prompt_suggestion(
    history: &[uni::Message],
    session_stats: &SessionStats,
    tool_registry: &ToolRegistry,
    draft: &str,
    git_summary: Option<GitStatusSummary>,
) -> Option<String> {
    let suggestions = deterministic_prompt_suggestions(history, session_stats, tool_registry, git_summary.as_ref());
    if suggestions.is_empty() {
        return None;
    }

    if draft.trim().is_empty() {
        return suggestions.first().map(|suggestion| suggestion.prompt.clone());
    }

    let normalized = draft.to_lowercase();
    suggestions
        .into_iter()
        .map(|suggestion| suggestion.prompt)
        .find(|prompt| prompt.to_lowercase().starts_with(&normalized))
}

async fn llm_inline_prompt_suggestion(
    provider: &dyn uni::LLMProvider,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    routes: &PromptSuggestionRoutes,
    history: &[uni::Message],
    draft: &str,
) -> Option<String> {
    let primary =
        llm_inline_prompt_suggestion_for_route(provider, config, vt_cfg, &routes.primary, history, draft).await;
    if primary.is_some() || routes.fallback.is_none() {
        return primary;
    }

    let Some(fallback) = routes.fallback.as_ref() else {
        return primary;
    };
    tracing::warn!(
        model = %routes.primary.model,
        fallback_model = %fallback.model,
        "inline prompt suggestion failed on lightweight route; retrying with main model"
    );
    llm_inline_prompt_suggestion_for_route(provider, config, vt_cfg, fallback, history, draft).await
}

async fn llm_inline_prompt_suggestion_for_route(
    provider: &dyn uni::LLMProvider,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    route: &PromptSuggestionRoute,
    history: &[uni::Message],
    draft: &str,
) -> Option<String> {
    let context = recent_history_summary(history);
    if context.trim().is_empty() && draft.trim().is_empty() {
        return None;
    }

    if route.model == config.model {
        return llm_inline_prompt_suggestion_from_provider(provider, &route.model, route.temperature, history, draft)
            .await;
    }

    let provider = create_prompt_suggestion_provider(route, config, vt_cfg)?;

    llm_inline_prompt_suggestion_from_provider(&*provider, &route.model, route.temperature, history, draft).await
}

fn create_prompt_suggestion_provider(
    route: &PromptSuggestionRoute,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
) -> Option<Box<dyn uni::LLMProvider>> {
    create_provider_for_model_route(
        &vtcode_core::llm::ModelRoute {
            provider_name: route.provider_name.clone(),
            model: route.model.clone(),
        },
        config,
        vt_cfg,
    )
    .ok()
}

async fn llm_inline_prompt_suggestion_from_provider(
    provider: &dyn uni::LLMProvider,
    model: &str,
    temperature: f32,
    history: &[uni::Message],
    draft: &str,
) -> Option<String> {
    let request = build_inline_prompt_suggestion_request(model, temperature, history, draft);
    if provider.validate_request(&request).is_err() {
        return None;
    }

    let Ok(response) = collect_single_response(provider, request).await else {
        return None;
    };
    let content = response.content?;
    normalize_inline_prompt_suggestion(&content, draft)
}

fn build_inline_prompt_suggestion_request(
    model: &str,
    temperature: f32,
    history: &[uni::Message],
    draft: &str,
) -> uni::LLMRequest {
    let context = recent_history_summary(history);
    let user_prompt = if draft.trim().is_empty() {
        format!(
            "Recent session context:\n{context}\n\nDraft: <empty>\nReturn exactly one short continuation the user would type next."
        )
    } else {
        format!(
            "Recent session context:\n{context}\n\nCurrent draft:\n{draft}\n\nReturn exactly one continuation that starts with the exact draft text and extends it."
        )
    };

    uni::LLMRequest {
        messages: Arc::new(vec![uni::Message::user(user_prompt)]),
        system_prompt: Some(Arc::from(
            "Predict the user's next chat prompt for VT Code. Match the user's phrasing, keep it concise, and return plain text only. Do not add bullets, numbering, quotes, explanations, or assistant voice. If a draft is provided, the response must begin with the exact draft text.",
        )),
        model: model.to_string(),
        max_tokens: Some(48),
        temperature: Some(temperature),
        tool_choice: Some(uni::ToolChoice::None),
        ..Default::default()
    }
}

fn normalize_inline_prompt_suggestion(content: &str, draft: &str) -> Option<String> {
    let trimmed = content.lines().find_map(|line| {
        let candidate = line.trim().trim_start_matches('-').trim_start_matches('•').trim();
        (!candidate.is_empty()).then(|| candidate.to_string())
    })?;

    if draft.trim().is_empty() {
        return Some(trimmed);
    }

    trimmed.to_lowercase().starts_with(&draft.to_lowercase()).then_some(trimmed)
}

fn last_error_like_message(message: &uni::Message) -> Option<String> {
    let text = message.content.as_text();
    let lower = text.to_lowercase();
    ["error", "failed", "denied", "panic", "timeout"]
        .iter()
        .any(|needle| lower.contains(needle))
        .then(|| text.to_string())
}

fn resolve_prompt_suggestion_routes(config: &CoreAgentConfig, vt_cfg: Option<&VTCodeConfig>) -> PromptSuggestionRoutes {
    let temperature = vt_cfg
        .map(|cfg| cfg.agent.prompt_suggestions.temperature)
        .unwrap_or(DEFAULT_PROMPT_SUGGESTION_TEMPERATURE);
    let resolution = resolve_lightweight_route(
        config,
        vt_cfg,
        LightweightFeature::PromptSuggestions,
        vt_cfg.map(|cfg| cfg.agent.prompt_suggestions.model.as_str()),
    );

    let primary = PromptSuggestionRoute {
        provider_name: resolution.primary.provider_name.clone(),
        model: resolution.primary.model.clone(),
        temperature,
    };
    let fallback = resolution.fallback.as_ref().map(|route| PromptSuggestionRoute {
        provider_name: route.provider_name.clone(),
        model: route.model.clone(),
        temperature,
    });

    PromptSuggestionRoutes { primary, fallback, warning: resolution.warning }
}

fn log_prompt_suggestion_route_warning(routes: &PromptSuggestionRoutes) {
    if let Some(warning) = &routes.warning {
        tracing::warn!(warning = %warning, "prompt suggestion route adjusted");
    }
}

fn recent_history_summary(history: &[uni::Message]) -> String {
    history
        .iter()
        .rev()
        .filter_map(|message| {
            let text = message.content.as_text();
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| truncate_for_prompt(trimmed, 240))
        })
        .take(4)
        .collect::<Vec<_>>()
        .join("\n")
}

fn dedupe_prompt_suggestions(suggestions: Vec<PromptSuggestion>) -> Vec<PromptSuggestion> {
    let mut seen = HashMap::new();
    let mut ordered = Vec::new();
    for suggestion in suggestions {
        let key = suggestion.prompt.to_lowercase();
        if seen.insert(key, ()).is_some() {
            continue;
        }
        ordered.push(suggestion);
        if ordered.len() == 4 {
            break;
        }
    }
    ordered
}

fn truncate_for_prompt(text: &str, max_chars: usize) -> String {
    vtcode_commons::formatting::truncate_within(text, max_chars, "…")
}

/// Suggest how the current draft could go on.
pub(crate) async fn suggest_inline_prompt(s: &mut Session<'_>, draft: &str) -> Result<()> {
    let Some(suggestion) = generate_inline_prompt_suggestion(
        s.provider_client.as_ref(),
        s.config,
        s.vt_cfg.as_ref(),
        &s.config.workspace,
        &s.runtime.state.messages,
        &s.session_stats,
        &s.tool_registry,
        draft,
    )
    .await
    else {
        s.handle.clear_inline_prompt_suggestion();
        s.renderer
            .line(MessageStyle::Info, "No inline prompt suggestion is available for the current draft.")?;
        return Ok(());
    };

    if suggestion.source == PromptSuggestionSource::Llm
        && s.vt_cfg
            .as_ref()
            .map(|cfg| cfg.agent.prompt_suggestions.show_cost_notice)
            .unwrap_or(true)
        && !s.inline_prompt_cost_notice_shown
    {
        s.renderer.line(
            MessageStyle::Info,
            "Inline prompt suggestions may use tokens when VT Code calls your configured LLM provider.",
        )?;
        s.inline_prompt_cost_notice_shown = true;
    }

    s.handle
        .set_inline_prompt_suggestion(suggestion.prompt, suggestion.source == PromptSuggestionSource::Llm);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use vtcode_core::config::PromptCachingConfig;
    use vtcode_core::config::loader::VTCodeConfig;
    use vtcode_core::config::models::ModelId;
    use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
    use vtcode_core::config::types::ModelSelectionSource;
    use vtcode_core::llm::provider::{FinishReason, LLMError, LLMRequest, LLMResponse};

    #[derive(Clone)]
    struct RecordingProvider {
        requests: Arc<Mutex<Vec<LLMRequest>>>,
        response: Option<String>,
    }

    impl RecordingProvider {
        fn with_response(response: &str) -> Self {
            Self {
                requests: Arc::new(Mutex::new(Vec::new())),
                response: Some(response.to_string()),
            }
        }

        fn recorded_requests(&self) -> Vec<LLMRequest> {
            self.requests.lock().expect("requests lock").clone()
        }
    }

    #[async_trait]
    impl uni::LLMProvider for RecordingProvider {
        fn name(&self) -> &str {
            "openai"
        }

        async fn generate(&self, request: LLMRequest) -> Result<LLMResponse, LLMError> {
            self.requests.lock().expect("requests lock").push(request.clone());
            Ok(LLMResponse {
                content: self.response.clone(),
                model: request.model,
                finish_reason: FinishReason::Stop,
                ..Default::default()
            })
        }

        fn supported_models(&self) -> Vec<String> {
            vec!["gpt-5-mini".to_string()]
        }

        fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
            Ok(())
        }
    }

    fn prompt_config(provider: &str, model: &str) -> CoreAgentConfig {
        CoreAgentConfig {
            model: model.to_string(),
            api_key: "test-key".to_string(),
            provider: provider.to_string(),
            api_key_env: "TEST_API_KEY".to_string(),
            workspace: PathBuf::from("."),
            verbose: false,
            quiet: false,
            theme: "default".to_string(),
            reasoning_effort: Default::default(),
            ui_surface: Default::default(),
            prompt_cache: PromptCachingConfig::default(),
            model_source: ModelSelectionSource::WorkspaceConfig,
            custom_api_keys: Default::default(),
            checkpointing_enabled: false,
            checkpointing_storage_dir: None,
            checkpointing_max_snapshots: 0,
            checkpointing_max_age_days: None,
            max_conversation_turns: 0,
            model_behavior: None,
        }
    }

    #[test]
    fn prompt_suggestion_route_prefers_configured_small_model() {
        let config = prompt_config("openai", "gpt-5.6-sol");

        let mut vt_cfg = VTCodeConfig::default();
        vt_cfg.agent.prompt_suggestions.model = "gpt-5-mini".to_string();
        vt_cfg.agent.prompt_suggestions.temperature = 0.2;

        let routes = resolve_prompt_suggestion_routes(&config, Some(&vt_cfg));
        assert_eq!(routes.primary.provider_name, "openai");
        assert_eq!(routes.primary.model, "gpt-5-mini");
        assert!((routes.primary.temperature - 0.2_f32).abs() < f32::EPSILON);
    }

    #[test]
    fn prompt_suggestion_route_auto_selects_lightweight_sibling() {
        let config = prompt_config("openai", "gpt-5.6-sol");

        let vt_cfg = VTCodeConfig::default();
        let routes = resolve_prompt_suggestion_routes(&config, Some(&vt_cfg));
        assert_eq!(routes.primary.provider_name, "openai");
        // Lightweight routing steps down one tier: Sol -> Terra (not straight to Luna).
        assert_eq!(routes.primary.model, ModelId::GPT56Terra.as_str());
    }

    #[test]
    fn deterministic_inline_prompt_suggestion_uses_first_suggestion_for_empty_draft() {
        let session_stats = SessionStats::default();
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let tool_registry = runtime.block_on(ToolRegistry::new(PathBuf::from(".")));

        let suggestion =
            deterministic_inline_prompt_suggestion(&[], &session_stats, &tool_registry, "", None).expect("suggestion");

        assert!(!suggestion.trim().is_empty());
    }

    #[test]
    fn deterministic_inline_prompt_suggestion_matches_draft_prefix() {
        let session_stats = SessionStats::default();
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let tool_registry = runtime.block_on(ToolRegistry::new(PathBuf::from(".")));

        let suggestion = deterministic_inline_prompt_suggestion(
            &[],
            &session_stats,
            &tool_registry,
            "Review the current diff, call",
            None,
        )
        .expect("suggestion");

        assert_eq!(
            suggestion,
            "Review the current diff, call out the highest-risk issue, and suggest the next change."
        );
    }

    #[test]
    fn deterministic_inline_prompt_suggestion_preserves_trailing_space_prefix() {
        let session_stats = SessionStats::default();
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let tool_registry = runtime.block_on(ToolRegistry::new(PathBuf::from(".")));

        let suggestion = deterministic_inline_prompt_suggestion(
            &[],
            &session_stats,
            &tool_registry,
            "Review the current diff ",
            None,
        );

        assert!(suggestion.is_none());
    }

    #[test]
    fn normalize_inline_prompt_suggestion_requires_matching_prefix_for_partial_draft() {
        assert_eq!(
            normalize_inline_prompt_suggestion("Review the current diff", "Review the current"),
            Some("Review the current diff".to_string())
        );
        assert_eq!(normalize_inline_prompt_suggestion("Start a new plan", "Review the current"), None);
    }

    #[test]
    fn normalize_inline_prompt_suggestion_preserves_trailing_space_prefix() {
        assert_eq!(normalize_inline_prompt_suggestion("Review the currentdiff", "Review the current "), None);
        assert_eq!(
            normalize_inline_prompt_suggestion("Review the current diff and summarize it", "Review the current diff "),
            Some("Review the current diff and summarize it".to_string())
        );
    }

    #[tokio::test]
    async fn inline_prompt_suggestion_uses_route_temperature_on_active_provider() {
        let provider = RecordingProvider::with_response("Review the current diff in detail");
        let config = prompt_config("openai", "gpt-5-mini");
        let mut vt_cfg = VTCodeConfig::default();
        vt_cfg.agent.prompt_suggestions.temperature = 0.15;

        let suggestion = generate_inline_prompt_suggestion(
            &provider,
            &config,
            Some(&vt_cfg),
            Path::new("."),
            &[uni::Message::user("Please keep reviewing the diff".to_string())],
            &SessionStats::default(),
            &ToolRegistry::new(PathBuf::from(".")).await,
            "Review the current diff ",
        )
        .await
        .expect("inline suggestion");

        assert_eq!(suggestion.source, PromptSuggestionSource::Llm);
        assert_eq!(suggestion.prompt, "Review the current diff in detail".to_string());

        let requests = provider.recorded_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].model, "gpt-5-mini");
        assert_eq!(requests[0].temperature, Some(0.15));
    }
}
