use std::ffi::OsString;

use vtcode_commons::provider::ExternalAcpPresetId;

use super::{PresetSpec, PresetStatus, SpawnOptions, derive_spawn_args};

fn args(spec: &PresetSpec, options: SpawnOptions<'_>) -> Vec<String> {
    derive_spawn_args(spec, &options)
}

#[test]
fn external_acp_every_preset_id_has_a_matching_table_entry() {
    for id in ExternalAcpPresetId::ALL {
        assert_eq!(PresetSpec::for_id(id).id, id);
    }
}

#[test]
fn external_acp_spike_verified_presets_are_supported_and_others_deferred() {
    let supported: Vec<_> = ExternalAcpPresetId::ALL
        .into_iter()
        .filter(|id| PresetSpec::for_id(*id).status == PresetStatus::Supported)
        .collect();
    assert_eq!(supported, [ExternalAcpPresetId::Antigravity, ExternalAcpPresetId::CopilotCli]);
}

#[test]
fn external_acp_default_args_without_derived_flags() {
    let antigravity = PresetSpec::for_id(ExternalAcpPresetId::Antigravity);
    assert_eq!(args(antigravity, SpawnOptions::default()), ["acp"]);
    let copilot = PresetSpec::for_id(ExternalAcpPresetId::CopilotCli);
    assert_eq!(args(copilot, SpawnOptions::default()), ["--acp", "--stdio"]);
}

#[test]
fn external_acp_copilot_derives_sandbox_model_and_effort_in_order() {
    let copilot = PresetSpec::for_id(ExternalAcpPresetId::CopilotCli);
    let derived = args(
        copilot,
        SpawnOptions {
            sandbox: true,
            model: Some("gpt-5.6-sol"),
            reasoning_effort: Some("high"),
            has_http_mcp: true,
            ..SpawnOptions::default()
        },
    );
    // Copilot has no session-isolation flag, so HTTP MCP adds nothing.
    assert_eq!(
        derived,
        [
            "--acp",
            "--stdio",
            "--sandbox",
            "--model",
            "gpt-5.6-sol",
            "--reasoning-effort",
            "high"
        ]
    );
}

#[test]
fn external_acp_antigravity_isolates_sessions_only_with_http_mcp() {
    let antigravity = PresetSpec::for_id(ExternalAcpPresetId::Antigravity);
    let with_http = args(antigravity, SpawnOptions { has_http_mcp: true, ..SpawnOptions::default() });
    assert_eq!(with_http, ["acp", "--process-per-session"]);
    let without_http = args(antigravity, SpawnOptions { has_http_mcp: false, ..SpawnOptions::default() });
    assert_eq!(without_http, ["acp"]);
    // Antigravity selects models through session config options, never flags.
    let with_model = args(
        antigravity,
        SpawnOptions {
            model: Some("gemini-4-hydrogen"),
            reasoning_effort: Some("high"),
            ..SpawnOptions::default()
        },
    );
    assert_eq!(with_model, ["acp"]);
}

#[test]
fn external_acp_user_args_replace_defaults_and_win_over_derived_flags() {
    let copilot = PresetSpec::for_id(ExternalAcpPresetId::CopilotCli);
    let user = vec![
        "--acp".to_string(),
        "--stdio".to_string(),
        "--model=claude-sonnet".to_string(),
    ];
    let derived = args(
        copilot,
        SpawnOptions {
            args_override: Some(&user),
            model: Some("gpt-5.6-sol"),
            sandbox: true,
            ..SpawnOptions::default()
        },
    );
    assert_eq!(derived, ["--acp", "--stdio", "--model=claude-sonnet", "--sandbox"]);
}

#[test]
fn external_acp_gemini_derives_model_but_never_effort() {
    let gemini = PresetSpec::for_id(ExternalAcpPresetId::GeminiCli);
    let derived = args(
        gemini,
        SpawnOptions {
            model: Some("gemini-3-pro"),
            reasoning_effort: Some("high"),
            ..SpawnOptions::default()
        },
    );
    assert_eq!(derived, ["--acp", "--model", "gemini-3-pro"]);
    assert_eq!(args(gemini, SpawnOptions::default()), ["--acp"]);
}

#[test]
fn external_acp_blank_model_and_effort_add_no_flags() {
    let copilot = PresetSpec::for_id(ExternalAcpPresetId::CopilotCli);
    let derived = args(
        copilot,
        SpawnOptions {
            model: Some("  "),
            reasoning_effort: Some(""),
            ..SpawnOptions::default()
        },
    );
    assert_eq!(derived, ["--acp", "--stdio"]);
}

