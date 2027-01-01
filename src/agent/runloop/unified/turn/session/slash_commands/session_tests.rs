//! Slash commands run against a whole test session.

use super::SlashCommandControl;
use super::planning::set_planning;
use super::{handle_manage_skills, handle_run_instruction_audit};
use crate::agent::runloop::slash_commands::PlanAction;
use crate::agent::runloop::unified::palettes::ActivePalette;
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::turn_processing::test_support::TestTurnProcessingBacking;
use std::time::Duration;
use tokio::time::timeout;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::llm::provider as uni;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;

const TEST_TIMEOUT: Duration = Duration::from_secs(10);

struct Harness {
    backing: TestTurnProcessingBacking,
}

impl Harness {
    async fn new() -> Self {
        Self { backing: TestTurnProcessingBacking::new().await }
    }

    fn session(&mut self) -> &mut Session<'static> {
        &mut self.backing.session
    }

    fn palette_state(&self) -> &Option<ActivePalette> {
        &self.backing.session.palette_state
    }
}

async fn expect_continue(
    outcome: Result<Result<SlashCommandControl, anyhow::Error>, tokio::time::error::Elapsed>,
    what: &str,
) {
    let control = outcome
        .unwrap_or_else(|_| panic!("{what} must not wait on a modal"))
        .expect(what);
    assert!(matches!(control, SlashCommandControl::Continue), "{what} must continue");
}

#[tokio::test]
async fn explicit_plan_on_promotes_existing_suggested_planning() {
    use vtcode_core::core::interfaces::session::PlanningEntrySource;

    let mut harness = Harness::new().await;
    harness.backing.enable_planning();
    harness.session().plan_session.enter(PlanningEntrySource::AgentSuggestion);
    assert!(!harness.session().plan_session.requires_explicit_plan_approval());

    expect_continue(timeout(TEST_TIMEOUT, set_planning(harness.session(), true, true)).await, "explicit plan on").await;
    assert!(harness.session().plan_session.requires_explicit_plan_approval());
}

#[tokio::test]
async fn plan_task_is_not_an_approval() {
    let mut harness = Harness::new().await;
    harness.backing.enable_planning();
    let event_path = harness.backing.enable_harness_emitter();
    harness.backing.persist_plan_for_test(
        "## Summary\nRepair the parser.\n## Implementation Steps\n1. Validate input -> files: [src/parser.rs] -> verify: [cargo check --locked]\n## Test Cases and Validation\n- cargo check --locked exits 0.\n## Assumptions and Defaults\n- Preserve the API.",
    ).await;
    harness.session().plan_session.recovery.research_closed = true;
    harness.session().plan_session.recovery.outcome =
        vtcode_core::exec::events::planning::PlanningOutcome::AwaitingInput;
    harness.session().plan_session.recovery.best_draft = Some("old draft".to_owned());
    harness
        .session()
        .plan_session
        .set_previous_primary_agent(Some("build".to_owned()));
    harness
        .session()
        .runtime
        .state
        .messages_mut()
        .push(uni::Message::system("Planning recovery: old directive".to_owned()));
    let control = super::handle_outcome(
        super::SlashCommandOutcome::Plan(PlanAction::Start {
            prompt: Some("review how users approve requests".to_owned()),
        }),
        harness.session(),
    )
    .await
    .expect("plan task");
    assert!(matches!(control, SlashCommandControl::SubmitPrompt(_)));
    assert!(!harness.session().plan_session.recovery.research_closed);
    assert!(harness.session().plan_session.recovery.best_draft.is_none());
    assert_eq!(harness.session().plan_session.restore_agent_after_planning(), Some("build"));
    assert!(harness.session().runtime.state.messages.is_empty());
    assert!(
        harness
            .session()
            .tool_registry
            .planning_workflow_state()
            .get_plan_file()
            .is_none()
    );
    let events = std::fs::read_to_string(event_path).expect("planning checkpoint");
    assert!(events.contains("planning-recovery"));
    assert!(!events.contains("old draft"));
    harness.session().plan_session.recovery.outcome =
        vtcode_core::exec::events::planning::PlanningOutcome::AwaitingApproval;
    harness.session().plan_session.begin_explicit_recovery_cycle_for_user_input();
    assert!(harness.session().plan_session.take_recovery_input_pending());
}

