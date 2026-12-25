use super::*;
use std::fs;
use std::sync::Arc;
use vtcode_commons::reference::StaticWorkspacePaths;
use vtcode_config::defaults::{self, WorkspacePathsDefaults};
use vtcode_core::config::loader::VTCodeConfig;

fn with_hermetic_workspace<R>(
    user_toml: Option<&str>,
    workspace_toml: Option<&str>,
    action: impl FnOnce(&Path) -> R,
) -> R {
    let temp = assert_fs::TempDir::new().expect("workspace tempdir");
    let home_paths = match user_toml {
        Some(content) => {
            let home = temp.path().join("home");
            fs::create_dir_all(&home).expect("home dir");
            let file = home.join("vtcode.toml");
            fs::write(&file, content).expect("user config");
            vec![file]
        }
        None => Vec::new(),
    };
    if let Some(content) = workspace_toml {
        fs::write(temp.path().join("vtcode.toml"), content).expect("workspace config");
    }
    let paths = StaticWorkspacePaths::new(temp.path(), temp.path().join(".vtcode"));
    let provider = WorkspacePathsDefaults::new(Arc::new(paths)).with_home_paths(home_paths);
    defaults::provider::with_config_defaults_provider_for_test(Arc::new(provider), || action(temp.path()))
}

fn base_config() -> VTCodeConfig {
    VTCodeConfig::default()
}

#[test]
fn edit_startup_mode_keeps_permissions_config_shape() {
    let mut config = base_config();

    apply_selection(
        &mut config,
        "openai",
        "gpt-5.6-sol",
        "",
        ReasoningEffortLevel::None,
        false,
        DefaultPermissionMode::Ask,
        "build",
    );

    assert!(config.permissions.allow.is_empty());
    assert_eq!(config.default_primary_agent, "build");
}

#[test]
#[serial_test::serial]
fn setup_picks_a_theme_that_fits_the_terminal_and_keeps_a_recorded_one() {
    use vtcode_commons::ansi_capabilities::{ColorScheme, set_color_scheme_override};
    use vtcode_config::root::ColorSchemeMode;

    let theme_after_setup = |scheme, mode, recorded: Option<&str>| {
        let mut theme = String::new();
        let file = recorded.map(|theme| format!("agent.theme = '{theme}'\n"));
        with_hermetic_workspace(file.as_deref(), None, |workspace| {
            let mut config = base_config();
            config.ui.color_scheme_mode = mode;
            if let Some(recorded) = recorded {
                config.agent.theme = recorded.to_owned();
            }
            set_color_scheme_override(Some(scheme));
            apply_default_theme(workspace, &mut config);
            set_color_scheme_override(None);
            theme = config.agent.theme;
        });
        theme
    };

    use ColorScheme::{Dark, Light};
    assert_eq!(theme_after_setup(Light, ColorSchemeMode::Auto, None), "vitesse-light");
    assert_eq!(theme_after_setup(Dark, ColorSchemeMode::Auto, None), "noir");
    assert_eq!(theme_after_setup(Light, ColorSchemeMode::Dark, None), "noir");
    assert_eq!(theme_after_setup(Dark, ColorSchemeMode::Light, None), "vitesse-light");
    assert_eq!(theme_after_setup(Light, ColorSchemeMode::Auto, Some("noir")), "noir");
}

#[test]
fn first_run_selection_does_not_write_old_mode_fields() {
    let mut config = base_config();

    apply_selection(
        &mut config,
        "openai",
        "gpt-5.6-sol",
        "",
        ReasoningEffortLevel::None,
        false,
        DefaultPermissionMode::Ask,
        "build",
    );

    assert!(config.permissions.allow.is_empty());
    assert!(config.permissions.deny.is_empty());
    assert_eq!(config.default_primary_agent, "build");
    assert_eq!(config.permissions.default_mode, DefaultPermissionMode::Ask);
}

