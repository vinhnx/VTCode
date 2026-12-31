use super::AgentRunner;
use crate::config::VTCodeConfig;
use crate::config::api_keys::resolve_agent_api_key_env;
use crate::config::types::{AgentConfig as CoreAgentConfig, ModelSelectionSource, ReasoningEffortLevel};
use crate::core::agent::config::resolve_checkpointing_storage_dir;
use crate::core::agent::task::ContextItem;
use crate::core::agent::task::Task;
use crate::llm::reasoning_effort::ReasoningEffortMapper;

impl AgentRunner {
    pub(super) fn is_simple_task(task: &Task, contexts: &[ContextItem]) -> bool {
        let title_chars = task.title.chars().count();
        let description_chars = task.description.chars().count();
        let instructions_chars = task.instructions.as_ref().map(|text| text.chars().count()).unwrap_or(0);
        let total_chars = title_chars + description_chars + instructions_chars;

        let title_words = task.title.split_whitespace().count();
        let description_words = task.description.split_whitespace().count();
        let instructions_words = task
            .instructions
            .as_ref()
            .map(|text| text.split_whitespace().count())
            .unwrap_or(0);
        let total_words = title_words + description_words + instructions_words;

        let context_chars: usize = contexts.iter().map(|ctx| ctx.content.chars().count()).sum();

        total_chars <= 240 && total_words <= 40 && contexts.len() <= 1 && context_chars <= 800
    }

    pub(super) fn config(&self) -> &VTCodeConfig {
        self.session_config.effective()
    }

    /// The effort to send `model`: the provider's sampling override, else the
    /// session's configured value. Either can outlive the route that created
    /// it (e.g. `persistent`, supported on one OpenAI route only), so an
    /// unsupported value is omitted and the provider default applies.
    pub(super) fn configured_reasoning_effort(&self, model: &str) -> Option<ReasoningEffortLevel> {
        let requested = self
            .provider_client
            .sampling_overrides(model)
            .reasoning_effort
            .or(self.reasoning_effort)?;
        ReasoningEffortMapper::resolve_or_omit(
            self.provider_client.as_ref(),
            model,
            requested,
            self.config().agent.allow_reasoning_effort_downgrade,
        )
        .map(|mapping| mapping.effective)
    }

    pub(super) fn core_agent_config(&self) -> CoreAgentConfig {
        let cfg = self.config();

        CoreAgentConfig {
            model: self.model.clone(),
            api_key: self._api_key.clone(),
            provider: cfg.agent.provider.clone(),
            api_key_env: resolve_agent_api_key_env(&cfg.agent.provider, &cfg.agent.api_key_env),
            workspace: self._workspace.clone(),
            verbose: false,
            quiet: self.quiet,
            theme: cfg.agent.theme.clone(),
            reasoning_effort: self.reasoning_effort.unwrap_or(cfg.agent.reasoning_effort),
            ui_surface: cfg.agent.ui_surface,
            prompt_cache: cfg.prompt_cache.clone(),
            model_source: ModelSelectionSource::WorkspaceConfig,
            custom_api_keys: cfg.agent.custom_api_keys.clone(),
            checkpointing_enabled: cfg.agent.checkpointing.enabled,
            checkpointing_storage_dir: resolve_checkpointing_storage_dir(
                &self._workspace,
                cfg.agent.checkpointing.storage_dir.as_deref(),
            ),
            checkpointing_max_snapshots: cfg.agent.checkpointing.max_snapshots,
            checkpointing_max_age_days: cfg.agent.checkpointing.max_age_days,
            max_conversation_turns: cfg.agent.max_conversation_turns,
            model_behavior: Some(cfg.model.clone()),
        }
    }
}
