//! Answers to dialogs: plan approval, link guard, agent palette, and settings.

use std::sync::Arc;

use vtcode_auth::AuthCredentialsStoreMode;
use vtcode_config::api_keys::{CredentialSource, load_stored_credential_with_mode, resolve_credential_with_mode};
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::models::Provider;
use vtcode_tui_runtime::ui::theme;
use vtcode_ui::tui::app::{InlineListItem, ListOverlayRequest};

use super::*;
use crate::agent::runloop::unified::palettes::{ActivePalette, MODE_ACTION_PREFIX};
use crate::agent::runloop::unified::planning_workflow::{PlanExecutionContext, PlanExecutionTarget};
use crate::agent::runloop::unified::session_setup::{
    EditorOpenDispatcher, EditorOpenRequest, bounded_editor_open_requests,
};
use crate::agent::runloop::unified::settings_interactive::{
    ACTION_BACK, ACTION_CONFIGURE_EDITOR, ACTION_PREFIX_EDIT, create_settings_palette_state,
};
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;
use crate::agent::runloop::unified::url_guard::UrlGuardPrompt;

const CANCELLED: InlineEvent = InlineEvent::Transient(TransientEvent::Cancelled);

impl Idle {
    fn shown_list(&mut self) -> ListOverlayRequest {
        match self.shown() {
            Some(TransientRequest::List(list)) => list,
            other => panic!("expected a list, got {other:?}"),
        }
    }

    fn open_settings(&mut self, view: &str) {
        let mut state = create_settings_palette_state(&self.config.workspace, self.vt_cfg.as_ref()).expect("settings");
        // The session may use an override that the draft from disk lacks.
        state.draft = VTCodeConfig::default();
        state.view_path = Some(view.to_string());
        self.palette_state = Some(ActivePalette::Settings { state: Box::new(state), esc_armed: false });
    }

    async fn answer(&mut self, question: &str, value: &str) {
        let answer = InlineListSelection::RequestUserInputAnswer {
            question_id: question.to_string(),
            selected: Vec::new(),
            other: Some(value.to_string()),
        };
        let submission = TransientSubmission::Wizard(vec![answer]);
        self.absorb(InlineEvent::Transient(TransientEvent::Submitted(submission))).await;
    }
}

#[tokio::test]
async fn a_plan_answer_counts_once_while_the_plan_awaits_it() {
    let current = PlanExecutionTarget::build(PlanExecutionContext::Current, false);
    let fresh = PlanExecutionTarget::build(PlanExecutionContext::Fresh, false);
    let mut idle = Idle::new().await;
    for (selection, expected) in [
        (InlineListSelection::PlanApprovalExecute, current),
        (InlineListSelection::PlanApprovalFreshContext, fresh),
    ] {
        let stale = idle.select(selection.clone()).await;
        assert!(matches!(stale, InlineLoopAction::Continue), "no plan awaits an answer: {stale:?}");

        idle.plan_session
            .mark_plan_approval_pending("thread".to_string(), "turn".to_string());
        let action = idle.select(selection).await;
        assert!(
            matches!(action, InlineLoopAction::Outcome(InteractionOutcome::PlanApproved { target }) if target == expected),
            "{action:?}"
        );

        // To revise settles the request.
        let action = idle.select(InlineListSelection::PlanApprovalEditPlan).await;
        assert!(matches!(action, InlineLoopAction::Continue));
        assert!(!idle.plan_session.has_pending_plan_approval());
    }
}

#[tokio::test]
async fn opening_a_file_goes_to_the_editor_dispatcher() {
    let mut idle = Idle::new().await;
    let (sender, mut requests) = bounded_editor_open_requests();
    let dispatcher = Arc::new(EditorOpenDispatcher::default());
    dispatcher.set_sender(sender);
    idle.editor_open_dispatcher = dispatcher;

    idle.absorb(InlineEvent::OpenFileInEditor("/tmp/demo.rs".to_string())).await;
    let expected = EditorOpenRequest::from_raw_target("/tmp/demo.rs", &idle.config.workspace).expect("target");
    assert_eq!(requests.recv().await, Some(expected));
}

#[tokio::test]
async fn a_link_asks_first_and_denies_by_default() {
    let url = "https://example.com/docs";
    let mut idle = Idle::new().await;
    idle.absorb(InlineEvent::OpenUrl(url.to_string())).await;

    let prompt = UrlGuardPrompt::parse(url.to_string()).expect("prompt");
    let list = idle.shown_list();
    assert_eq!(list.title, "Open External Link");
    assert_eq!(list.selected, Some(prompt.default_selection()));
    assert_eq!(list.lines, prompt.lines());
    assert_eq!(titles(&list.items), ["Cancel", "Open in browser"]);
    assert!(matches!(idle.palette_state, Some(ActivePalette::UrlGuard { .. })));
}