#[test]
fn first_run_selection_persists_permission_and_agent_choice() {
    let mut config = base_config();

    apply_selection(
        &mut config,
        "openai",
        "gpt-5.6-sol",
        "",
        ReasoningEffortLevel::None,
        false,
        DefaultPermissionMode::AutoApprove,
        "plan",
    );

    assert_eq!(config.permissions.default_mode, DefaultPermissionMode::AutoApprove);
    assert_eq!(config.default_primary_agent, "plan");
}

#[test]
fn persistent_memory_selection_persists_opt_in() {
    let mut config = base_config();

    apply_selection(
        &mut config,
        "openai",
        "gpt-5.6-sol",
        "",
        ReasoningEffortLevel::None,
        true,
        DefaultPermissionMode::Ask,
        "build",
    );

    assert!(config.features.memories);
    assert!(config.agent.persistent_memory.enabled);
}

#[test]
fn persistent_memory_selection_persists_opt_out() {
    let mut config = base_config();
    config.features.memories = true;
    config.agent.persistent_memory.enabled = true;

    apply_selection(
        &mut config,
        "openai",
        "gpt-5.6-sol",
        "",
        ReasoningEffortLevel::None,
        false,
        DefaultPermissionMode::Ask,
        "build",
    );

    assert!(!config.features.memories);
    assert!(!config.agent.persistent_memory.enabled);
}