#[tokio::test]
async fn skills_doctor_renders_a_populated_report() {
    use crate::agent::runloop::SkillCommandAction;

    let mut harness = Harness::new().await;
    {
        let ctx = harness.session();
        let usage = ctx.tool_registry.skill_usage();
        usage.record_activated("drill", vtcode_core::skills::types::SkillVariety::AgentSkill);
        usage.record_run("drill", Duration::from_millis(42), true);
    }
    expect_continue(
        timeout(TEST_TIMEOUT, handle_manage_skills(harness.session(), SkillCommandAction::Doctor)).await,
        "/skills doctor",
    )
    .await;
    assert!(harness.palette_state().is_none(), "/skills doctor must not park modal state");
}

#[tokio::test]
async fn doctor_prompt_audit_renders_without_waiting() {
    let mut harness = Harness::new().await;
    expect_continue(
        timeout(TEST_TIMEOUT, handle_run_instruction_audit(harness.session())).await,
        "/doctor prompt-audit",
    )
    .await;
    assert!(harness.palette_state().is_none(), "/doctor prompt-audit must not park modal state");
}

#[tokio::test]
async fn settings_secrets_slash_routes_share_palette_and_refuse_conflicts() {
    use super::route_outcome;
    use crate::agent::runloop::slash_commands::handle_slash_command;
    use crate::agent::runloop::unified::settings_interactive::secrets::SECRETS_VIEW;
    use vtcode_ui::tui::app::{InlineCommand, InlineHandle, TransientRequest};

    let mut harness = Harness::new().await;
    let workspace = tempfile::tempdir().expect("temporary workspace");
    harness.session().config.workspace = workspace.path().to_path_buf();

    let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
    harness.session().renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(tx), Default::default());
    for command in ["secret", "config secrets"] {
        harness.session().palette_state = Some(ActivePalette::Mode);
        let outcome = handle_slash_command(command, &mut harness.session().renderer, workspace.path())
            .await
            .unwrap();
        route_outcome(outcome, harness.session()).await.unwrap();
        assert!(matches!(harness.palette_state(), Some(ActivePalette::Mode)));
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|cmd| matches!(cmd, InlineCommand::ShowTransient { .. }))
        );

        harness.session().palette_state = None;
        let outcome = handle_slash_command(command, &mut harness.session().renderer, workspace.path())
            .await
            .unwrap();
        route_outcome(outcome, harness.session()).await.unwrap();
        assert!(matches!(harness.palette_state(), Some(ActivePalette::Settings { state, .. })
            if state.view_path.as_deref() == Some(SECRETS_VIEW)));
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(cmd,
            InlineCommand::ShowTransient { request } if matches!(request.as_ref(), TransientRequest::List(list)
                if list.search.as_ref().is_some_and(|search| search.fuzzy)
                    && list.items.iter().any(|item| item.title == "Migrate .env keys")))));
    }
}

