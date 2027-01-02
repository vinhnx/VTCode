use super::*;
use std::collections::BTreeMap;
use vtcode_commons::env_lock;
use vtcode_core::config::core::PromptCachingConfig;
use vtcode_core::config::models::Provider;
use vtcode_core::config::types::{ModelSelectionSource, ReasoningEffortLevel, UiSurfacePreference};
use vtcode_core::core::agent::snapshots::{DEFAULT_CHECKPOINTS_ENABLED, DEFAULT_MAX_AGE_DAYS, DEFAULT_MAX_SNAPSHOTS};

#[tokio::test]
async fn test_prompt_refinement_applies_to_gemini_when_flag_disabled() {
    let env_guard = env_lock::lock();
    env_guard.set_var("VTCODE_PROMPT_REFINER_STUB", "1");

    let cfg = CoreAgentConfig {
        model: vtcode_core::config::constants::models::google::GEMINI_3_FLASH_PREVIEW.to_string(),
        api_key: "test".to_string(),
        provider: "gemini".to_string(),
        api_key_env: Provider::Gemini.default_api_key_env().to_string(),
        workspace: std::env::current_dir().unwrap(),
        verbose: false,
        theme: vtcode_tui_runtime::ui::theme::DEFAULT_THEME_ID.to_string(),
        reasoning_effort: ReasoningEffortLevel::default(),
        ui_surface: UiSurfacePreference::default(),
        prompt_cache: PromptCachingConfig::default(),
        model_source: ModelSelectionSource::WorkspaceConfig,
        custom_api_keys: BTreeMap::new(),
        checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
        checkpointing_storage_dir: None,
        checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
        checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
        quiet: false,
        max_conversation_turns: 1000,
        model_behavior: None,
    };

    let mut vt = VTCodeConfig::default();
    vt.agent.refine_prompts_enabled = true;

    let raw = "make me a list of files";
    let out = refine_user_prompt_if_enabled(raw, &cfg, Some(&vt)).await;

    assert!(out.starts_with("[REFINED] "));

    env_guard.remove_var("VTCODE_PROMPT_REFINER_STUB");
}

#[test]
fn test_should_attempt_refinement_skips_short_inputs() {
    assert!(!should_attempt_refinement("hi"));
    assert!(!should_attempt_refinement("add docs"));
    assert!(should_attempt_refinement("summarize the latest commit changes"));
}

#[test]
fn test_should_accept_refinement_rejects_role_play() {
    let raw = "hello";
    let refined = "Hello! How can I help you today?";
    assert!(!should_accept_refinement(raw, refined));

    let technical_raw = "describe vtcode streaming parser";
    let technical_refined = "Provide a detailed description of the vtcode streaming parser implementation.";
    assert!(should_accept_refinement(technical_raw, technical_refined));
}

#[test]
fn refinement_request_preserves_input_and_defines_rewrite_contract() {
    let raw = "Review `src/parser.rs`; do not edit files or run commands.";
    let request = refinement_request(&PlainRoute, raw, "test-model", &["low", "high"], 0.3);
    assert_eq!(request.messages.len(), 1);
    assert_eq!(request.messages[0].content.as_text(), raw);
    let system = request.system_prompt.as_deref().unwrap();
    assert!(system.contains("Do not answer or execute it"));
    assert!(system.contains("negations, authorization limits, paths, identifiers"));
    assert!(system.contains("Add no requirements or facts"));
    assert!(system.contains("return it unchanged"));
    assert!(system.contains("Return only the rewritten request"));
    assert!(system.contains("without changing files"));
    assert_eq!(request.reasoning_effort, Some(ReasoningEffortLevel::Low));
    assert_eq!(request.temperature, None);
    assert!(matches!(request.tool_choice, Some(uni::ToolChoice::None)));
    assert!(request.tools.is_none());
}

#[test]
fn refinement_request_keeps_sampling_only_for_routes_that_accept_it() {
    use vtcode_core::llm::provider::{LLMError, LLMProvider, LLMRequest, LLMResponse, SamplingOverrides};

    #[derive(Clone, Copy)]
    struct SamplingRoute {
        drops_sampling: bool,
    }

    #[async_trait::async_trait]
    impl LLMProvider for SamplingRoute {
        fn name(&self) -> &str {
            "sampling-route"
        }

        async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
            Err(LLMError::Provider { message: "test route".to_string(), metadata: None })
        }

        fn sampling_overrides(&self, _model: &str) -> SamplingOverrides {
            SamplingOverrides {
                suppresses_sampling: self.drops_sampling,
                ..Default::default()
            }
        }

        fn supported_models(&self) -> Vec<String> {
            Vec::new()
        }

        fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
            Ok(())
        }
    }

    let short = refinement_request(
        &SamplingRoute { drops_sampling: false },
        "Review the parser without edits",
        "plain",
        &[],
        0.2,
    );
    assert_eq!(short.temperature, Some(0.2));

    // Anthropic Messages rejects sampling outright, so a route without
    // advertised efforts must not carry the refinement temperature either.
    let anthropic_short = refinement_request(
        &SamplingRoute { drops_sampling: true },
        "Review the parser without edits",
        "plain",
        &[],
        0.2,
    );
    assert_eq!(anthropic_short.temperature, None);
}

/// Route with the default (sampling-accepting) policy.
struct PlainRoute;

#[async_trait::async_trait]
impl vtcode_core::llm::provider::LLMProvider for PlainRoute {
    fn name(&self) -> &str {
        "plain-route"
    }

    async fn generate(
        &self,
        _request: vtcode_core::llm::provider::LLMRequest,
    ) -> Result<vtcode_core::llm::provider::LLMResponse, vtcode_core::llm::provider::LLMError> {
        Err(vtcode_core::llm::provider::LLMError::Provider { message: "test route".to_string(), metadata: None })
    }

    fn supported_models(&self) -> Vec<String> {
        Vec::new()
    }

    fn validate_request(
        &self,
        _request: &vtcode_core::llm::provider::LLMRequest,
    ) -> Result<(), vtcode_core::llm::provider::LLMError> {
        Ok(())
    }
}

#[test]
fn refinement_request_bounds_output_and_omits_unsupported_effort() {
    let short = refinement_request(&PlainRoute, "Review the parser without edits", "plain", &[], 0.2);
    let long = refinement_request(&PlainRoute, &"parser context ".repeat(10_000), "reasoning", &["high"], 0.4);
    assert!(short.max_tokens.is_some_and(|tokens| (2048..8192).contains(&tokens)));
    assert_eq!(long.max_tokens, Some(8192));
    assert_eq!(short.reasoning_effort, None);
    assert_eq!(long.reasoning_effort, None);
    assert_eq!(short.temperature, Some(0.2));
    assert_eq!(long.temperature, None);
}

#[test]
fn accepted_refinement_rejects_incomplete_or_tool_call_responses() {
    let raw = "Review parser errors without changing files";
    let complete = uni::LLMResponse {
        content: Some(raw.to_string()),
        finish_reason: uni::FinishReason::Stop,
        ..Default::default()
    };
    assert_eq!(accepted_refinement(raw, complete.clone()), Some(raw.to_string()));
    for finish_reason in [uni::FinishReason::Length, uni::FinishReason::ToolCalls] {
        assert_eq!(accepted_refinement(raw, uni::LLMResponse { finish_reason, ..complete.clone() }), None);
    }
    assert_eq!(accepted_refinement(raw, uni::LLMResponse { content: None, ..complete }), None);
}

// Vibe coding tests
