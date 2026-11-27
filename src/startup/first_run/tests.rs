use super::*;
use vtcode_core::config::loader::VTCodeConfig;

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
fn setup_summary_mentions_new_capabilities() {
    let rendered = test_summary("build", DefaultPermissionMode::Ask, Some(true));

    assert!(rendered.contains("`--full-auto` is separate"));
    assert!(rendered.contains("Persistent repository memory"));
    assert!(rendered.contains("Primary agent: build"));
    assert!(rendered.contains("Permissions: Ask"));
    assert!(rendered.contains("Subagents"));
    assert!(rendered.contains("Skills"));
    assert!(rendered.contains("lightweight model route"));
    assert!(rendered.contains("Granular permissions"));
    assert!(!rendered.contains("Startup mode"));
    assert!(!rendered.contains("permission mode"));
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
    assert_eq!(step_header(1, "Provider"), "Step 1 of 10 — Provider");
    assert_eq!(step_header(10, "Bundled skills"), "Step 10 of 10 — Bundled skills");
    assert_eq!(TOTAL_SETUP_STEPS, 10);
}

