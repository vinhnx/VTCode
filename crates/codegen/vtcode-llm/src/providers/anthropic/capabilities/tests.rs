use super::*;

#[test]
fn opus_5_5_runs_adaptive_thinking_always_on_with_medium_default() {
    let profile = claude_thinking_profile(models::anthropic::CLAUDE_OPUS_5_5, "").expect("opus 5.5 profile");
    assert!(profile.adaptive_only);
    assert_eq!(profile.default_effort, reasoning::MEDIUM);
    assert!(profile.supports_xhigh_effort);
    assert!(profile.supports_max_effort);
    assert!(adaptive_thinking_always_on(models::anthropic::CLAUDE_OPUS_5_5, ""));
    assert_eq!(default_effort_for_model(models::anthropic::CLAUDE_OPUS_5_5, ""), Some(reasoning::MEDIUM));
}

#[test]
fn sonnet_5_5_keeps_default_thinking_but_rejects_disabled() {
    // `claude-sonnet-5-5` contains `claude-sonnet-5`; the 5.5 profile must
    // win for the 5.5 id: `disabled` is a 400 there, `between_tools` is not.
    let profile = claude_thinking_profile(models::anthropic::CLAUDE_SONNET_5_5, "").expect("sonnet 5.5 profile");
    assert!(!profile.adaptive_only);
    assert!(profile.default_thinking_enabled);
    assert!(!profile.supports_manual_budget);
    assert!(profile.rejects_disabled_thinking);
    assert_eq!(profile.default_effort, reasoning::HIGH);
    assert!(profile.supports_task_budget);
    assert!(profile.rejects_forced_tool_choice);
    assert!(profile.supports_server_side_fallback);
    assert!(!adaptive_thinking_always_on(models::anthropic::CLAUDE_SONNET_5_5, ""));
    assert!(thinking_is_on(None, models::anthropic::CLAUDE_SONNET_5_5, ""));
    assert!(!thinking_is_on(Some(&ThinkingConfig::Disabled), models::anthropic::CLAUDE_SONNET_5_5, ""));
    assert!(!thinking_is_on(Some(&ThinkingConfig::BetweenTools), models::anthropic::CLAUDE_SONNET_5_5, ""));
}

#[test]
fn sonnet_5_profile_is_unchanged_by_sonnet_5_5() {
    let profile = claude_thinking_profile(models::anthropic::CLAUDE_SONNET_5, "").expect("sonnet 5 profile");
    assert!(!profile.adaptive_only);
    assert_eq!(profile.default_effort, reasoning::HIGH);
    assert!(!profile.rejects_disabled_thinking);
    assert!(!profile.rejects_forced_tool_choice);
}

#[test]
fn fable_5_2_profile_wins_over_the_fable_5_substring_offset() {
    // `claude-fable-5-2` contains `claude-fable-5` (`matches_model` uses
    // `contains`), so the 5.2 profile must be checked first. Fable 5.2
    // mirrors Fable 5.1's always-on adaptive thinking and `high` default,
    // and differs from Fable 5 by rejecting forced tool choice.
    let profile = claude_thinking_profile(models::anthropic::CLAUDE_FABLE_5_2, "").expect("fable 5.2 profile");
    assert!(profile.adaptive_only);
    assert_eq!(profile.default_effort, reasoning::HIGH);
    assert!(profile.rejects_forced_tool_choice);
    assert!(profile.supports_task_budget);
    assert!(profile.supports_server_side_fallback);
    assert_eq!(default_effort_for_model(models::anthropic::CLAUDE_FABLE_5_2, ""), Some(reasoning::HIGH));

    // The offset must not leak sideways: the 5 and 5.1 rows keep their own
    // profiles (5 allows forced tool choice, 5.1 rejects it).
    assert!(
        !claude_thinking_profile(models::anthropic::CLAUDE_FABLE_5, "")
            .expect("5")
            .rejects_forced_tool_choice
    );
    assert!(
        claude_thinking_profile(models::anthropic::CLAUDE_FABLE_5_1, "")
            .expect("5.1")
            .rejects_forced_tool_choice
    );
}

#[test]
fn opus_5_profile_is_unchanged_by_opus_5_5() {
    // `claude-opus-5-5` contains `claude-opus-5`; the 5 profile must still
    // resolve for the exact 5 id with its high default and opt-out support.
    let profile = claude_thinking_profile(models::anthropic::CLAUDE_OPUS_5, "").expect("opus 5 profile");
    assert!(!profile.adaptive_only);
    assert_eq!(profile.default_effort, reasoning::HIGH);
    assert!(!adaptive_thinking_always_on(models::anthropic::CLAUDE_OPUS_5, ""));
}

