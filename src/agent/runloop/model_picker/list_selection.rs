//! Inline list selection on the picker state: which entry to preselect, and
//! how a submitted selection advances the picker.

use super::*;

impl ModelPickerState {
    pub fn handle_list_selection(
        &mut self,
        renderer: &mut AnsiRenderer,
        choice: InlineListSelection,
    ) -> Result<ModelPickerProgress> {
        match self.step {
            PickerStep::AwaitModel => match choice {
                InlineListSelection::Model(index) => {
                    let Some(option) = self.settings.options.get(index) else {
                        renderer.line(MessageStyle::Error, "Unable to locate the selected model option.")?;
                        return Ok(ModelPickerProgress::InProgress);
                    };
                    let detail = selection::selection_from_option_with_mode(option, self.storage_mode());
                    self.process_model_selection(renderer, detail)
                }
                InlineListSelection::DynamicModel(entry_index) => {
                    let Some(detail) = self.dynamic_models.dynamic_detail(entry_index) else {
                        renderer.line(MessageStyle::Error, "Unable to locate the selected dynamic model.")?;
                        return Ok(ModelPickerProgress::InProgress);
                    };
                    self.process_model_selection(renderer, detail)
                }
                InlineListSelection::CustomProvider(entry_index) => {
                    let Some(detail) = self.custom_providers.get(entry_index).cloned() else {
                        renderer.line(MessageStyle::Error, "Unable to locate the selected custom provider.")?;
                        return Ok(ModelPickerProgress::InProgress);
                    };
                    self.process_model_selection(renderer, detail)
                }
                InlineListSelection::ExternalProvider(entry_index) => {
                    let Some(detail) = self.external_presets.get(entry_index).cloned() else {
                        renderer.line(MessageStyle::Error, "Unable to locate the selected external agent.")?;
                        return Ok(ModelPickerProgress::InProgress);
                    };
                    self.process_model_selection(renderer, detail)
                }
                InlineListSelection::RefreshDynamicModels => Ok(ModelPickerProgress::NeedsRefresh),
                InlineListSelection::CustomModel => {
                    prompt_custom_model_entry(renderer)?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::Reasoning(_) => {
                    renderer.line(MessageStyle::Error, "Select a model before configuring reasoning effort.")?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::DisableReasoning => {
                    renderer.line(MessageStyle::Error, "Select a model before disabling reasoning.")?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::OpenAIServiceTier(_) => {
                    renderer.line(MessageStyle::Error, "Select a model before choosing a service tier.")?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::Theme(_) => {
                    renderer.line(MessageStyle::Error, CLOSE_THEME_MESSAGE)?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::ConfigAction(_)
                | InlineListSelection::SlashCommand(_)
                | InlineListSelection::Session(_)
                | InlineListSelection::SessionForkMode { .. }
                | InlineListSelection::FileConflictReload
                | InlineListSelection::FileConflictViewDiff
                | InlineListSelection::FileConflictAbort
                | InlineListSelection::RewindCheckpoint(_)
                | InlineListSelection::RewindAction(_)
                | InlineListSelection::AskUserChoice { .. }
                | InlineListSelection::RequestUserInputAnswer { .. }
                | InlineListSelection::PlanApprovalExecute
                | InlineListSelection::PlanApprovalFreshContext
                | InlineListSelection::PlanApprovalEditPlan
                | InlineListSelection::PlanApprovalDiscuss
                | InlineListSelection::PlanApprovalAutoAccept
                | InlineListSelection::PlanApprovalSwitchBuild
                | InlineListSelection::PlanApprovalSwitchAuto
                | InlineListSelection::ToolApproval(_)
                | InlineListSelection::ToolApprovalDenyOnce
                | InlineListSelection::ToolApprovalSession
                | InlineListSelection::ToolApprovalPermanent
                | InlineListSelection::ToolApprovalEnable => Ok(ModelPickerProgress::InProgress),
            },
            PickerStep::AwaitReasoning => match choice {
                InlineListSelection::Reasoning(level) => {
                    self.apply_reasoning_choice(renderer, reasoning_from_selection_string(&level))
                }
                InlineListSelection::DisableReasoning => self.apply_reasoning_off_choice(renderer),
                InlineListSelection::ConfigAction(action) if action == rendering::PICKER_BACK_ACTION => {
                    self.back_to_model_list(renderer)
                }
                InlineListSelection::OpenAIServiceTier(_) => {
                    renderer.line(
                        MessageStyle::Error,
                        "Reasoning selection is active. Choose a reasoning level or press Esc to cancel.",
                    )?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::Model(_)
                | InlineListSelection::DynamicModel(_)
                | InlineListSelection::CustomProvider(_)
                | InlineListSelection::RefreshDynamicModels
                | InlineListSelection::CustomModel
                | InlineListSelection::ToolApproval(_)
                | InlineListSelection::ToolApprovalDenyOnce
                | InlineListSelection::ToolApprovalSession
                | InlineListSelection::ToolApprovalPermanent => {
                    renderer.line(
                        MessageStyle::Error,
                        "Reasoning selection is active. Choose a reasoning level or press Esc to cancel.",
                    )?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::Theme(_) => {
                    renderer.line(MessageStyle::Error, CLOSE_THEME_MESSAGE)?;
                    Ok(ModelPickerProgress::InProgress)
                }
                _ => Ok(ModelPickerProgress::InProgress),
            },
            PickerStep::AwaitMiMoAuthMethod => match choice {
                InlineListSelection::ConfigAction(action) => {
                    if let Some(method_str) = action.strip_prefix("mimo-auth:") {
                        let auth_method = match method_str {
                            "token-plan" => MiMoAuthMethod::TokenPlan,
                            "pay-as-you-go" => MiMoAuthMethod::PayAsYouGo,
                            _ => {
                                renderer.line(MessageStyle::Error, "Unknown MiMo auth method selection.")?;
                                return Ok(ModelPickerProgress::InProgress);
                            }
                        };
                        self.selected_mimo_auth = Some(auth_method);
                        if let Some(ref mut selection) = self.selection {
                            selection.mimo_auth_method = Some(auth_method);
                            selection.env_key = auth_method.env_key().to_string();
                        }
                        self.finish_after_mimo_auth_method(renderer)
                    } else {
                        renderer.line(MessageStyle::Error, "Choose an auth method for MiMo or press Esc to cancel.")?;
                        Ok(ModelPickerProgress::InProgress)
                    }
                }
                _ => {
                    renderer.line(MessageStyle::Error, "Choose an auth method for MiMo or press Esc to cancel.")?;
                    Ok(ModelPickerProgress::InProgress)
                }
            },
            PickerStep::AwaitAnthropicSpeed => match choice {
                InlineListSelection::ConfigAction(action) if action == rendering::PICKER_BACK_ACTION => {
                    self.back_to_model_list(renderer)
                }
                InlineListSelection::ConfigAction(action) => self.handle_anthropic_speed(renderer, &action),
                _ => Ok(ModelPickerProgress::InProgress),
            },
            PickerStep::AwaitServiceTier => match choice {
                InlineListSelection::ConfigAction(action) if action == rendering::PICKER_BACK_ACTION => {
                    self.back_to_model_list(renderer)
                }
                InlineListSelection::OpenAIServiceTier(choice) => {
                    let service_tier = match choice {
                        OpenAIServiceTierChoice::ProjectDefault => None,
                        OpenAIServiceTierChoice::Flex => Some(OpenAIServiceTier::Flex),
                        OpenAIServiceTierChoice::Priority => Some(OpenAIServiceTier::Priority),
                        OpenAIServiceTierChoice::Ultrafast => Some(OpenAIServiceTier::Ultrafast),
                    };
                    self.apply_service_tier_choice(renderer, service_tier)
                }
                InlineListSelection::CustomModel
                | InlineListSelection::Model(_)
                | InlineListSelection::RefreshDynamicModels
                | InlineListSelection::DynamicModel(_)
                | InlineListSelection::CustomProvider(_)
                | InlineListSelection::ExternalProvider(_)
                | InlineListSelection::Reasoning(_)
                | InlineListSelection::DisableReasoning
                | InlineListSelection::ToolApproval(_)
                | InlineListSelection::ToolApprovalDenyOnce
                | InlineListSelection::ToolApprovalSession
                | InlineListSelection::ToolApprovalPermanent => {
                    renderer.line(
                        MessageStyle::Error,
                        "Service tier selection is active. Choose a value or press Esc to cancel.",
                    )?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::Theme(_) => {
                    renderer.line(MessageStyle::Error, CLOSE_THEME_MESSAGE)?;
                    Ok(ModelPickerProgress::InProgress)
                }
                InlineListSelection::ConfigAction(_)
                | InlineListSelection::SlashCommand(_)
                | InlineListSelection::Session(_)
                | InlineListSelection::SessionForkMode { .. }
                | InlineListSelection::FileConflictReload
                | InlineListSelection::FileConflictViewDiff
                | InlineListSelection::FileConflictAbort
                | InlineListSelection::RewindCheckpoint(_)
                | InlineListSelection::RewindAction(_)
                | InlineListSelection::AskUserChoice { .. }
                | InlineListSelection::RequestUserInputAnswer { .. }
                | InlineListSelection::PlanApprovalExecute
                | InlineListSelection::PlanApprovalFreshContext
                | InlineListSelection::PlanApprovalEditPlan
                | InlineListSelection::PlanApprovalDiscuss
                | InlineListSelection::PlanApprovalAutoAccept
                | InlineListSelection::PlanApprovalSwitchBuild
                | InlineListSelection::PlanApprovalSwitchAuto
                | InlineListSelection::ToolApprovalEnable => Ok(ModelPickerProgress::InProgress),
            },
            PickerStep::AwaitApiKey => {
                renderer.line(MessageStyle::Info, "Enter the API key in the input field or type 'skip'.")?;
                Ok(ModelPickerProgress::InProgress)
            }
            PickerStep::AwaitDecisionsProbe => match choice {
                InlineListSelection::ConfigAction(action) if action == rendering::PICKER_BACK_ACTION => {
                    self.back_to_model_list(renderer)
                }
                InlineListSelection::ConfigAction(action) if action == rendering::DECISIONS_PROBE_ENABLE_ACTION => {
                    self.apply_decisions_probe_choice(Some(true))
                }
                InlineListSelection::ConfigAction(action) if action == rendering::DECISIONS_PROBE_DISABLE_ACTION => {
                    self.apply_decisions_probe_choice(Some(false))
                }
                InlineListSelection::ConfigAction(action) if action == rendering::DECISIONS_PROBE_SKIP_ACTION => {
                    self.apply_decisions_probe_choice(None)
                }
                InlineListSelection::Theme(_) => {
                    renderer.line(MessageStyle::Error, CLOSE_THEME_MESSAGE)?;
                    Ok(ModelPickerProgress::InProgress)
                }
                _ => {
                    renderer.line(
                        MessageStyle::Error,
                        "Decisions selection is active. Choose an option or press Esc to cancel.",
                    )?;
                    Ok(ModelPickerProgress::InProgress)
                }
            },
        }
    }
    pub(super) fn preferred_model_selection(&self) -> Option<InlineListSelection> {
        let provider_key = self.settings.current_provider.trim();
        let model_key = self.settings.current_model.trim();
        if provider_key.is_empty() || model_key.is_empty() {
            return None;
        }

        if let Ok(provider) = Provider::from_str(provider_key) {
            if let Some(index) = find_option_index(provider, model_key, &self.settings.options) {
                return Some(InlineListSelection::Model(index));
            }
            for entry_index in self.dynamic_models.indexes_for(provider) {
                if let Some(detail) = self.dynamic_models.detail(*entry_index)
                    && detail.model_id.eq_ignore_ascii_case(model_key)
                {
                    return Some(InlineListSelection::DynamicModel(*entry_index));
                }
            }
        }

        for (entry_index, detail) in self.custom_providers.iter().enumerate() {
            if detail.provider_key.eq_ignore_ascii_case(provider_key) && detail.model_id.eq_ignore_ascii_case(model_key)
            {
                return Some(InlineListSelection::CustomProvider(entry_index));
            }
        }

        for (entry_index, detail) in self.external_presets.iter().enumerate() {
            if detail.provider_key.eq_ignore_ascii_case(provider_key) {
                return Some(InlineListSelection::ExternalProvider(entry_index));
            }
        }

        None
    }
}
