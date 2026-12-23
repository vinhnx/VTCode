//! Model picker — interactive provider/model/reasoning/service-tier/API-key selection.
//!
//! ## Module map (interface guard rails)
//!
//! | Module | Responsibility | Public surface |
//! |---|---|--|
//! | `options` | Static model catalog + override-aware option list | `ModelOption`, `MODEL_OPTIONS`, `build_filtered_options`, `find_option_index`, `option_indexes_for_provider` |
//! | `selection` | `SelectionDetail` construction from options, dynamic entries, custom providers, or raw input | `SelectionDetail`, `parse_model_selection`, `selection_from_option`, `selection_from_dynamic`, `selections_from_custom_provider` |
//! | `dynamic_models` | Dynamic model inventory (Ollama, LM Studio, LlamaCpp, Copilot) with cache | `DynamicModelRegistry` |
//! | `rendering` | Step-one list rendering (inline + plain) | `render_step_one_inline`, `render_step_one_plain`, `custom_provider_subtitle`, `static_model_subtitle`, `dynamic_model_subtitle` |
//! | `rendering/prompts` | Per-step prompt text (reasoning, API key, service tier, MiMo auth, Decisions probe) | `render_reasoning_inline`, `prompt_reasoning_plain`, `show_secure_api_modal`, `prompt_api_key_plain`, `render_service_tier_inline`, `prompt_service_tier_plain`, `render_mimo_auth_method_inline`, `prompt_mimo_auth_method_plain`, `render_decisions_probe_inline`, `prompt_decisions_probe_plain` |
//! | `interaction` | Ratatui interactive list selection for reasoning, service tier, model list, Decisions probe | `select_model_with_ratatui_list`, `select_reasoning_with_ratatui`, `select_service_tier_with_ratatui`, `select_decisions_probe_with_ratatui` |
//! | `list_selection` | Inline list selection on the picker state: which entry to preselect, and how a submitted selection advances the picker | `ModelPickerState::handle_list_selection`, `ModelPickerState::preferred_model_selection` |
//! | `state_machine` | Step-transition logic: model → reasoning → MiMo auth → service tier → Claude speed → API key → Decisions probe | `process_model_selection`, `handle_reasoning`, `handle_mimo_auth_method`, `handle_service_tier`, `handle_api_key`, `handle_decisions_probe`, `build_result` |
//! | `anthropic_speed` | Native Claude speed eligibility, prompts, and typed/inline/ratatui choices | `prompt_anthropic_speed`, `handle_anthropic_speed` |
//! | `config_persistence` | Persisting completed selection to `vtcode.toml` | `persist_selection` |
//!
//! ## State machine contract
//!
//! `ModelPickerState` is the single owner of picker state. Step transitions follow this order:
//!
//! ```text
//! AwaitModel -> AwaitReasoning -> AwaitMiMoAuthMethod -> AwaitServiceTier -> AwaitAnthropicSpeed -> AwaitApiKey -> AwaitDecisionsProbe -> Completed
//! ```
//!
//! `AwaitDecisionsProbe` runs only for eligible OpenAI API-key selections at the
//! standard endpoint while `permissions.auto.use_decisions_probe` is disabled;
//! all other routes complete directly. See `docs/guides/decisions-probe.md`.
//!
//! Each step returns `ModelPickerProgress::InProgress` to stay in the picker,
//! `Completed(result)` to finish, `Cancelled` to abort, or `NeedsRefresh` to reload dynamic models.
//!
//! ## Guard rails
//!
//! - `SelectionDetail` is the canonical selection representation — all entry points (static option, dynamic entry, custom provider, raw input) must produce it.
//! - `ModelSelectionResult` is the persisted output — it is built by `build_result()` from the current step state.
//! - Rendering functions are pure (no state mutation) and receive `&SelectionDetail` + current value.
//! - State machine functions mutate `ModelPickerState` and return `ModelPickerProgress`.

use anyhow::{Context, Result, anyhow};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use vtcode_commons::provider::ExternalAcpPresetId;
use vtcode_config::{MiMoAuthMethod, OpenAIServiceTier, VTCodeConfig};
use vtcode_core::config::models::Provider;
use vtcode_core::config::types::ReasoningEffortLevel;
use vtcode_tui_runtime::ui::{InlineListSelection, OpenAIServiceTierChoice, reasoning_from_selection_string};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::ui::interactive_list::SelectionInterrupted;