#[test]
fn claude_5_models_default_to_64k_max_tokens_regardless_of_thinking() {
    for model in [
        models::anthropic::CLAUDE_FABLE_5_2,
        models::anthropic::CLAUDE_FABLE_5_1,
        models::anthropic::CLAUDE_SONNET_5_5,
        models::anthropic::CLAUDE_SONNET_5,
        models::anthropic::CLAUDE_HAIKU_5_5,
        models::anthropic::CLAUDE_FABLE_5,
        models::anthropic::CLAUDE_OPUS_5_5,
        models::anthropic::CLAUDE_OPUS_5,
    ] {
        let profile = claude_thinking_profile(model, "").expect("claude 5.x profile");
        assert_eq!(profile.default_max_tokens, 64_000, "{model}");
        assert_eq!(default_max_tokens_for_model(model, "", true), 64_000, "{model}");
        assert_eq!(default_max_tokens_for_model(model, "", false), 64_000, "{model}");
    }
}

#[test]
fn forced_tool_choice_is_rejected_by_sonnet_5_5_opus_5_5_and_fable_5_1() {
    for model in [
        models::anthropic::CLAUDE_SONNET_5_5,
        models::anthropic::CLAUDE_OPUS_5_5,
        models::anthropic::CLAUDE_FABLE_5_1,
        models::anthropic::CLAUDE_FABLE_5_2,
    ] {
        assert!(rejects_forced_tool_choice(model, ""), "{model}");
    }
    for model in [
        models::anthropic::CLAUDE_SONNET_5,
        models::anthropic::CLAUDE_HAIKU_5_5,
        models::anthropic::CLAUDE_FABLE_5,
        models::anthropic::CLAUDE_OPUS_5,
        "claude-unlisted-model",
    ] {
        assert!(!rejects_forced_tool_choice(model, ""), "{model}");
    }
}

#[test]
fn haiku_5_5_runs_adaptive_thinking_with_medium_default_and_no_fallback() {
    let profile = claude_thinking_profile(models::anthropic::CLAUDE_HAIKU_5_5, "").expect("haiku 5.5 profile");
    assert!(!profile.adaptive_only);
    assert!(profile.default_thinking_enabled);
    assert!(!profile.supports_manual_budget);
    assert!(profile.supports_effort);
    assert_eq!(profile.default_effort, reasoning::MEDIUM);
    assert_eq!(default_effort_for_model(models::anthropic::CLAUDE_HAIKU_5_5, ""), Some(reasoning::MEDIUM));
    assert!(!profile.rejects_forced_tool_choice);
    assert!(!profile.supports_server_side_fallback);
    assert!(!profile.rejects_disabled_thinking);
    assert!(!adaptive_thinking_always_on(models::anthropic::CLAUDE_HAIKU_5_5, ""));
}

#[test]
fn omitted_thinking_follows_the_model_default() {
    assert!(thinking_is_on(None, models::anthropic::CLAUDE_OPUS_5_5, ""));
    assert!(!thinking_is_on(None, "claude-unlisted-model", ""));
    assert!(!thinking_is_on(Some(&ThinkingConfig::Disabled), models::anthropic::CLAUDE_SONNET_5, ""));
    assert!(thinking_is_on(Some(&ThinkingConfig::Adaptive { display: None }), "claude-unlisted-model", ""));
}

#[test]
fn unprofiled_models_keep_legacy_max_tokens_defaults() {
    assert_eq!(default_max_tokens_for_model("claude-unlisted-model", "", true), 16_000);
    assert_eq!(default_max_tokens_for_model("claude-unlisted-model", "", false), 4_096);
}

#[test]
fn empty_model_uses_the_default_model_max_tokens() {
    assert_eq!(default_max_tokens_for_model("", models::anthropic::CLAUDE_SONNET_5, false), 64_000);
}

#[test]
fn preserved_thinking_is_limited_to_prefix_bound_models() {
    for model in [
        models::anthropic::CLAUDE_SONNET_5_5,
        models::anthropic::CLAUDE_HAIKU_5_5,
        models::anthropic::CLAUDE_OPUS_5_5,
        models::anthropic::CLAUDE_FABLE_5_1,
        models::anthropic::CLAUDE_FABLE_5_2,
    ] {
        assert!(preserves_thinking_across_turns(model, ""), "{model}");
    }
    assert!(preserves_thinking_across_turns("", models::anthropic::CLAUDE_SONNET_5_5));
    for model in [
        models::anthropic::CLAUDE_SONNET_5,
        models::anthropic::CLAUDE_OPUS_5,
        models::anthropic::CLAUDE_FABLE_5,
    ] {
        assert!(!preserves_thinking_across_turns(model, ""), "{model}");
    }
}

