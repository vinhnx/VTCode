//! qwen_presets — provider preset definitions for qwen.

use super::super::ModelPreset;
use super::reasoning_preset;
use crate::config::constants::models::qwen;
use crate::config::models::Provider;
use crate::config::types::ReasoningEffortLevel;

pub(crate) fn qwen_presets() -> Vec<ModelPreset> {
    vec![ModelPreset {
        id: format!("qwen/{}", qwen::DEFAULT_MODEL),
        model: qwen::DEFAULT_MODEL.to_string(),
        display_name: "Qwen 3.6 Plus".to_string(),
        description: "Alibaba Cloud's balanced Qwen model with strong reasoning and coding performance".to_string(),
        provider: Provider::Qwen,
        default_reasoning_effort: ReasoningEffortLevel::High,
        supported_reasoning_efforts: vec![
            reasoning_preset(ReasoningEffortLevel::Low, "Fast, light reasoning"),
            reasoning_preset(ReasoningEffortLevel::High, "Balanced"),
            reasoning_preset(ReasoningEffortLevel::Max, "Maximum thinking"),
        ],
        is_default: true,
        upgrade: None,
        show_in_picker: true,
        supported_in_api: true,
        context_window: Some(131_072),
    }]
}
