use anyhow::Result;
use std::fmt::Write;
use std::str::FromStr;

use vtcode_commons::modal_hints::MODEL_PICKER_NAVIGATE_FILTER;
use vtcode_commons::provider::ExternalAcpPresetId;
use vtcode_core::config::constants::ui;
use vtcode_core::config::models::{ModelId, Provider};
use vtcode_core::config::types::ReasoningEffortLevel;
use vtcode_core::config::validation::effective_model_context_window;
use vtcode_tui_runtime::ui::{InlineListItem, InlineListSearchConfig, InlineListSelection};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

use super::dynamic_models::DynamicModelRegistry;
use super::options::{ModelOption, option_indexes_for_provider};
use super::selection::SelectionDetail;
use crate::external_acp::{PresetSpec, PresetStatus};

mod prompts;
pub(super) use prompts::{
    DECISIONS_PROBE_DISABLE_ACTION, DECISIONS_PROBE_ENABLE_ACTION, DECISIONS_PROBE_SKIP_ACTION, back_to_model_list_row,
    is_openai_login_request, prompt_api_key_plain, prompt_custom_model_entry, prompt_decisions_probe_plain,
    prompt_mimo_auth_method_plain, prompt_reasoning_plain, prompt_service_tier_plain, render_decisions_probe_inline,
    render_mimo_auth_method_inline, render_openai_login_hint, render_reasoning_inline, render_service_tier_inline,
    show_secure_api_modal,
};

pub(super) const CLOSE_THEME_MESSAGE: &str = "Close the active model picker before selecting a theme.";
const STEP_ONE_TITLE: &str = "Model";
const STEP_TWO_TITLE: &str = "Reasoning";
const STEP_THREE_TITLE: &str = "Service Tier";
const STEP_FOUR_TITLE: &str = "Decisions Probe";

pub(super) const CUSTOM_PROVIDER_TITLE: &str = "Custom provider + model";
pub(super) const CUSTOM_PROVIDER_SUBTITLE: &str = "Provide the provider name and model identifier manually.";
const CURRENT_BADGE: &str = "Current";
/// Selection action for the "← Back to model list" row on follow-up steps.
pub(super) const PICKER_BACK_ACTION: &str = "model_picker:back";
const TOOLS_LABEL: &str = "Tools";
const NO_TOOLS_LABEL: &str = "No tools";
const CODEX_RUNTIME_NOTE: &str =
    "Codex app-server runtime is configured via /config codex, not the /model provider list.";

pub(super) const KEEP_CURRENT_DESCRIPTION: &str = "Retain the existing reasoning configuration.";

pub(super) fn model_search_value(
    provider: Provider,
    model_display: &str,
    model_id: &str,
    description: Option<&str>,
    extra_terms: &[String],
) -> String {
    let provider_label = provider.label();
    let provider_key = provider.as_ref();
    let mut value = String::with_capacity(128);
    write!(
        value,
        "{} {} {} {} {provider_key}/{model_id}",
        provider_label, provider_key, model_display, model_id
    )
    .unwrap();
    if let Some(description_text) = description {
        value.push(' ');
        value.push_str(description_text);
    }
    for term in extra_terms {
        if !term.trim().is_empty() {
            value.push(' ');
            value.push_str(term);
        }
    }
    value
}

fn is_current_model(provider: Provider, model_id: &str, current_provider: &str, current_model: &str) -> bool {
    provider.name_matches(current_provider.trim()) && model_id.eq_ignore_ascii_case(current_model.trim())
}

fn input_modalities_label(input_modalities: &[&str]) -> Option<String> {
    // Skip the default "text" modality — it is implied. Only surface non-text
    // modalities (image, file, audio, …) so a standard text+image model shows
    // just "image" instead of the verbose "Input: text, image".
    let non_text: Vec<&str> = input_modalities
        .iter()
        .copied()
        .filter(|modality| *modality != "text")
        .collect();
    if non_text.is_empty() {
        return None;
    }

    Some(non_text.join(", "))
}

fn compact_context_window_label(context_window_size: usize) -> String {
    if context_window_size >= 1_000_000 {
        format!("{}M context", context_window_size / 1_000_000)
    } else if context_window_size >= 1_000 {
        format!("{}K context", context_window_size / 1_000)
    } else {
        format!("{context_window_size} context")
    }
}