#[tokio::test]
#[serial_test::serial]
async fn secret_migration_and_deletion_refresh_the_active_credential() {
    use super::secrets::{SecretTarget, clear_secret_core, migrate_env_core};
    use vtcode_auth::AuthCredentialsStoreMode;
    use vtcode_commons::ui_protocol::InlineTone;
    use vtcode_config::api_keys::load_stored_credential_with_mode;

    const ENV_KEY: &str = "VTCODE_TEST_ACTIVE_PROVIDER_KEY";
    const MIGRATED_KEY: &str = "disposable-migration-fixture";
    const FALLBACK_KEY: &str = "disposable-workspace-fallback";
    let mut harness = Harness::new().await;
    let workspace = tempfile::tempdir().expect("temporary workspace");
    let env = vtcode_commons::env_lock::lock();
    let previous_config = std::env::var_os("VTCODE_CONFIG");
    let previous_key = std::env::var_os(ENV_KEY);
    env.set_var("VTCODE_CONFIG", workspace.path().join("storage"));
    env.remove_var(ENV_KEY);

    let ctx = harness.session();
    ctx.config.workspace = workspace.path().to_path_buf();
    ctx.config.provider = "gemini".to_string();
    ctx.config.api_key_env = ENV_KEY.to_string();
    let mut fixture = VTCodeConfig::default();
    fixture.agent.credential_storage_mode = AuthCredentialsStoreMode::File;
    fixture.custom_providers.push(vtcode_config::core::CustomProviderConfig {
        name: "migration-company".to_string(),
        display_name: "Migration Company".to_string(),
        base_url: "https://example.invalid/v1".to_string(),
        api_key_env: ENV_KEY.to_string(),
        ..Default::default()
    });
    let targets = [
        SecretTarget::resolve_name(Some(&fixture), "gemini", Some(ENV_KEY)).unwrap(),
        SecretTarget::resolve_name(Some(&fixture), "migration-company", None).unwrap(),
    ];
    let dotenv = workspace.path().join(".env");
    std::fs::write(&dotenv, format!("{ENV_KEY}={MIGRATED_KEY}\nPRESERVE_ME=hello\n")).unwrap();
    let status = migrate_env_core(&targets, ctx.config, Some(&fixture), &mut ctx.provider_client);
    assert_eq!(status.tone, InlineTone::Success);
    assert!(status.message.contains("Migration Company") && !status.message.contains(MIGRATED_KEY));
    assert_eq!(std::fs::read_to_string(&dotenv).unwrap(), "PRESERVE_ME=hello\n");
    for provider in ["gemini", "migration-company"] {
        let stored = load_stored_credential_with_mode(provider, ENV_KEY, AuthCredentialsStoreMode::File).unwrap();
        assert!(stored.as_deref() == Some(MIGRATED_KEY), "migration failed storage read-back for {provider}");
    }
    assert!(ctx.config.api_key == MIGRATED_KEY, "migration retained the old runtime key");
    assert_eq!(ctx.provider_client.name(), "gemini");

    std::fs::write(&dotenv, format!("{ENV_KEY}={FALLBACK_KEY}\n")).unwrap();
    let status =
        clear_secret_core(&targets[0], "confirm", ctx.config, Some(&fixture), &mut ctx.provider_client).unwrap();
    assert_eq!(status.tone, InlineTone::Success);
    assert!(status.message.contains("Workspace .env") && !status.message.contains(FALLBACK_KEY));
    assert!(ctx.config.api_key == FALLBACK_KEY, "deletion did not install the workspace fallback");
    assert!(
        load_stored_credential_with_mode("gemini", ENV_KEY, AuthCredentialsStoreMode::File)
            .unwrap()
            .is_none()
    );

    // If read-back or construction fails the store can succeed, but the
    // runtime must retain both the previous client and its matching key.
    ctx.config.provider = "migration-company".to_string();
    let previous_client = std::ptr::from_ref(ctx.provider_client.as_ref());
    let status = super::secrets::store_secret_core(
        &targets[1],
        MIGRATED_KEY,
        ctx.config,
        Some(&fixture),
        &mut ctx.provider_client,
    )
    .unwrap();
    assert_eq!(status.tone, InlineTone::Warning);
    assert!(status.message.contains("Restart"));
    assert!(ctx.config.api_key == FALLBACK_KEY);
    assert!(std::ptr::eq(previous_client, ctx.provider_client.as_ref()));

    env.restore_var(ENV_KEY, previous_key);
    env.restore_var("VTCODE_CONFIG", previous_config);
}

/// The permission snapshot in the config is read before the active agent's, so
/// every way to switch agents must replace it.
#[tokio::test]
async fn every_agent_switch_replaces_the_permission_snapshot() {
    use crate::agent::runloop::unified::turn::primary_agent_switch::select_primary_agent;

    fn assert_snapshot(s: &Session<'_>, agent: &str) {
        let active = s.active_primary_agent.active();
        assert_eq!(active.name(), agent);
        let snapshot = s.vt_cfg.as_ref().and_then(|cfg| cfg.runtime_agent_permissions.as_ref());
        assert_eq!(snapshot, Some(&active.permissions), "{agent} runs with another agent's permissions");
    }

    let mut harness = Harness::new().await;
    let s = harness.session();
    *s.vt_cfg = Some(VTCodeConfig::default());
    select_primary_agent(s, Some("build")).await.expect("select build");
    assert_snapshot(s, "build");
    let build = s.active_primary_agent.active().permissions.clone();

    set_planning(s, true, true).await.expect("/plan on");
    assert_snapshot(s, "plan");
    assert_ne!(s.active_primary_agent.active().permissions, build);

    set_planning(s, false, false).await.expect("/plan off");
    assert_snapshot(s, "build");

    select_primary_agent(s, Some("duck")).await.expect("select duck");
    assert_snapshot(s, "duck");
}
