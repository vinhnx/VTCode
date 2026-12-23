use super::*;
use async_trait::async_trait;
use tokio::sync::mpsc::unbounded_channel;
use vtcode_core::llm::provider::{LLMError, LLMRequest, LLMResponse};

fn config(workspace: &std::path::Path) -> CoreAgentConfig {
    CoreAgentConfig {
        model: "test-model".to_string(),
        api_key: String::new(),
        provider: "invalid-bootstrap-provider".to_string(),
        api_key_env: String::new(),
        workspace: workspace.to_path_buf(),
        verbose: false,
        quiet: true,
        theme: "mono".to_string(),
        reasoning_effort: Default::default(),
        ui_surface: Default::default(),
        prompt_cache: Default::default(),
        model_source: Default::default(),
        custom_api_keys: Default::default(),
        checkpointing_enabled: false,
        checkpointing_storage_dir: None,
        checkpointing_max_snapshots: 5,
        checkpointing_max_age_days: None,
        max_conversation_turns: 10,
        model_behavior: None,
    }
}

struct Summarizer;

#[async_trait]
impl LLMProvider for Summarizer {
    fn name(&self) -> &str {
        "summarizer"
    }
    async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
        Ok(LLMResponse::new("new-model", "summary"))
    }
    fn supported_models(&self) -> Vec<String> {
        vec!["new-model".to_string()]
    }
    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

fn saved_history() -> Vec<Message> {
    let mut reply = Message::assistant("reply".to_string());
    reply.reasoning_details = Some(vec!["old route item".into()]);
    vec![Message::user("question".to_string()), reply]
}

fn metadata(provider: &str, model: &str, workspace: &std::path::Path) -> SessionArchiveMetadata {
    SessionArchiveMetadata::new("workspace", workspace.to_string_lossy(), model, provider, "theme", "medium")
}

/// A session saved on `openai/old-model` and opened on another route.
struct Opened {
    _workspace: tempfile::TempDir,
    config: CoreAgentConfig,
    archive: Option<SessionArchive>,
    stats: SessionStats,
    history: Vec<Message>,
    ctrl_c: CtrlCState,
}

impl Opened {
    fn on(provider: &str, model: &str) -> Self {
        let workspace = tempfile::tempdir().expect("workspace");
        let mut config = config(workspace.path());
        config.provider = provider.to_string();
        config.model = model.to_string();
        let mut saved = metadata("openai", "old-model", workspace.path());
        saved.prompt_cache_lineage_id = Some("saved-lineage".to_string());
        let now = Utc::now();
        let listing = SessionListing {
            path: workspace.path().join("session-source.json"),
            snapshot: SessionSnapshot {
                metadata: saved,
                started_at: now,
                ended_at: now,
                total_messages: 2,
                distinct_tools: Vec::new(),
                transcript: Vec::new(),
                messages: Vec::new(),
                progress: None,
                error_logs: Vec::new(),
            },
        };
        let resume = ResumeSession::from_listing(&listing, ArchivedSessionIntent::ResumeInPlace);
        let mut opened = metadata(provider, model, workspace.path());
        opened.reasoning_effort = "high".to_string();
        opened.prompt_cache_lineage_id = Some("opened-lineage".to_string());
        let mut archive = Some(SessionArchive::resume_from_listing(&listing, opened));
        let history = saved_history();
        let mut stats = SessionStats::default();
        stats.resumed_route_switch = ResumedRouteSwitch::detect(Some(&resume), &config, &mut archive)
            .map(|switch| switch.with_saved_messages(history.len()));
        Self {
            _workspace: workspace,
            config,
            archive,
            stats,
            history,
            ctrl_c: CtrlCState::new(),
        }
    }

    /// Provider, model, effort and lineage the archive would be saved with.
    fn archive_route(&self) -> [&str; 4] {
        let metadata = self.archive.as_ref().expect("archive").metadata();
        [
            &metadata.provider,
            &metadata.model,
            &metadata.reasoning_effort,
            metadata.prompt_cache_lineage_id.as_deref().unwrap_or_default(),
        ]
    }