fn context_window_segment(provider: &str, model_id: &str) -> Option<String> {
    effective_model_context_window(provider, model_id)
        .ok()
        .flatten()
        .filter(|context_window_size| *context_window_size > 0)
        .map(compact_context_window_label)
}

fn static_model_capability_segments(option: &ModelOption) -> Vec<String> {
    let mut segments = Vec::new();
    if let Some(context_window) = context_window_segment(option.provider.as_ref(), &option.id) {
        segments.push(context_window);
    }

    if option.provider.is_local() {
        segments.push(vtcode_commons::local_backends::LOCAL_MODEL_BADGE.to_string());
    }

    if option.supports_reasoning {
        segments.push("Reasoning".to_string());
    }

    segments.push(if option.model.supports_tool_calls() {
        TOOLS_LABEL.to_string()
    } else {
        NO_TOOLS_LABEL.to_string()
    });

    if let Some(modalities) = input_modalities_label(option.model.input_modalities()) {
        segments.push(modalities);
    }

    segments
}

pub(super) fn static_model_search_terms(model: &ModelId, supports_reasoning: bool) -> Vec<String> {
    let mut terms = Vec::new();
    if supports_reasoning {
        terms.push("reasoning".to_string());
    }

    if model.supports_tool_calls() {
        terms.push("tools".to_string());
        terms.push("tool_call".to_string());
        terms.push("toolcall".to_string());
        terms.push("tool calling".to_string());
    } else {
        terms.push("no tools".to_string());
        terms.push("no-tools".to_string());
        terms.push("tool_call disabled".to_string());
    }

    let modalities = model.input_modalities();
    if !modalities.is_empty() {
        terms.push(format!("input {}", modalities.join(" ")));
        terms.push("modalities".to_string());
        terms.extend(modalities.iter().map(|modality| (*modality).to_string()));
    }

    terms
}

fn subtitle_from_segments(current: bool, segments: Vec<String>) -> Option<String> {
    // `Current` is a badge (tone `Current`), not subtitle text — metadata
    // stays dimmed and the eye lands on the badge/value first.
    let _ = current;
    if segments.is_empty() {
        None
    } else {
        Some(segments.join(ui::META_BULLET_SEPARATOR))
    }
}

/// Compose `"label • subtitle"` when a subtitle is present, falling back to just
/// `label` otherwise. Used by call sites that prefix the subtitle with a provider
/// label (inline subagent picker, plain picker, interaction choices).
pub(super) fn join_with_label(label: &str, subtitle: Option<String>) -> String {
    match subtitle {
        Some(s) if !s.is_empty() => format!("{label} • {s}"),
        _ => label.to_string(),
    }
}

pub(super) fn static_model_subtitle(
    option: &ModelOption,
    current_provider: &str,
    current_model: &str,
) -> Option<String> {
    subtitle_from_segments(
        is_current_model(option.provider, &option.id, current_provider, current_model),
        static_model_capability_segments(option),
    )
}

pub(super) fn dynamic_model_subtitle(
    provider: Provider,
    model_id: &str,
    reasoning_supported: bool,
    current_provider: &str,
    current_model: &str,
) -> Option<String> {
    let mut segments = Vec::new();
    if let Some(context_window) = context_window_segment(provider.as_ref(), model_id) {
        segments.push(context_window);
    }
    if provider.is_local() {
        segments.push(vtcode_commons::local_backends::LOCAL_MODEL_BADGE.to_string());
    }
    if reasoning_supported {
        segments.push("Reasoning".to_string());
    }

    subtitle_from_segments(is_current_model(provider, model_id, current_provider, current_model), segments)
}

fn is_current_custom_provider(provider_key: &str, model_id: &str, current_provider: &str, current_model: &str) -> bool {
    provider_key.trim().eq_ignore_ascii_case(current_provider.trim())
        && model_id.eq_ignore_ascii_case(current_model.trim())
}

