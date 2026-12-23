use super::*;
use async_trait::async_trait;
use semver::Version;
use std::collections::VecDeque;
use tokio::sync::Notify;
use vtcode_core::config::core::PromptCachingConfig;
use vtcode_core::config::models::Provider;
use vtcode_core::config::types::{
    AgentConfig as CoreAgentConfig, ModelSelectionSource, ReasoningEffortLevel, UiSurfacePreference,
};
use vtcode_core::core::agent::snapshots::{DEFAULT_CHECKPOINTS_ENABLED, DEFAULT_MAX_AGE_DAYS, DEFAULT_MAX_SNAPSHOTS};
use vtcode_core::llm::provider::{LLMError, LLMRequest, LLMResponse};
use vtcode_ui::tui::app::{InlineEvent, new_host_session};

use crate::agent::runloop::model_picker::open_picker_for_test;
use crate::agent::runloop::unified::inline_events::QueuedInput;

#[derive(Clone)]
struct DummyProvider;

#[async_trait]
impl uni::LLMProvider for DummyProvider {
    fn name(&self) -> &str {
        "dummy"
    }

    async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
        Ok(LLMResponse {
            content: None,
            model: "dummy-model".to_string(),
            tool_calls: None,
            usage: None,
            finish_reason: uni::FinishReason::Stop,
            reasoning: None,
            reasoning_details: None,
            organization_id: None,
            request_id: None,
            tool_references: vec![],
            compaction: None,
        })
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["dummy-model".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

#[tokio::test]
async fn background_completion_wait_consumes_retained_controller_permit() {
    let controller_notify = Arc::new(Notify::new());
    controller_notify.notify_one();

    tokio::time::timeout(Duration::from_millis(50), wait_for_background_completion(Some(&controller_notify), None))
        .await
        .expect("a completion published before the idle wait must still wake it");
}

#[tokio::test]
async fn raw_exec_completion_wakes_when_both_sources_are_installed() {
    let controller_notify = Arc::new(Notify::new());
    let exec_notify = Arc::new(Notify::new());
    exec_notify.notify_one();

    tokio::time::timeout(
        Duration::from_millis(50),
        wait_for_background_completion(Some(&controller_notify), Some(&exec_notify)),
    )
    .await
    .expect("either completion source must wake the idle loop");
}

fn runtime_config() -> CoreAgentConfig {
    CoreAgentConfig {
        model: vtcode_core::config::constants::models::google::GEMINI_3_FLASH_PREVIEW.to_string(),
        api_key: "test-key".to_string(),
        provider: "gemini".to_string(),
        api_key_env: Provider::Gemini.default_api_key_env().to_string(),
        workspace: std::env::current_dir().expect("current_dir"),
        verbose: false,
        quiet: false,
        theme: vtcode_tui_runtime::ui::theme::DEFAULT_THEME_ID.to_string(),
        reasoning_effort: ReasoningEffortLevel::default(),
        ui_surface: UiSurfacePreference::default(),
        prompt_cache: PromptCachingConfig::default(),
        model_source: ModelSelectionSource::WorkspaceConfig,
        custom_api_keys: std::collections::BTreeMap::new(),
        checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
        checkpointing_storage_dir: None,
        checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
        checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
        max_conversation_turns: 1000,
        model_behavior: None,
    }
}

#[tokio::test]
async fn closed_update_receiver_is_cleared() {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    drop(tx);
    let mut receiver = Some(rx);

    let event = recv_startup_update_notice(&mut receiver).await;
    assert!(matches!(event, StartupUpdateEvent::Closed));
    assert!(receiver.is_none());
}

#[tokio::test]
async fn notice_receiver_returns_notice_without_clearing_channel() {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let updater = crate::updater::Updater::new("0.111.0").expect("updater");
    tx.send(updater.notice_for_version(Version::parse("0.113.0").expect("version")))
        .expect("send notice");
    let mut receiver = Some(rx);

    let event = recv_startup_update_notice(&mut receiver).await;
    assert!(matches!(event, StartupUpdateEvent::Notice(_)));
    assert!(receiver.is_some());
}

/// Loop state a poll reads and mutates; everything else is inert.
#[derive(Default)]
struct PollFixture {
    queued_inputs: VecDeque<QueuedInput>,
    queue_paused: bool,
    model_picker_state: Option<ModelPickerState>,
    webmcp_prompt_receiver: Option<tokio::sync::mpsc::Receiver<String>>,
}

impl PollFixture {
    fn with_open_picker() -> Self {
        Self {
            model_picker_state: Some(open_picker_for_test()),
            ..Self::default()
        }
    }

    async fn poll(&mut self, session: &mut InlineSession) -> InlineLoopAction {
        let handle = session.handle.clone();
        let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let mut provider_client: Box<dyn uni::LLMProvider> = Box::new(DummyProvider);
        let (editor_open_sender, _editor_open_receiver) =
            crate::agent::runloop::unified::session_setup::bounded_editor_open_requests();
        let resources = InlineEventLoopResources {
            renderer: &mut renderer,
            handle: &handle,
            interrupts: InlineInterruptCoordinator::new(ctrl_c_state.as_ref()),
            ctrl_c_notice_displayed: &mut false,
            queued_inputs: &mut self.queued_inputs,
            prefer_latest_queued_input_once: &mut false,
            queue_paused_after_interrupt: &mut self.queue_paused,
            model_picker_state: &mut self.model_picker_state,
            palette_state: &mut None,
            config: &mut runtime_config(),
            vt_cfg: &mut None,
            provider_client: &mut provider_client,
            session_bootstrap: &SessionBootstrap::default(),
            full_auto: false,
            startup_update_notice_rx: &mut None,
            header_context: &mut InlineHeaderContext::default(),
            conversation_history: &mut Vec::new(),
            session_stats: &mut SessionStats::default(),
            context_manager: &mut ContextManager::default_for_test(),
            session_id: "test-session",
            thread_id: "test-thread",
            lifecycle_hooks: None,
            harness_emitter: None,
            editor_open_sender: &editor_open_sender,
            editor_open_dispatcher: Arc::new(EditorOpenDispatcher::new(true)),
            exec_sessions: None,
            tool_registry: None,
            background_completion_notify: None,
            exec_completion_notify: None,
            webmcp_prompt_receiver: &mut self.webmcp_prompt_receiver,
            idle_wake_delay: Duration::from_millis(5),
            ctrl_c_state: &ctrl_c_state,
        };
        tokio::time::timeout(
            Duration::from_secs(5),
            poll_inline_loop_action(session, &Arc::new(Notify::new()), resources),
        )
        .await
        .expect("poll should return promptly")
        .expect("poll should succeed")
    }
}

#[tokio::test]
async fn poll_inline_loop_action_respects_idle_wake_delay() {
    let mut host = new_host_session();
    let action = PollFixture::default().poll(&mut host.session).await;
    assert!(matches!(action, InlineLoopAction::Continue));
}

#[tokio::test]
async fn poll_inline_loop_action_exits_when_event_stream_is_closed() {
    let mut host = new_host_session();
    drop(host.input);
    let action = PollFixture::default().poll(&mut host.session).await;
    assert!(matches!(action, InlineLoopAction::Exit(_)), "a closed event stream must exit rather than spin");
}

/// The picker consumes the next submission, possibly as an API key. Prompts
/// waiting elsewhere must not reach it, and must survive until it closes.
#[tokio::test]
async fn waiting_prompts_are_held_while_the_model_picker_is_open() {
    let mut host = new_host_session();
    host.session
        .handle
        .defer_event(InlineEvent::WebmcpSubmit("deferred prompt".into()))
        .expect("defer prompt");
    let (bridge, bridge_receiver) = tokio::sync::mpsc::channel(1);
    bridge.try_send("bridge prompt".to_string()).expect("bridge prompt");
    let mut fixture = PollFixture::with_open_picker();
    fixture.webmcp_prompt_receiver = Some(bridge_receiver);
    fixture.queued_inputs.push_back(QueuedInput::new("queued prompt".into(), None));

    let action = fixture.poll(&mut host.session).await;
    assert!(matches!(action, InlineLoopAction::Continue), "the picker must not receive a prompt");

    fixture.model_picker_state = None;
    let action = fixture.poll(&mut host.session).await;
    assert!(matches!(&action, InlineLoopAction::SubmitQueued(queued) if queued.input.text == "queued prompt"));
    for expected in ["deferred prompt", "bridge prompt"] {
        let action = fixture.poll(&mut host.session).await;
        assert!(
            matches!(&action, InlineLoopAction::SubmitPrompt(input) if input.text == expected),
            "expected {expected}"
        );
    }
}

/// A prompt queue preserved across an interrupt must neither absorb the
/// picker's answer nor be released by it.
#[tokio::test]
async fn picker_answer_bypasses_a_paused_prompt_queue() {
    let mut host = new_host_session();
    let mut fixture = PollFixture::with_open_picker();
    fixture.queue_paused = true;
    fixture.queued_inputs.push_back(QueuedInput::new("queued prompt".into(), None));
    host.input
        .send(InlineEvent::Submit("typed-value".into()))
        .expect("answer the picker");

    let action = fixture.poll(&mut host.session).await;
    assert!(matches!(&action, InlineLoopAction::Submit(input) if input.text == "typed-value"));
    assert_eq!(fixture.queued_inputs.len(), 1);
    assert!(fixture.queue_paused);
}

/// With the UI gone nothing can answer the picker, so it must not strand
/// deferred input or keep the loop polling a closed channel.
#[tokio::test]
async fn closed_event_stream_abandons_the_model_picker() {
    let mut host = new_host_session();
    host.session
        .handle
        .defer_event(InlineEvent::WebmcpSubmit("deferred prompt".into()))
        .expect("defer prompt");
    drop(host.input);
    let mut fixture = PollFixture::with_open_picker();

    let action = fixture.poll(&mut host.session).await;
    assert!(matches!(&action, InlineLoopAction::SubmitPrompt(input) if input.text == "deferred prompt"));
    assert!(fixture.model_picker_state.is_none());
}
