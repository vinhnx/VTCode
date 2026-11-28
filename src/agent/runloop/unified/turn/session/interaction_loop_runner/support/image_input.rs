//! Image-input capability checks and submitted-image rejection messages.

use super::*;

pub(crate) fn submitted_images_are_unsupported(
    input: &SubmittedInput,
    model_supports_vision: bool,
    workspace: &Path,
) -> bool {
    !model_supports_vision
        && (input.attachments.iter().any(vtcode_ui::tui::app::ContentPart::is_image)
            || vtcode_core::utils::at_pattern::input_may_parse_image_parts(&input.text, workspace))
}

pub(crate) fn selected_model_supports_image_input(
    provider_key: &str,
    model: &str,
    provider_supports_vision: bool,
) -> bool {
    let Some(provider) = parse_image_capability_provider(provider_key) else {
        return provider_supports_vision;
    };

    if let Some(input_modalities) = model_id_input_modalities_for_provider(provider, model) {
        return input_modalities.iter().any(|modality| modality.eq_ignore_ascii_case("image"));
    }

    let Some(resolved) = ModelResolver::resolve(Some(provider.as_ref()), model, &[], None) else {
        return provider_supports_vision;
    };
    let input_modalities = resolved.input_modalities();
    if input_modalities.is_empty() {
        return provider_supports_vision;
    }

    input_modalities.iter().any(|modality| modality.eq_ignore_ascii_case("image"))
}

fn parse_image_capability_provider(provider_key: &str) -> Option<Provider> {
    let trimmed = provider_key.trim();
    if let Ok(provider) = trimmed.parse::<Provider>() {
        return Some(provider);
    }

    // Runtime header labels may include the auth mode. Capability checks should
    // still use the selected provider's model metadata.
    trimmed.starts_with("OpenAI").then_some(Provider::OpenAI)
}

fn model_id_input_modalities_for_provider(provider: Provider, model: &str) -> Option<&'static [&'static str]> {
    for candidate in model_id_candidates(model) {
        let Ok(model_id) = candidate.parse::<ModelId>() else {
            continue;
        };
        if model_id.provider() != provider {
            continue;
        }
        let input_modalities = model_id.input_modalities();
        if !input_modalities.is_empty() {
            return Some(input_modalities);
        }
    }

    None
}

fn model_id_candidates(model: &str) -> Vec<String> {
    let trimmed = model.trim();
    let mut candidates = Vec::new();
    push_unique_candidate(&mut candidates, trimmed);

    let lower = trimmed.to_ascii_lowercase();
    push_unique_candidate(&mut candidates, &lower);

    if let Some((prefix, _)) = trimmed.split_once(" (") {
        let prefix = prefix.trim();
        push_unique_candidate(&mut candidates, prefix);
        let lower_prefix = prefix.to_ascii_lowercase();
        push_unique_candidate(&mut candidates, &lower_prefix);
    }

    candidates
}

fn push_unique_candidate(candidates: &mut Vec<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    if candidates.iter().any(|candidate| candidate == value) {
        return;
    }
    candidates.push(value.to_string());
}