fn custom_provider_subtitle(
    selection: &SelectionDetail,
    current_provider: &str,
    current_model: &str,
) -> Option<String> {
    let mut segments = Vec::new();
    if let Some(context_window) = selection
        .context_window
        .filter(|context_window_size| *context_window_size > 0)
        .map(compact_context_window_label)
    {
        segments.push(context_window);
    }
    if selection.reasoning_supported {
        segments.push("Reasoning".to_string());
    }

    subtitle_from_segments(
        is_current_custom_provider(&selection.provider_key, &selection.model_id, current_provider, current_model),
        segments,
    )
}

pub(super) fn custom_provider_picker_title(selection: &SelectionDetail) -> &str {
    &selection.model_display
}

pub(super) fn custom_provider_picker_subtitle(
    selection: &SelectionDetail,
    current_provider: &str,
    current_model: &str,
) -> String {
    join_with_label(&selection.provider_label, custom_provider_subtitle(selection, current_provider, current_model))
}

pub(super) fn external_preset_picker_title(selection: &SelectionDetail) -> String {
    format!("{} (external agent)", selection.provider_label)
}

pub(super) fn external_preset_picker_subtitle(selection: &SelectionDetail) -> String {
    let Some(preset) = ExternalAcpPresetId::from_provider_id(&selection.provider_key) else {
        return "External agent".to_string();
    };
    let spec = PresetSpec::for_id(preset);
    match spec.status {
        PresetStatus::Supported => {
            format!("External agent • starts on your next session • sign in inside the agent ({})", spec.login_hint)
        }
        PresetStatus::Deferred { reason } => format!("Not available yet: {reason}"),
    }
}

fn external_preset_search_value(selection: &SelectionDetail) -> String {
    format!(
        "{} external {}",
        selection.provider_label.to_ascii_lowercase(),
        selection.provider_key.to_ascii_lowercase()
    )
}

fn custom_provider_search_value(selection: &SelectionDetail) -> String {
    let mut value = format!(
        "{} {} {} {} custom provider openai compatible",
        selection.provider_label, selection.provider_key, selection.model_display, selection.model_id
    );
    if !selection.env_key.trim().is_empty() {
        value.push(' ');
        value.push_str(&selection.env_key);
    }
    value
}

pub(super) fn current_model_line(current_provider: &str, current_model: &str) -> String {
    if current_provider.trim().is_empty() || current_model.trim().is_empty() {
        return "Pick a model provider and model id.".to_string();
    }

    let provider_label = Provider::from_str(current_provider.trim())
        .map(|provider| provider.label().to_string())
        .unwrap_or_else(|_| current_provider.to_string());
    let base = format!("Current: {provider_label} / {current_model}");
    if let Some(context_window) = context_window_segment(current_provider, current_model) {
        format!("{base} • {context_window}")
    } else {
        base
    }
}

fn should_show_codex_runtime_note(current_provider: &str) -> bool {
    current_provider.trim().eq_ignore_ascii_case("codex")
}

pub(super) fn step_one_header_lines(current_provider: &str, current_model: &str) -> Vec<String> {
    let mut lines = vec![
        "Step 1 · Model".to_string(),
        current_model_line(current_provider, current_model),
    ];
    if should_show_codex_runtime_note(current_provider) {
        lines.push(CODEX_RUNTIME_NOTE.to_string());
    }
    lines
}

/// The list inputs shared by both step-one renderers.
pub(super) struct StepOneLists<'a> {
    pub(super) options: &'a [ModelOption],
    pub(super) dynamic_models: &'a DynamicModelRegistry,
    pub(super) custom_providers: &'a [SelectionDetail],
    pub(super) external_presets: &'a [SelectionDetail],
    pub(super) provider_order: &'a [Provider],
}