fn test_summary(agent_name: &str, permission_mode: DefaultPermissionMode, consent: Option<bool>) -> String {
    let summary = SetupSummary {
        provider: Provider::OpenAI,
        model: "gpt-5.6-sol",
        lightweight_model: "",
        reasoning: ReasoningEffortLevel::None,
        persistent_memory_enabled: false,
        trust: WorkspaceTrustLevel::ToolsPolicy,
        permission_mode,
        agent_name,
        storage_mode: AuthCredentialsStoreMode::default(),
        bundled_skills_consent: consent,
    };
    setup_summary_lines(&summary)
        .into_iter()
        .map(|(_style, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn setup_summary_stays_focused_on_the_decisions() {
    let rendered = test_summary("build", DefaultPermissionMode::Ask, Some(true));

    assert!(rendered.contains("Setup complete"));
    assert!(rendered.contains("Primary agent: build"));
    assert!(rendered.contains("Permissions: Ask"));
    // Capability tips are delivered by the session's welcome layer, not
    // repeated as a wall of text after the wizard.
    assert!(!rendered.contains("`--full-auto` is separate"));
    assert!(!rendered.contains("What's available now"));
    assert!(!rendered.contains("Granular permissions"));
}

#[test]
fn setup_summary_reports_agent_and_permission_choices() {
    let rendered = test_summary("plan", DefaultPermissionMode::AutoApprove, Some(true));

    assert!(rendered.contains("Primary agent: plan"), "summary: {rendered}");
    assert!(rendered.contains("Permissions: Auto-approve"), "summary: {rendered}");
}

fn summary_with_consent(consent: Option<bool>) -> String {
    test_summary("build", DefaultPermissionMode::Ask, consent)
}

#[test]
fn setup_summary_reports_consent_state_and_mcp_disclosure() {
    let allowed = summary_with_consent(Some(true));
    assert!(allowed.contains("Bundled skills: allowed"), "summary: {allowed}");
    assert!(allowed.contains("never installed automatically"), "summary: {allowed}");

    let declined = summary_with_consent(Some(false));
    assert!(declined.contains("Bundled skills: declined"), "summary: {declined}");
    assert!(declined.contains("re-enable in /config"), "summary: {declined}");

    let unasked = summary_with_consent(None);
    assert!(unasked.contains("Bundled skills: not asked"), "summary: {unasked}");
    assert!(unasked.contains("staying uninstalled"), "summary: {unasked}");
}

#[test]
fn step_headers_number_all_interactive_prompts() {
    assert_eq!(step_header(1, SETUP_STEP_TITLES[0]), "Step 1 of 10 — Provider");
    assert_eq!(step_header(10, SETUP_STEP_TITLES[9]), "Step 10 of 10 — Bundled skills");
    assert_eq!(SETUP_STEP_TITLES.len(), 10);
}

#[test]
fn setup_interruption_is_recognised_for_prompt_aborts() {
    let error = super::super::first_run_prompts::interrupted_error();
    assert!(is_setup_interrupted(&error));
    assert!(!is_setup_interrupted(&anyhow::anyhow!("write failed")));
}

#[test]
#[serial_test::serial]
fn auto_setup_gate_ignores_user_layer_provider_choice() {
    with_hermetic_workspace(Some("agent.theme = 'catppuccin-latte'\n"), None, |workspace| {
        assert!(!workspace_setup_recorded(workspace), "a theme-only config must not disable first-run setup");
    });
    with_hermetic_workspace(Some("agent.provider = 'openai'\n"), None, |workspace| {
        assert!(
            !workspace_setup_recorded(workspace),
            "a user-layer choice is the fresh-workspace suggestion, not a suppressor"
        );
    });
    with_hermetic_workspace(None, Some("agent.provider = 'anthropic'\n"), |workspace| {
        assert!(workspace_setup_recorded(workspace), "an explicit workspace choice disables auto setup");
    });
}

#[test]
#[serial_test::serial]
fn suggested_model_preserves_a_recorded_route() {
    let user = "[agent]\nprovider = 'anthropic'\ndefault_model = 'custom-route/model'\n";
    with_hermetic_workspace(Some(user), None, |workspace| {
        let mut config = base_config();
        config.agent.provider = "anthropic".to_string();
        config.agent.default_model = "custom-route/model".to_string();
        assert_eq!(
            suggested_model(workspace, &config, Provider::Anthropic, false),
            "custom-route/model",
            "completing the wizard must not reset a recorded model to the flagship"
        );
        assert_eq!(
            suggested_model(workspace, &config, Provider::OpenAI, false),
            "gpt-6.3-astra",
            "a different provider still gets its own flagship suggestion"
        );
    });
    // No explicit model anywhere: the flagship is suggested even when the
    // effective struct-default model happens to name another route.
    with_hermetic_workspace(Some("[agent]\nprovider = 'anthropic'\n"), None, |workspace| {
        let mut config = base_config();
        config.agent.provider = "anthropic".to_string();
        config.agent.default_model = "custom-route/model".to_string();
        assert_eq!(
            suggested_model(workspace, &config, Provider::Anthropic, false),
            "claude-opus-5-6",
            "without an explicit recorded model, the current Opus flagship is suggested"
        );
        assert_eq!(
            suggested_model(workspace, &config, Provider::Anthropic, true),
            "custom-route/model",
            "keeping a custom provider always keeps its configured model"
        );
    });
}

#[test]
fn non_interactive_setup_never_weakens_persisted_defaults() {
    let mut ask = base_config();
    ask.permissions.default_mode = DefaultPermissionMode::Ask;
    assert_eq!(
        resolve_non_interactive_defaults(&ask),
        (WorkspaceTrustLevel::ToolsPolicy, DefaultPermissionMode::Ask)
    );

    let mut auto = base_config();
    auto.permissions.default_mode = DefaultPermissionMode::AutoApprove;
    assert_eq!(
        resolve_non_interactive_defaults(&auto),
        (WorkspaceTrustLevel::ToolsPolicy, DefaultPermissionMode::AutoApprove),
        "an already-approved user must not be downgraded either"
    );
}

#[test]
fn keeping_a_custom_provider_preserves_its_identity() {
    assert_eq!(resolve_provider_key(Provider::Anthropic, "my-local-gateway", true), "my-local-gateway");
    assert_eq!(
        resolve_provider_key(Provider::Anthropic, "my-local-gateway", false),
        Provider::Anthropic.to_string()
    );
}