pub(crate) use config_persistence::ensure_provider_whitelisted;
use interaction::{
    ModelSelectionListOutcome, select_decisions_probe_with_ratatui, select_model_with_ratatui_list,
    select_reasoning_with_ratatui, select_service_tier_with_ratatui,
};
use options::{
    ModelOption, build_filtered_options, find_option_index, picker_provider_order, picker_provider_order_with_whitelist,
};
use rendering::{
    CLOSE_THEME_MESSAGE, StepOneLists, is_openai_login_request, prompt_api_key_plain, prompt_custom_model_entry,
    prompt_decisions_probe_plain, prompt_mimo_auth_method_plain, prompt_reasoning_plain, prompt_service_tier_plain,
    render_decisions_probe_inline, render_mimo_auth_method_inline, render_openai_login_hint, render_reasoning_inline,
    render_service_tier_inline, render_step_one_inline, render_step_one_plain, show_secure_api_modal,
};
#[cfg(test)]
use rendering::{dynamic_model_subtitle, model_search_value, static_model_subtitle};
#[cfg(test)]
use selection::selection_from_option;
use selection::{
    ReasoningChoice, SelectionDetail, ServiceTierChoice, external_preset_result, external_preset_selections,
    is_cancel_command, parse_model_selection, selection_from_external_preset, selections_from_custom_provider,
};
#[cfg(test)]
use selection::{supports_gpt5_none_reasoning, supports_max_reasoning, supports_xhigh_reasoning};
pub(crate) use state_machine::configured_openai_base_url;
#[cfg(test)]
use subagent::{
    SubagentModelTarget, normalized_subagent_reasoning, parseable_subagent_dynamic_indexes,
    preferred_subagent_model_selection, subagent_model_shortcuts, subagent_reasoning_levels,
};

mod anthropic_speed;
mod config_persistence;
mod dynamic_models;
mod interaction;
mod list_selection;
mod options;
mod rendering;
mod selection;
mod state_machine;
mod subagent;

enum RatatuiOutcome {
    Completed(ModelSelectionResult),
    ExternalPreset(ExternalAcpPresetId),
    InProgress,
    Exit,
    FallbackToPlain,
    NeedsRefresh,
}

impl RatatuiOutcome {
    fn from_progress(renderer: &mut AnsiRenderer, progress: ModelPickerProgress) -> Result<Self> {
        match progress {
            ModelPickerProgress::Completed(result) => Ok(Self::Completed(result)),
            ModelPickerProgress::ExternalPreset(preset) => Ok(Self::ExternalPreset(preset)),
            ModelPickerProgress::InProgress => Ok(Self::InProgress),
            ModelPickerProgress::Cancelled => {
                renderer.line(MessageStyle::Info, "Model picker cancelled.")?;
                Ok(Self::Exit)
            }
            ModelPickerProgress::NeedsRefresh => Ok(Self::NeedsRefresh),
        }
    }
}

pub(crate) use self::dynamic_models::DynamicModelRegistry;
pub(crate) use selection::ModelSelectionResult;
#[cfg(test)]
pub(super) use vtcode_config::read_workspace_env_value as read_workspace_env;

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::enum_variant_names,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)]
enum PickerStep {
    AwaitModel,
    AwaitReasoning,
    AwaitMiMoAuthMethod,
    AwaitServiceTier,
    AwaitAnthropicSpeed,
    AwaitApiKey,
    AwaitDecisionsProbe,
}

pub(crate) enum ModelPickerProgress {
    InProgress,
    NeedsRefresh,
    Completed(ModelSelectionResult),
    /// A supported external ACP preset was picked. Callers persist it and
    /// report that it applies from the next session; the live session keeps
    /// its current runtime, which is fixed at session start.
    ExternalPreset(ExternalAcpPresetId),
    Cancelled,
}

pub(crate) struct PickerSettings {
    options: Cow<'static, [ModelOption]>,
    inline_enabled: bool,
    vt_cfg: Option<VTCodeConfig>,
    workspace: Option<PathBuf>,
    provider_order: Vec<Provider>,
    current_reasoning: ReasoningEffortLevel,
    current_service_tier: Option<OpenAIServiceTier>,
    current_decisions_probe: bool,
    current_provider: String,
    current_model: String,
}