pub(super) fn render_step_one_inline(
    renderer: &mut AnsiRenderer,
    lists: StepOneLists<'_>,
    _current_reasoning: ReasoningEffortLevel,
    selected: Option<InlineListSelection>,
    current_provider: &str,
    current_model: &str,
) -> Result<()> {
    let StepOneLists {
        options,
        dynamic_models,
        custom_providers,
        external_presets,
        provider_order,
    } = lists;
    let estimated = options.len() + dynamic_models.entries.len() + custom_providers.len() + external_presets.len() + 2;
    let mut items = Vec::with_capacity(estimated);
    for &provider in provider_order {
        let provider_model_indexes = option_indexes_for_provider(provider);
        let dynamic_indexes = dynamic_models.indexes_for(provider);
        let has_error = dynamic_models.error_for(provider).is_some();
        let has_warning = dynamic_models.warning_for(provider).is_some();

        if provider_model_indexes.is_empty() && dynamic_indexes.is_empty() && !has_error && !has_warning {
            continue;
        }

        // Provider section header (non-selectable) so long model lists group
        // visually by vendor.
        items.push(vtcode_ui::design::list::group_header(provider.label()));

        for idx in provider_model_indexes {
            let Some(option) = options.get(*idx) else {
                continue;
            };
            let is_current = is_current_model(option.provider, &option.id, current_provider, current_model);
            let description = option.description.trim();
            let mut row = vtcode_ui::design::list::setting(
                option.display.clone(),
                static_model_subtitle(option, current_provider, current_model),
                (!description.is_empty()).then(|| description.to_string()),
                Some(InlineListSelection::Model(*idx)),
            );
            if is_current {
                row.badge = Some(CURRENT_BADGE.to_string());
                row.badge_tone = vtcode_commons::ui_protocol::InlineTone::Current;
            }
            row.search_value = Some(model_search_value(
                provider,
                &option.display,
                &option.id,
                Some(&option.description),
                &static_model_search_terms(&option.model, option.supports_reasoning),
            ));
            items.push(row);
        }

        if provider.is_dynamic() {
            for entry_index in dynamic_indexes {
                if let Some(detail) = dynamic_models.detail(*entry_index) {
                    let extra_terms = {
                        let mut terms = Vec::new();
                        if provider.is_local() {
                            terms.push("local".to_string());
                        }
                        if detail.reasoning_supported {
                            terms.push("reasoning".to_string());
                        }
                        terms
                    };
                    let mut row = vtcode_ui::design::list::setting(
                        detail.model_display.clone(),
                        dynamic_model_subtitle(
                            provider,
                            &detail.model_id,
                            detail.reasoning_supported,
                            current_provider,
                            current_model,
                        ),
                        None,
                        Some(InlineListSelection::DynamicModel(*entry_index)),
                    );
                    row.search_value =
                        Some(model_search_value(provider, &detail.model_display, &detail.model_id, None, &extra_terms));
                    items.push(row);
                }
            }

            if let Some(warning) = dynamic_models.warning_for(provider) {
                items.push(vtcode_ui::design::list::action(
                    format!("{} cache notice", provider.label()),
                    warning,
                    None,
                    vtcode_commons::ui_protocol::InlineTone::Warning,
                    Some(InlineListSelection::RefreshDynamicModels),
                ));
            }

            if dynamic_indexes.is_empty()
                && let Some(error) = dynamic_models.error_for(provider)
            {
                items.push(
                    vtcode_ui::design::list::action(
                        format!("{} unavailable", provider.label()),
                        error,
                        None,
                        vtcode_commons::ui_protocol::InlineTone::Warning,
                        Some(InlineListSelection::RefreshDynamicModels),
                    )
                    .with_search_value(format!("{} setup", provider.label().to_ascii_lowercase())),
                );
            }
        } else if provider == Provider::HuggingFace && provider_model_indexes.is_empty() {
            items.push(
                vtcode_ui::design::list::action(
                    "Custom Hugging Face model",
                    "Enter any HF model id (e.g., huggingface <org>/<model>)",
                    None,
                    vtcode_commons::ui_protocol::InlineTone::Accent,
                    Some(InlineListSelection::CustomModel),
                )
                .with_search_value("huggingface custom"),
            );
        }
    }

    if !custom_providers.is_empty() {
        for (index, selection) in custom_providers.iter().enumerate() {
            let mut row = vtcode_ui::design::list::setting(
                custom_provider_picker_title(selection).to_string(),
                Some(custom_provider_picker_subtitle(selection, current_provider, current_model)),
                None,
                Some(InlineListSelection::CustomProvider(index)),
            );
            row.search_value = Some(custom_provider_search_value(selection));
            items.push(row);
        }
    }

    for (index, selection) in external_presets.iter().enumerate() {
        let mut row = vtcode_ui::design::list::setting(
            external_preset_picker_title(selection),
            Some(external_preset_picker_subtitle(selection)),
            None,
            Some(InlineListSelection::ExternalProvider(index)),
        );
        row.search_value = Some(external_preset_search_value(selection));
        items.push(row);
    }

    items.push(divider_item());

    items.push(
        vtcode_ui::design::list::action(
            "Refresh dynamic model lists",
            "Re-query Copilot, LM Studio, and Ollama without closing the picker.",
            None,
            vtcode_commons::ui_protocol::InlineTone::Neutral,
            Some(InlineListSelection::RefreshDynamicModels),
        )
        .with_search_value("refresh dynamic models"),
    );

    items.push(
        vtcode_ui::design::list::action(
            CUSTOM_PROVIDER_TITLE,
            CUSTOM_PROVIDER_SUBTITLE,
            None,
            vtcode_commons::ui_protocol::InlineTone::Accent,
            Some(InlineListSelection::CustomModel),
        )
        .with_search_value("custom provider"),
    );

    let lines = step_one_header_lines(current_provider, current_model);

    let search = InlineListSearchConfig {
        label: String::new(),
        placeholder: Some("provider, name, id, or capability".to_string()),
        fuzzy: false,
    };
    renderer.show_list_modal_with_status(
        STEP_ONE_TITLE,
        lines,
        items,
        selected,
        Some(search),
        Some(MODEL_PICKER_NAVIGATE_FILTER.to_string()),
        None,
    );

    Ok(())
}