#[tokio::test]
async fn an_insecure_link_carries_a_warning() {
    let mut idle = Idle::new().await;
    idle.absorb(InlineEvent::OpenUrl("http://example.com/docs".to_string())).await;
    assert!(idle.shown_list().lines.iter().any(|line| line.contains("Plain HTTP")));
}

#[tokio::test]
async fn cancelling_the_link_guard_restores_the_palette_under_it() {
    let mut idle = Idle::new().await;
    idle.palette_state = Some(ActivePalette::Theme {
        original_theme_id: theme::DEFAULT_THEME_ID.to_string(),
        original_diff_palette: Default::default(),
    });
    idle.absorb(InlineEvent::OpenUrl("https://example.com/docs".to_string())).await;
    assert_eq!(idle.shown_list().title, "Open External Link");

    idle.absorb(CANCELLED).await;
    assert_eq!(idle.shown_list().title, "Theme");
    assert!(matches!(idle.palette_state, Some(ActivePalette::Theme { .. })));
}

#[tokio::test]
async fn the_agent_palette_selects_an_agent() {
    let mut idle = Idle::new().await;
    idle.palette_state = Some(ActivePalette::Mode);
    idle.select_action(&format!("{MODE_ACTION_PREFIX}duck")).await;
    assert_eq!(idle.active_primary_agent.active().identity.name, "duck");
    assert!(idle.palette_state.is_none());
}

#[tokio::test]
async fn the_editor_row_of_the_settings_runs_the_config_command() {
    let mut idle = Idle::new().await;
    idle.open_settings("tools");
    let action = idle.select_action(ACTION_CONFIGURE_EDITOR).await;
    assert_eq!(submitted(action), "/config tools.editor");
    assert!(idle.palette_state.is_none());
}

#[tokio::test]
async fn a_text_setting_is_edited_in_a_wizard() {
    let mut idle = Idle::new().await;
    idle.open_settings("tools.editor");
    idle.select_action(&format!("{ACTION_PREFIX_EDIT}tools.editor.preferred_editor"))
        .await;
    let Some(TransientRequest::Wizard(wizard)) = idle.shown() else {
        panic!("expected the editor wizard");
    };
    assert_eq!(wizard.title, "Edit setting");
    assert_eq!(wizard.steps.len(), 1);
    assert_eq!(
        wizard.steps[0]
            .freeform
            .as_ref()
            .and_then(|freeform| freeform.default.as_deref()),
        Some("")
    );

    idle.answer("settings_value", "code --wait").await;
    assert!(idle.shown().is_some(), "the palette comes back");
    let Some(ActivePalette::Settings { state, .. }) = &idle.palette_state else {
        panic!("expected the settings palette");
    };
    assert!(state.pending_edit_path.is_none());
    assert_eq!(state.draft.tools.editor.preferred_editor, "code --wait");
}

fn titles(items: &[InlineListItem]) -> Vec<&str> {
    items.iter().map(|item| item.title.as_str()).collect()
}

fn item<'a>(items: &'a [InlineListItem], title: &str) -> &'a InlineListItem {
    items.iter().find(|item| item.title == title).expect("the row exists")
}