    async fn start_turn(&mut self, prompt_index: Option<usize>, compact: bool) -> Option<usize> {
        let mut vt_cfg = VTCodeConfig::default();
        vt_cfg.agent.harness.compact_on_model_switch = compact;
        let (command_tx, _command_rx) = unbounded_channel();
        let context = ResumedRouteContext {
            config: &self.config,
            vt_cfg: Some(&vt_cfg),
            provider: &Summarizer,
            renderer: &mut AnsiRenderer::stdout(),
            handle: &InlineHandle::new_for_tests(command_tx),
            ctrl_c_state: &self.ctrl_c,
            ctrl_c_notify: &Notify::new(),
            history: &mut self.history,
            session_stats: &mut self.stats,
            context_manager: &mut ContextManager::default_for_test(),
            session_archive: &mut self.archive,
            session_id: "route-switch",
            thread_id: "route-switch",
            lifecycle_hooks: None,
            harness_emitter: None,
        };
        settle_resumed_route(context, prompt_index).await.expect("route change")
    }
}

/// Carries a reasoning item only so a conversion that reached it would show.
fn new_prompt() -> Message {
    let mut prompt = Message::user("next question".to_string());
    prompt.reasoning_details = Some(vec!["new route item".into()]);
    prompt
}

fn keeps_reasoning(history: &[Message]) -> bool {
    history.iter().any(|message| message.reasoning_details.is_some())
}

#[tokio::test]
async fn opening_a_session_on_another_route_changes_neither_history_nor_archive() {
    // The same model name on another provider is still another route.
    for (provider, model) in [("anthropic", "old-model"), ("openai", "new-model")] {
        let session = Opened::on(provider, model);
        assert!(session.stats.resumed_route_switch.is_some(), "{provider}/{model}");
        assert_eq!(session.archive_route(), ["openai", "old-model", "medium", "saved-lineage"]);
        assert!(keeps_reasoning(&session.history));
    }
}

#[tokio::test]
async fn the_first_turn_converts_only_the_saved_part() {
    for compact in [false, true] {
        let mut session = Opened::on("anthropic", "new-model");
        session.history.push(new_prompt());
        let index = session.start_turn(Some(2), compact).await.expect("prompt index");
        assert_eq!(session.history[index], new_prompt(), "compact={compact}");
        assert_eq!(index, session.history.len() - 1);
        assert!(!keeps_reasoning(&session.history[..index]), "compact={compact}");
        assert_eq!(session.archive_route(), ["anthropic", "new-model", "high", "opened-lineage"]);

        // Later turns leave the history alone.
        let settled = session.history.clone();
        assert_eq!(session.start_turn(Some(index), compact).await, Some(index));
        assert_eq!(session.history, settled);
    }
}

#[tokio::test]
async fn a_queued_prompt_without_an_index_is_not_converted() {
    let mut session = Opened::on("anthropic", "new-model");
    // `/clear` removed the saved messages before the prompt arrived.
    session.history = vec![new_prompt()];
    assert_eq!(session.start_turn(None, true).await, None);
    assert_eq!(session.history, vec![new_prompt()]);
}

#[tokio::test]
async fn a_stopped_conversion_is_retried_on_the_next_turn() {
    let mut session = Opened::on("anthropic", "new-model");
    session.history.push(new_prompt());
    let before = session.history.clone();
    session.ctrl_c.request_local_cancel();
    assert_eq!(session.start_turn(Some(2), true).await, Some(2));
    assert_eq!(session.history, before);
    assert_eq!(session.archive_route()[0], "openai");

    session.ctrl_c.reset();
    session.start_turn(Some(2), false).await;
    assert!(!keeps_reasoning(&session.history[..2]));
    assert_eq!(session.archive_route()[0], "anthropic");
}

/// The picker converts the history itself when it changes the route again.
#[tokio::test]
async fn a_later_pick_only_updates_the_saved_route() {
    let mut session = Opened::on("anthropic", "new-model");
    session.config.model = "picked-model".to_string();
    let before = session.history.clone();
    session.start_turn(None, true).await;
    assert_eq!(session.history, before);
    assert_eq!(session.archive_route()[..2], ["anthropic", "picked-model"]);
}

#[tokio::test]
async fn an_unchanged_route_owes_no_switch() {
    let mut session = Opened::on("openai", "old-model");
    assert!(session.stats.resumed_route_switch.is_none());
    session.start_turn(None, true).await;
    assert!(keeps_reasoning(&session.history));
    assert_eq!(session.archive_route()[2], "high", "the opened settings stay");
}