pub(super) fn render_step_one_plain(
    renderer: &mut AnsiRenderer,
    lists: StepOneLists<'_>,
    current_provider: &str,
) -> Result<()> {
    let StepOneLists {
        options,
        dynamic_models,
        custom_providers,
        external_presets,
        provider_order,
    } = lists;
    renderer.line(MessageStyle::Info, "Model picker: select the model you want to use.")?;
    renderer.line(MessageStyle::Info, "Type '<provider> <model-id>' to select a model.")?;
    renderer.line(MessageStyle::Info, "Type 'cancel' to exit the picker at any time.")?;
    renderer.line(MessageStyle::Info, "Type 'refresh' to re-query LM Studio and Ollama servers.")?;
    if should_show_codex_runtime_note(current_provider) {
        renderer.line(MessageStyle::Info, CODEX_RUNTIME_NOTE)?;
    }

    let mut first_section = true;
    for &provider in provider_order {
        let provider_model_indexes = option_indexes_for_provider(provider);
        if provider.is_local() {
            if !first_section {
                renderer.line(MessageStyle::Info, &provider_group_divider_line())?;
            }
            first_section = false;
            renderer.line(MessageStyle::Info, &format!("[{}]", provider.label()))?;
            for option_index in provider_model_indexes {
                let Some(option) = options.get(*option_index) else {
                    continue;
                };
                renderer.line(MessageStyle::Info, &format!("  {}", option.display))?;
                if let Some(subtitle) = static_model_subtitle(option, "", "") {
                    renderer.line(MessageStyle::Info, &format!("      {subtitle}"))?;
                }
                renderer.line(MessageStyle::Info, &format!("      {}", option.description))?;
            }

            if let Some(warning) = dynamic_models.warning_for(provider) {
                renderer.line(MessageStyle::Info, &format!("      note: {warning}"))?;
            }
            let dynamic_indexes = dynamic_models.indexes_for(provider);
            let provider_label = provider.label();
            if dynamic_indexes.is_empty() {
                if let Some(error) = dynamic_models.error_for(provider) {
                    renderer.line(
                        MessageStyle::Warning,
                        &format!("{provider_label} server not reachable ({error}) • Setup instructions:"),
                    )?;
                    for line in provider.local_install_instructions().unwrap_or("").lines() {
                        renderer.line(MessageStyle::Info, &format!("      {line}"))?;
                    }
                }
            } else {
                for entry_index in dynamic_indexes {
                    if let Some(detail) = dynamic_models.detail(*entry_index) {
                        renderer.line(MessageStyle::Info, &format!("  {}", detail.model_display))?;
                        if let Some(subtitle) =
                            dynamic_model_subtitle(provider, &detail.model_id, detail.reasoning_supported, "", "")
                        {
                            renderer.line(MessageStyle::Info, &format!("      {subtitle}"))?;
                        }
                        renderer
                            .line(MessageStyle::Info, &format!("      Locally available {provider_label} model"))?;
                    }
                }
            }
        } else if provider == Provider::HuggingFace {
            if !first_section {
                renderer.line(MessageStyle::Info, &provider_group_divider_line())?;
            }
            first_section = false;
            renderer.line(MessageStyle::Info, &format!("[{}]", provider.label()))?;
            renderer.line(MessageStyle::Info, &format!("      Docs: {HUGGINGFACE_DOCS_URL}"))?;
            for option_index in provider_model_indexes {
                let Some(option) = options.get(*option_index) else {
                    continue;
                };
                renderer.line(MessageStyle::Info, &format!("  {}", option.display))?;
                if let Some(subtitle) = static_model_subtitle(option, "", "") {
                    renderer.line(MessageStyle::Info, &format!("      {subtitle}"))?;
                }
                renderer.line(MessageStyle::Info, &format!("      {}", option.description))?;
            }
        } else {
            if provider_model_indexes.is_empty() {
                continue;
            }
            if !first_section {
                renderer.line(MessageStyle::Info, &provider_group_divider_line())?;
            }
            first_section = false;
            renderer.line(MessageStyle::Info, &format!("[{}]", provider.label()))?;
            for option_index in provider_model_indexes {
                let Some(option) = options.get(*option_index) else {
                    continue;
                };
                renderer.line(MessageStyle::Info, &format!("  {}", option.display))?;
                if let Some(subtitle) = static_model_subtitle(option, "", "") {
                    renderer.line(MessageStyle::Info, &format!("      {subtitle}"))?;
                }
                renderer.line(MessageStyle::Info, &format!("      {}", option.description))?;
            }
        }
    }

    if !custom_providers.is_empty() {
        if !first_section {
            renderer.line(MessageStyle::Info, &provider_group_divider_line())?;
        }
        renderer.line(MessageStyle::Info, "[Custom providers]")?;
        for selection in custom_providers {
            renderer.line(MessageStyle::Info, &format!("  {}", custom_provider_picker_title(selection)))?;
            let subtitle = custom_provider_picker_subtitle(selection, "", "");
            renderer.line(MessageStyle::Info, &format!("      {subtitle}"))?;
        }
    }

    if !external_presets.is_empty() {
        renderer.line(MessageStyle::Info, "")?;
        renderer.line(MessageStyle::Info, "[External agents]")?;
        for selection in external_presets {
            renderer.line(MessageStyle::Info, &format!("  {}", external_preset_picker_title(selection)))?;
            let subtitle = external_preset_picker_subtitle(selection);
            renderer.line(MessageStyle::Info, &format!("      {subtitle}"))?;
        }
    }

    Ok(())
}

