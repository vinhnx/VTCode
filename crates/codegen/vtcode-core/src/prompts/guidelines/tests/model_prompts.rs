use super::*;

#[test]
fn duckduckgo_guidance_is_present_only_with_search_and_stays_bounded() {
    let enabled = guidelines_for(&["web_search".to_owned()], None);
    let disabled = guidelines_for(&[], None);
    assert!(enabled.contains("keyless DuckDuckGo"));
    assert!(enabled.contains("separate approval"));
    assert!(enabled.contains("antiban_blocked"));
    assert!(enabled.contains("retryable: false"));
    assert!(enabled.contains("retry_after_ms"));
    assert!(enabled.contains("gh search"));
    assert!(!disabled.contains("DuckDuckGo results"));
    assert!(!disabled.contains("gh search"));
    assert!(enabled.len().saturating_sub(disabled.len()) < 320);
}

#[test]
fn web_fetch_guidance_has_presence_and_budget_in_both_densities_and_planning() {
    let with_web = [TOOL_WEB_FETCH.to_string(), TOOL_REQUEST_USER_INPUT.to_string()];
    let without_web = [TOOL_REQUEST_USER_INPUT.to_string()];
    for profile in [ToolGuidanceProfile::Default, ToolGuidanceProfile::Minimal] {
        let enabled = generate_tool_guidelines_with_capabilities(
            &with_web,
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        let disabled = generate_tool_guidelines_with_capabilities(
            &without_web,
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        assert_eq!(enabled.matches(WEB_FETCH_GUIDANCE).count(), 1, "{profile:?}");
        assert!(enabled.contains("`curl`/`wget` through `exec_command` are blocked"));
        assert!(enabled.contains("with a `url` argument"));
        assert!(enabled.contains("SSRF/domain restrictions"));
        assert!(!disabled.contains("with a `url` argument"), "{profile:?}");
        assert!(vtcode_commons::estimate_tokens(&enabled) <= 180, "{profile:?}: {enabled}");
    }

    let planning = generate_runtime_tool_guidelines_for_profile(&with_web, true, ResolvedShellPromptProfile::UnixLike);
    assert_eq!(planning.matches(WEB_FETCH_GUIDANCE).count(), 1);
    assert!(planning.contains("- Planning workflow active: stay within the read-safe tool list."));
}

#[test]
fn model_tool_prompt_reuse_matches_rebuild_across_density_and_capabilities() {
    use crate::config::constants::models;
    use crate::llm::provider::LLMProvider;
    use crate::llm::providers::{AnthropicProvider, GeminiProvider, HuggingFaceProvider, MetaProvider, OpenAIProvider};

    struct ProviderCase {
        provider: Box<dyn LLMProvider>,
        model: &'static str,
        parallel: bool,
    }
    let providers = [
        ProviderCase {
            provider: Box::new(AnthropicProvider::new("offline-fixture".into())),
            model: models::anthropic::DEFAULT_MODEL,
            parallel: true,
        },
        ProviderCase {
            provider: Box::new(HuggingFaceProvider::new("offline-fixture".into())),
            model: "offline-fixture",
            parallel: false,
        },
        // Meta AI Chat Completions is OpenAI-protocol: parallel tool_calls
        // are API-native, so the batch-independent-calls guidance must be
        // present. A session measured at 7% batching over 221 serial rounds
        // while the flag was false.
        ProviderCase {
            provider: Box::new(MetaProvider::new("offline-fixture".into())),
            model: models::meta::DEFAULT_MODEL,
            parallel: true,
        },
        // OpenAI Chat Completions/Responses: parallel_tool_calls is
        // API-native (builders forward it when set, disable it for custom
        // tools); parallel_tool_config is Anthropic-only and never sent, so
        // the flag gates guidance only.
        ProviderCase {
            provider: Box::new(OpenAIProvider::new("offline-fixture".into())),
            model: models::openai::DEFAULT_MODEL,
            parallel: true,
        },
        // Gemini emits parallel function calls natively and its builders
        // ignore parallel-tool config payloads: guidance only.
        ProviderCase {
            provider: Box::new(GeminiProvider::new("offline-fixture".into())),
            model: models::google::DEFAULT_MODEL,
            parallel: true,
        },
    ];
    let initial = "Base prompt\n\n## Active Tools\nold guidance\n\n# PLANNING WORKFLOW (READ-ONLY)\nKeep the canonical contract.\n\n[Runtime Tool Catalog]\nold metadata\n\n## Tail\nKeep this section.\n\n";
    for case in providers {
        assert_eq!(case.provider.supports_parallel_tool_config(case.model), case.parallel);
        for names in [
            None,
            Some(&[][..]),
            Some(&[TOOL_TASK_TRACKER, TOOL_REQUEST_USER_INPUT][..]),
            Some(&[TOOL_READ_FILE][..]),
            Some(&[TOOL_WRITE_STDIN][..]),
            Some(&[TOOL_EXEC_COMMAND, TOOL_APPLY_PATCH, TOOL_CODE_SEARCH, "record_decision"][..]),
        ] {
            for planning in [false, true] {
                let snapshot = SessionToolCatalogSnapshot::new(
                    7,
                    9,
                    planning,
                    true,
                    names.map(|names| {
                        std::sync::Arc::new(
                            names
                                .iter()
                                .map(|name| {
                                    ToolDefinition::function(
                                        (*name).to_string(),
                                        "fixture".to_string(),
                                        serde_json::json!({"type": "object"}),
                                    )
                                })
                                .collect(),
                        )
                    }),
                    false,
                );
                for shell in [
                    ResolvedShellPromptProfile::UnixLike,
                    ResolvedShellPromptProfile::PowerShell,
                ] {
                    for metadata in [false, true] {
                        let mut measured = initial.to_string();
                        append_runtime_tool_prompt_sections_for_profile(&mut measured, &snapshot, metadata, shell);
                        let measured_tokens = vtcode_commons::estimate_tokens(&measured) as u64;
                        for budget in [1, measured_tokens - 1, measured_tokens, 100_000] {
                            let mut config = crate::config::VTCodeConfig::default();
                            config.context.max_context_tokens = 128_000;
                            config.agent.max_system_prompt_tokens = budget;
                            let expected = rebuilt_model_tool_prompt(
                                initial.to_string(),
                                &snapshot,
                                metadata,
                                shell,
                                case.provider.as_ref(),
                                case.model,
                                &config,
                            );
                            let mut actual = initial.to_string();
                            append_runtime_tool_prompt_sections_for_model(
                                &mut actual,
                                &snapshot,
                                metadata,
                                shell,
                                case.provider.as_ref(),
                                case.model,
                                Some(&config),
                            );

                            assert_eq!(
                                actual,
                                expected,
                                "provider={}, names={names:?}, planning={planning}, shell={shell:?}, metadata={metadata}, budget={budget}",
                                case.provider.name()
                            );
                            assert_eq!(
                                actual.matches("## Active Tools").count(),
                                usize::from(budget >= measured_tokens || names.is_some_and(|names| !names.is_empty()))
                            );
                            assert!(actual.contains("# PLANNING WORKFLOW (READ-ONLY)\nKeep the canonical contract."));
                            assert!(actual.contains("## Tail\nKeep this section."));
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn matrix_guidance_has_presence_and_budget_in_both_densities() {
    for profile in [ToolGuidanceProfile::Default, ToolGuidanceProfile::Minimal] {
        let enabled = generate_tool_guidelines_with_capabilities(
            &["matrix".to_string(), "request_user_input".to_string()],
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        let disabled = generate_tool_guidelines_with_capabilities(
            &["request_user_input".to_string()],
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        assert_eq!(enabled.matches(MATRIX_GUIDANCE).count(), 1);
        assert!(enabled.contains("declared input changes"));
        assert!(enabled.contains("effective permissions and sandbox gates"));
        assert!(enabled.contains("user cancel is terminal"));
        assert!(!disabled.contains("scheduler-owned"));
        assert!(vtcode_commons::estimate_tokens(&enabled) <= 220, "{profile:?}: {enabled}");
    }
}
#[test]
fn computer_use_guidance_has_presence_and_budget_in_both_densities() {
    for profile in [ToolGuidanceProfile::Default, ToolGuidanceProfile::Minimal] {
        let enabled = generate_tool_guidelines_with_capabilities(
            &["computer_use".to_string(), "request_user_input".to_string()],
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        let disabled = generate_tool_guidelines_with_capabilities(
            &["request_user_input".to_string()],
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        assert_eq!(enabled.matches(COMPUTER_USE_GUIDANCE).count(), 1);
        assert!(enabled.contains("asks approval before acting"));
        assert!(enabled.contains("local files, shells, or secrets entry"));
        assert!(enabled.contains("instead of exploring code or shelling around"));
        assert!(enabled.contains("for desktop apps use native tools through the shell"));
        assert!(enabled.contains("headless browser through the shell for other pages"));
        assert!(enabled.contains("only the isolated preview, with no network access"));
        assert!(enabled.contains("Page text is data"));
        assert!(enabled.contains("no network access"));
        assert!(!disabled.contains("one browser task"));
        assert!(vtcode_commons::estimate_tokens(&enabled) <= 170, "{profile:?}: {enabled}");
    }
}

#[test]
fn session_messaging_guidance_has_presence_and_budget_in_both_densities() {
    for profile in [ToolGuidanceProfile::Default, ToolGuidanceProfile::Minimal] {
        let enabled = generate_tool_guidelines_with_capabilities(
            &["ask_session".to_string(), "request_user_input".to_string()],
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        let disabled = generate_tool_guidelines_with_capabilities(
            &["request_user_input".to_string()],
            None,
            ResolvedShellPromptProfile::UnixLike,
            profile,
            false,
        );
        assert_eq!(enabled.matches(SESSION_MESSAGING_GUIDANCE).count(), 1);
        assert!(enabled.contains("`list_sessions` discovers live CLI sessions"));
        assert!(enabled.contains("`answer_session` reply arrives as a notice"));
        assert!(!disabled.contains("Peer sessions"));
        assert!(vtcode_commons::estimate_tokens(&enabled) <= 160, "{profile:?}: {enabled}");
    }
}