pub(crate) struct ModelPickerState {
    settings: PickerSettings,
    step: PickerStep,
    selection: Option<SelectionDetail>,
    custom_providers: Vec<SelectionDetail>,
    external_presets: Vec<SelectionDetail>,
    dynamic_models: DynamicModelRegistry,
    selected_reasoning: Option<ReasoningEffortLevel>,
    selected_service_tier: Option<Option<OpenAIServiceTier>>,
    selected_anthropic_speed: Option<vtcode_config::AnthropicSpeed>,
    selected_mimo_auth: Option<MiMoAuthMethod>,
    selected_decisions_probe: Option<bool>,
    pending_api_key: Option<String>,
    pending_credential_source: Option<vtcode_config::api_keys::CredentialSource>,
    plain_mode_active: bool,
    status_wait: Option<vtcode_ui::tui::core_tui::types::ProgramStatusWaitGuard>,
}

pub(crate) enum ModelPickerStart {
    Completed {
        state: ModelPickerState,
        selection: ModelSelectionResult,
    },
    InProgress(ModelPickerState),
    Exit,
}

impl ModelPickerState {
    #[expect(
        clippy::new_ret_no_self,
        reason = "Intentional compatibility, platform, test, or API-shape suppression."
    )]
    pub(crate) async fn new(
        renderer: &mut AnsiRenderer,
        vt_cfg: Option<VTCodeConfig>,
        current_reasoning: ReasoningEffortLevel,
        current_service_tier: Option<OpenAIServiceTier>,
        workspace: Option<PathBuf>,
        current_provider: String,
        current_model: String,
    ) -> Result<ModelPickerStart> {
        let options = build_filtered_options(vt_cfg.as_ref());
        let provider_order = vt_cfg
            .as_ref()
            .map(|cfg| picker_provider_order_with_whitelist(&cfg.providers_whitelist))
            .unwrap_or_else(|| picker_provider_order().to_vec());
        let inline_enabled = renderer.supports_inline_ui();
        let dynamic_models = DynamicModelRegistry::load(&options, workspace.as_deref(), vt_cfg.as_ref()).await;
        let custom_providers = vt_cfg
            .as_ref()
            .map(|cfg| {
                cfg.custom_providers
                    .iter()
                    .filter(|cp| {
                        cfg.providers_whitelist.is_empty()
                            || cfg.providers_whitelist.iter().any(|w| w.eq_ignore_ascii_case(&cp.name))
                    })
                    .flat_map(selections_from_custom_provider)
                    .collect()
            })
            .unwrap_or_default();
        let external_presets =
            external_preset_selections(vt_cfg.as_ref().map_or(&[][..], |cfg| cfg.providers_whitelist.as_slice()));

        let current_decisions_probe = vt_cfg
            .as_ref()
            .map(|cfg| cfg.permissions.auto_permission.use_decisions_probe)
            .unwrap_or(false);
        let settings = PickerSettings {
            options,
            inline_enabled,
            vt_cfg,
            workspace,
            provider_order,
            current_reasoning,
            current_service_tier,
            current_decisions_probe,
            current_provider,
            current_model,
        };

        let mut state = Self {
            settings,
            step: PickerStep::AwaitModel,
            selection: None,
            custom_providers,
            external_presets,
            selected_reasoning: None,
            selected_service_tier: None,
            selected_anthropic_speed: None,
            selected_mimo_auth: None,
            selected_decisions_probe: None,
            pending_api_key: None,
            pending_credential_source: None,
            dynamic_models,
            plain_mode_active: false,
            status_wait: None,
        };

        if inline_enabled {
            render_step_one_inline(
                renderer,
                StepOneLists {
                    options: &state.settings.options,
                    dynamic_models: &state.dynamic_models,
                    custom_providers: &state.custom_providers,
                    external_presets: &state.external_presets,
                    provider_order: &state.settings.provider_order,
                },
                current_reasoning,
                state.preferred_model_selection(),
                &state.settings.current_provider,
                &state.settings.current_model,
            )?;
        }

        if !inline_enabled {
            loop {
                match state.run_ratatui_selection(renderer, current_reasoning).await? {
                    RatatuiOutcome::Completed(result) => {
                        return Ok(ModelPickerStart::Completed { state, selection: result });
                    }
                    RatatuiOutcome::ExternalPreset(preset) => {
                        if let Err(error) = state.persist_external_preset(preset).await {
                            renderer.line(
                                MessageStyle::Error,
                                &format!("Could not save the external agent selection: {error:#}"),
                            )?;
                        }
                        return Ok(ModelPickerStart::Exit);
                    }
                    RatatuiOutcome::InProgress => return Ok(ModelPickerStart::InProgress(state)),
                    RatatuiOutcome::Exit => return Ok(ModelPickerStart::Exit),
                    RatatuiOutcome::FallbackToPlain => break,
                    RatatuiOutcome::NeedsRefresh => {
                        state
                            .refresh_dynamic_models(renderer)
                            .await
                            .context("Failed to refresh local models")?;
                    }
                }
            }
        }

        Ok(ModelPickerStart::InProgress(state))
    }

    pub async fn refresh_dynamic_models(&mut self, renderer: &mut AnsiRenderer) -> Result<()> {
        renderer.line(MessageStyle::Info, "Refreshing local model inventory...")?;
        self.dynamic_models = DynamicModelRegistry::load(
            &self.settings.options,
            self.settings.workspace.as_deref(),
            self.settings.vt_cfg.as_ref(),
        )
        .await;
        self.custom_providers = self
            .settings
            .vt_cfg
            .as_ref()
            .map(|cfg| cfg.custom_providers.iter().flat_map(selections_from_custom_provider).collect())
            .unwrap_or_default();
        self.external_presets = external_preset_selections(
            self.settings
                .vt_cfg
                .as_ref()
                .map_or(&[][..], |cfg| cfg.providers_whitelist.as_slice()),
        );
        self.selection = None;
        self.selected_reasoning = None;
        self.selected_service_tier = None;
        self.selected_anthropic_speed = None;
        self.selected_mimo_auth = None;
        self.selected_decisions_probe = None;
        self.pending_api_key = None;
        self.pending_credential_source = None;
        self.status_wait = None;
        self.step = PickerStep::AwaitModel;
        if self.settings.inline_enabled {
            render_step_one_inline(
                renderer,
                StepOneLists {
                    options: &self.settings.options,
                    dynamic_models: &self.dynamic_models,
                    custom_providers: &self.custom_providers,
                    external_presets: &self.external_presets,
                    provider_order: &self.settings.provider_order,
                },
                self.settings.current_reasoning,
                self.preferred_model_selection(),
                &self.settings.current_provider,
                &self.settings.current_model,
            )?;
        } else if self.plain_mode_active {
            render_step_one_plain(
                renderer,
                StepOneLists {
                    options: &self.settings.options,
                    dynamic_models: &self.dynamic_models,
                    custom_providers: &self.custom_providers,
                    external_presets: &self.external_presets,
                    provider_order: &self.settings.provider_order,
                },
                &self.settings.current_provider,
            )?;
            prompt_custom_model_entry(renderer)?;
        }
        Ok(())
    }

    /// Follow-up steps return to the model list without cancelling the picker.
    fn back_to_model_list(&mut self, renderer: &mut AnsiRenderer) -> Result<ModelPickerProgress> {
        self.status_wait = None;
        self.step = PickerStep::AwaitModel;
        self.selection = None;
        self.selected_reasoning = None;
        self.selected_service_tier = None;
        self.selected_anthropic_speed = None;
        self.selected_mimo_auth = None;
        self.selected_decisions_probe = None;
        self.pending_api_key = None;
        self.pending_credential_source = None;
        if self.settings.inline_enabled {
            render_step_one_inline(
                renderer,
                StepOneLists {
                    options: &self.settings.options,
                    dynamic_models: &self.dynamic_models,
                    custom_providers: &self.custom_providers,
                    external_presets: &self.external_presets,
                    provider_order: &self.settings.provider_order,
                },
                self.settings.current_reasoning,
                self.preferred_model_selection(),
                &self.settings.current_provider,
                &self.settings.current_model,
            )?;
        }
        Ok(ModelPickerProgress::InProgress)
    }

    pub async fn handle_input(&mut self, renderer: &mut AnsiRenderer, input: &str) -> Result<ModelPickerProgress> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            renderer.line(MessageStyle::Error, "Please enter a value or type 'cancel'.")?;
            return Ok(ModelPickerProgress::InProgress);
        }
        if is_cancel_command(trimmed) {
            if !self.settings.inline_enabled {
                renderer.line(MessageStyle::Info, "Model picker cancelled.")?;
            }
            self.status_wait = None;
            return Ok(ModelPickerProgress::Cancelled);
        }

        if trimmed.eq_ignore_ascii_case("refresh") {
            return Ok(ModelPickerProgress::NeedsRefresh);
        }

        match self.step {
            PickerStep::AwaitModel => self.handle_model_selection(renderer, trimmed),
            PickerStep::AwaitReasoning => self.handle_reasoning(renderer, trimmed),
            PickerStep::AwaitMiMoAuthMethod => self.handle_mimo_auth_method(renderer, trimmed),
            PickerStep::AwaitServiceTier => self.handle_service_tier(renderer, trimmed),
            PickerStep::AwaitAnthropicSpeed => self.handle_anthropic_speed(renderer, trimmed),
            PickerStep::AwaitApiKey => self.handle_api_key(renderer, trimmed).await,
            PickerStep::AwaitDecisionsProbe => self.handle_decisions_probe(renderer, trimmed),
        }
    }

    pub async fn persist_selection(&self, workspace: &Path, selection: &ModelSelectionResult) -> Result<VTCodeConfig> {
        config_persistence::persist_selection(workspace, selection).await
    }

    /// Persist a picked external ACP preset as the provider. The selection
    /// applies from the next session; the live session keeps its runtime.
    pub(crate) async fn persist_external_preset(&self, preset: ExternalAcpPresetId) -> Result<()> {
        let workspace = self
            .settings
            .workspace
            .as_deref()
            .ok_or_else(|| anyhow!("Model picker has no workspace to save the external agent selection in"))?;
        let selection = external_preset_result(preset, self.settings.current_reasoning);
        self.persist_selection(workspace, &selection).await?;
        Ok(())
    }

    async fn run_ratatui_selection(
        &mut self,
        renderer: &mut AnsiRenderer,
        current_reasoning: ReasoningEffortLevel,
    ) -> Result<RatatuiOutcome> {
        match select_model_with_ratatui_list(
            &self.settings.options,
            current_reasoning,
            &self.dynamic_models,
            &self.custom_providers,
            &self.external_presets,
            &self.settings.provider_order,
            self.storage_mode(),
        ) {
            Ok(ModelSelectionListOutcome::Predefined(detail)) => {
                let progress = self.process_model_selection(renderer, detail)?;
                RatatuiOutcome::from_progress(renderer, progress)
            }
            Ok(ModelSelectionListOutcome::Manual | ModelSelectionListOutcome::Cancelled) => {
                self.plain_mode_active = true;
                render_step_one_plain(
                    renderer,
                    StepOneLists {
                        options: &self.settings.options,
                        dynamic_models: &self.dynamic_models,
                        custom_providers: &self.custom_providers,
                        external_presets: &self.external_presets,
                        provider_order: &self.settings.provider_order,
                    },
                    &self.settings.current_provider,
                )?;
                prompt_custom_model_entry(renderer)?;
                Ok(RatatuiOutcome::FallbackToPlain)
            }
            Ok(ModelSelectionListOutcome::Refresh) => Ok(RatatuiOutcome::NeedsRefresh),
            Err(err) => {
                if err.is::<SelectionInterrupted>() {
                    return Err(err);
                }
                renderer.line(
                    MessageStyle::Info,
                    &format!("Interactive model picker unavailable ({err}). Falling back to manual input."),
                )?;
                self.plain_mode_active = true;
                render_step_one_plain(
                    renderer,
                    StepOneLists {
                        options: &self.settings.options,
                        dynamic_models: &self.dynamic_models,
                        custom_providers: &self.custom_providers,
                        external_presets: &self.external_presets,
                        provider_order: &self.settings.provider_order,
                    },
                    &self.settings.current_provider,
                )?;
                prompt_custom_model_entry(renderer)?;
                Ok(RatatuiOutcome::FallbackToPlain)
            }
        }
    }

    fn handle_model_selection(&mut self, renderer: &mut AnsiRenderer, input: &str) -> Result<ModelPickerProgress> {
        if let Some(preset) = ExternalAcpPresetId::from_provider_id(input) {
            let detail = selection_from_external_preset(preset);
            return self.process_model_selection(renderer, detail);
        }
        let selection = match parse_model_selection(&self.settings.options, input, self.settings.vt_cfg.as_ref()) {
            Ok(detail) => detail,
            Err(err) => {
                renderer.line(MessageStyle::Error, &err.to_string())?;
                renderer.line(MessageStyle::Info, "Try again with '<provider> <model-id>'.")?;
                return Ok(ModelPickerProgress::InProgress);
            }
        };

        self.process_model_selection(renderer, selection)
    }

    fn storage_mode(&self) -> vtcode_config::auth::AuthCredentialsStoreMode {
        self.settings
            .vt_cfg
            .as_ref()
            .map(|cfg| cfg.agent.credential_storage_mode)
            .unwrap_or_default()
    }
}

pub(crate) use self::subagent::{SubagentModelSelection, pick_subagent_model};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::open_picker_for_test;