const HUGGINGFACE_DOCS_URL: &str = "https://huggingface.co/docs/inference-providers";

/// Full-width, non-selectable separator between the provider list and the
/// trailing action rows. An empty title is the canonical untitled divider:
/// `is_divider_title` accepts it and the renderer expands it to content width.
pub(super) fn divider_item() -> InlineListItem {
    vtcode_ui::design::list::group_divider()
}

fn provider_group_divider_line() -> String {
    let modal_width = usize::from(ui::MODAL_MIN_WIDTH);
    let title_width = STEP_ONE_TITLE.chars().count();
    let divider_width = modal_width.max(title_width);
    ui::INLINE_USER_MESSAGE_DIVIDER_SYMBOL.repeat(divider_width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_model_matches_through_provider_alias_and_model_id_casing() {
        assert!(
            is_current_model(Provider::Gemini, "gemini-3-flash", "google", "gemini-3-flash"),
            "the `google` alias resolves to the same route as `gemini`"
        );
        assert!(
            is_current_model(Provider::Ollama, "qwen3-coder", "OLLAMA", " QWEN3-CODER "),
            "provider and model comparison ignore casing and surrounding whitespace"
        );
    }

    #[test]
    fn current_model_rejects_other_provider_or_model_routes() {
        assert!(!is_current_model(Provider::Gemini, "gemini-3-flash", "openai", "gemini-3-flash"));
        assert!(!is_current_model(Provider::Gemini, "gemini-3-pro", "google", "gemini-3-flash"));
    }
}