#[test]
fn external_acp_only_gemini_advertises_the_filesystem_proxy() {
    for id in ExternalAcpPresetId::ALL {
        let caps = PresetSpec::for_id(id).client_capabilities();
        let expected = id == ExternalAcpPresetId::GeminiCli;
        assert_eq!(caps.fs.read_text_file, expected, "{id}");
        assert_eq!(caps.fs.write_text_file, expected, "{id}");
        assert!(!caps.terminal, "{id} must not advertise terminal");
        assert!(caps.elicitation.is_none(), "{id} must not advertise elicitation");
        assert!(caps.plan.is_none(), "{id} must not advertise plan");
    }
}

fn pairs(names: &[&str]) -> Vec<(OsString, OsString)> {
    names
        .iter()
        .map(|name| (OsString::from(name), OsString::from(format!("value-of-{name}"))))
        .collect()
}

fn names(env: &[(OsString, OsString)]) -> Vec<String> {
    env.iter().map(|(name, _)| name.to_string_lossy().into_owned()).collect()
}

#[test]
fn external_acp_child_env_scrubs_foreign_credentials_and_keeps_declared_ones() {
    let parent = pairs(&[
        "PATH",
        "LC_ALL",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GITHUB_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "GEMINI_API_KEY",
        "COPILOT_PROVIDER_BASE_URL",
        "COPILOT_GITHUB_TOKEN",
        "LD_PRELOAD",
        "NODE_OPTIONS",
    ]);

    let antigravity = PresetSpec::for_id(ExternalAcpPresetId::Antigravity).child_env(parent.clone());
    assert_eq!(names(&antigravity), ["PATH", "LC_ALL", "GEMINI_API_KEY"]);

    let copilot = PresetSpec::for_id(ExternalAcpPresetId::CopilotCli).child_env(parent.clone());
    assert_eq!(names(&copilot), ["PATH", "LC_ALL", "COPILOT_PROVIDER_BASE_URL", "COPILOT_GITHUB_TOKEN"]);

    let claude = PresetSpec::for_id(ExternalAcpPresetId::ClaudeCode).child_env(parent);
    assert_eq!(names(&claude), ["PATH", "LC_ALL", "ANTHROPIC_API_KEY"]);
    // Values pass through untouched.
    assert_eq!(claude[2].1, OsString::from("value-of-ANTHROPIC_API_KEY"));
}

#[test]
fn external_acp_env_prefix_requires_a_suffix_and_exact_case_on_unix() {
    let copilot = PresetSpec::for_id(ExternalAcpPresetId::CopilotCli);
    assert!(!copilot.allows_env("COPILOT_PROVIDER_".as_ref()));
    assert!(!copilot.allows_env("LC_".as_ref()));
    assert!(copilot.allows_env("COPILOT_PROVIDER_API_KEY".as_ref()));
    if cfg!(not(windows)) {
        assert!(!copilot.allows_env("path".as_ref()));
        assert!(!copilot.allows_env("copilot_provider_api_key".as_ref()));
    }
}

#[test]
fn external_acp_sandbox_request_is_flagged_or_explained_never_dropped_silently() {
    for id in ExternalAcpPresetId::ALL {
        let spec = PresetSpec::for_id(id);
        let derived = args(spec, SpawnOptions { sandbox: true, ..SpawnOptions::default() });
        let passes_flag = spec.sandbox_flag.is_some_and(|flag| derived.iter().any(|arg| arg == flag));
        let notice = spec.sandbox_notice(true);
        assert!(passes_flag != notice.is_some(), "{id}: exactly one of flag or notice");
        assert!(spec.sandbox_notice(false).is_none(), "{id}: no notice when sandbox is off");
    }
    // Gemini CLI's sandbox swallows the ACP stream (it reads stdin to EOF).
    let gemini = PresetSpec::for_id(ExternalAcpPresetId::GeminiCli);
    let derived = args(gemini, SpawnOptions { sandbox: true, ..SpawnOptions::default() });
    assert_eq!(derived, ["--acp"]);
    let notice = gemini.sandbox_notice(true).expect("gemini explains the missing sandbox");
    assert!(notice.starts_with("Gemini CLI has no sandbox"), "{notice}");
    assert!(
        PresetSpec::for_id(ExternalAcpPresetId::Antigravity)
            .sandbox_notice(true)
            .is_none()
    );
}