#[test]
fn thinking_display_updates_support_and_default() {
    for model in [
        models::anthropic::CLAUDE_SONNET_5_5,
        models::anthropic::CLAUDE_OPUS_5_5,
        models::anthropic::CLAUDE_FABLE_5_2,
        models::anthropic::CLAUDE_FABLE_5_1,
        models::anthropic::CLAUDE_FABLE_5,
    ] {
        assert!(supports_thinking_display_updates(model, ""), "{model}");
    }
    for model in [models::anthropic::CLAUDE_OPUS_5, models::anthropic::CLAUDE_SONNET_5] {
        assert!(!supports_thinking_display_updates(model, ""), "{model}");
    }

    for model in [models::anthropic::CLAUDE_SONNET_5_5, models::anthropic::CLAUDE_OPUS_5_5] {
        assert_eq!(default_thinking_display(model, ""), Some(ThinkingDisplay::Updates), "{model}");
    }
    for model in [models::anthropic::CLAUDE_OPUS_5, models::anthropic::CLAUDE_SONNET_5] {
        assert_eq!(default_thinking_display(model, ""), None, "{model}");
    }
}

#[test]
fn claude_5_family_capabilities_cover_every_profiled_model() {
    for model in [
        models::anthropic::CLAUDE_SONNET_5_5,
        models::anthropic::CLAUDE_SONNET_5,
        models::anthropic::CLAUDE_HAIKU_5_5,
        models::anthropic::CLAUDE_FABLE_5,
        models::anthropic::CLAUDE_FABLE_5_1,
        models::anthropic::CLAUDE_FABLE_5_2,
        models::anthropic::CLAUDE_OPUS_5,
        models::anthropic::CLAUDE_OPUS_5_5,
    ] {
        assert!(claude_thinking_profile(model, "").is_some(), "{model}");
        assert_eq!(effective_context_size(model), 1_000_000, "{model}");
        assert!(supports_compaction(model), "{model}");
        assert!(rejects_sampling(model, ""), "{model}");
        assert!(supports_structured_output(model, ""), "{model}");
    }
    assert!(rejects_sampling("", models::anthropic::CLAUDE_OPUS_5_5));

    for model in [CLAUDE_OPUS_4_8, "claude-sonnet-4-5", models::minimax::MINIMAX_M3, ""] {
        assert_eq!(effective_context_size(model), 200_000, "{model}");
        assert!(!supports_compaction(model), "{model}");
        assert!(!rejects_sampling(model, ""), "{model}");
    }
    assert!(supports_structured_output("claude-sonnet-4-5", ""));
    assert!(supports_structured_output("claude-opus-4-5", ""));
    assert!(!supports_structured_output(models::minimax::MINIMAX_M3, ""));
}

#[test]
fn assistant_prefill_is_rejected_by_claude_4_6_and_later() {
    for model in [
        models::anthropic::CLAUDE_SONNET_5_5,
        models::anthropic::CLAUDE_SONNET_5,
        models::anthropic::CLAUDE_HAIKU_5_5,
        models::anthropic::CLAUDE_FABLE_5,
        models::anthropic::CLAUDE_FABLE_5_1,
        models::anthropic::CLAUDE_FABLE_5_2,
        models::anthropic::CLAUDE_OPUS_5,
        models::anthropic::CLAUDE_OPUS_5_5,
        CLAUDE_OPUS_4_8,
        "claude-opus-4-7",
        "claude-opus-4-6",
        "claude-sonnet-4-6",
        "claude-sonnet-4-6@20260101",
        "anthropic.claude-opus-4-6-v1:0",
        "claude-mythos-preview",
        "claude-unlisted-model",
    ] {
        assert!(!supports_assistant_prefill(model, ""), "{model}");
    }
    assert!(!supports_assistant_prefill("", models::anthropic::CLAUDE_OPUS_5_5));
}

#[test]
fn assistant_prefill_is_kept_for_older_claude_and_non_claude_backends() {
    for model in [
        "claude-haiku-4-5",
        "claude-sonnet-4-5-20250929",
        "claude-opus-4-1",
        "claude-sonnet-4-20250514",
        "claude-3-7-sonnet-20250219",
        "claude-2.1",
        models::minimax::MINIMAX_M3,
        "glm-4.6",
    ] {
        assert!(supports_assistant_prefill(model, ""), "{model}");
    }
}