#[tokio::test]
#[serial_test::serial]
async fn secrets_are_stored_and_deleted_without_a_trace_in_the_session() {
    const PROVIDER: &str = "test-secret-company";
    const ENV_KEY: &str = "VTCODE_TEST_SECRET_COMPANY_KEY";
    const VALUE: &str = "disposable-fixture-a73";
    const SHADOW: &str = "disposable-fixture-b29";
    const QUESTION: &str = "settings_secret";
    const ADD: &str = "settings:open:secrets/add";
    const DELETE: &str = "settings:open:secrets/delete";
    const FILE: AuthCredentialsStoreMode = AuthCredentialsStoreMode::File;

    let mut idle = Idle::new().await;
    let workspace = idle.config.workspace.clone();
    let env = vtcode_commons::env_lock::lock();
    let previous_config = std::env::var_os("VTCODE_CONFIG");
    let previous_key = std::env::var_os(ENV_KEY);
    env.set_var("VTCODE_CONFIG", workspace.join("auth"));
    env.remove_var(ENV_KEY);
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.credential_storage_mode = FILE;
    vt_cfg.custom_providers.push(vtcode_config::core::CustomProviderConfig {
        name: PROVIDER.to_string(),
        display_name: "Test Company".to_string(),
        base_url: "https://example.invalid/v1".to_string(),
        api_key_env: ENV_KEY.to_string(),
        ..Default::default()
    });
    idle.backing.set_vt_cfg_for_test(vt_cfg);
    idle.open_settings("secrets");

    let pick_provider = format!("settings:secrets:provider:{PROVIDER}");
    let stored = || load_stored_credential_with_mode(PROVIDER, ENV_KEY, FILE).expect("isolated credential store");
    let has_line = |list: &ListOverlayRequest, text: &str| list.lines.iter().any(|line| line.contains(text));

    idle.select_action(ADD).await;
    let list = idle.shown_list();
    assert!(item(&list.items, "Test Company").selection.is_some());
    assert!(item(&list.items, Provider::Copilot.label()).selection.is_none());

    idle.select_action(&pick_provider).await;
    let Some(TransientRequest::Wizard(wizard)) = idle.shown() else {
        panic!("expected the API key wizard")
    };
    assert!(wizard.steps[0].freeform.as_ref().is_some_and(|freeform| freeform.mask));
    assert!(wizard.steps[0].question.contains("Test Company"));
    assert_eq!(
        wizard.steps[0]
            .freeform
            .as_ref()
            .and_then(|freeform| freeform.default.as_deref()),
        Some("")
    );
    idle.absorb(CANCELLED).await;
    assert!(has_line(&idle.shown_list(), "Secrets › Add or replace a key"));
    idle.answer(QUESTION, VALUE).await;
    assert!(stored().is_none(), "a late answer must not store a key after the cancel");

    std::fs::write(workspace.join(".env"), format!("export {ENV_KEY}={SHADOW}\nKEEP_VAR=untouched\n")).unwrap();
    idle.select_action(&pick_provider).await;
    assert!(matches!(idle.shown(), Some(TransientRequest::Wizard(_))));
    idle.answer(QUESTION, VALUE).await;
    assert!(stored().as_deref() == Some(VALUE), "stored credential did not round trip");
    assert_eq!(std::fs::read_to_string(workspace.join(".env")).unwrap(), "KEEP_VAR=untouched\n");
    let list = idle.shown_list();
    assert!(has_line(&list, "Settings › Secrets."));
    assert_eq!(item(&list.items, "Test Company").subtitle.as_deref(), Some("Ready • OS keyring / encrypted file"));

    env.set_var(ENV_KEY, SHADOW);
    let resolved = resolve_credential_with_mode(PROVIDER, ENV_KEY, Some(&workspace), FILE)
        .unwrap()
        .unwrap();
    assert_eq!(resolved.source, CredentialSource::Env);
    idle.select_action(DELETE).await;
    assert!(item(&idle.shown_list().items, "Test Company").selection.is_some());

    idle.select_action(&pick_provider).await;
    assert!(matches!(idle.shown(), Some(TransientRequest::Wizard(_))));
    idle.answer(QUESTION, "con\nfirm").await;
    assert!(has_line(&idle.shown_list(), "Secrets › Delete a key"));
    assert!(stored().is_some(), "embedded whitespace must fail the confirmation");

    idle.select_action(&pick_provider).await;
    assert!(matches!(idle.shown(), Some(TransientRequest::Wizard(_))));
    idle.answer(QUESTION, " confirm ").await;
    assert!(stored().is_none());
    let list = idle.shown_list();
    assert!(has_line(&list, "Settings › Secrets."));
    assert_eq!(item(&list.items, "Test Company").subtitle.as_deref(), Some("Ready • Environment variable"));

    for (open, back) in [(ADD, Some(ACTION_BACK)), (DELETE, None)] {
        idle.select_action(open).await;
        idle.shown_list();
        match back {
            Some(action) => drop(idle.select_action(action).await),
            None => idle.absorb(CANCELLED).await,
        }
        assert!(has_line(&idle.shown_list(), "Settings › Secrets."));
    }
    idle.absorb(CANCELLED).await;
    item(&idle.shown_list().items, "Secrets");

    assert!(idle.runtime.state.messages.is_empty(), "a secret must not reach the transcript");
    assert!(!workspace.join("vtcode.toml").exists(), "a secret must not save the settings draft");
    env.restore_var(ENV_KEY, previous_key);
    env.restore_var("VTCODE_CONFIG", previous_config);
}
