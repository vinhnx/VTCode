//! Remote/local preset merging and default preservation.

use super::*;

impl ModelsManager {
    /// Build available models by merging remote and local presets
    pub(super) fn build_available_models(&self, mut remote_models: Vec<ModelInfo>) -> Vec<ModelPreset> {
        // Sort by priority
        remote_models.sort_by_key(|a| a.priority);

        // Convert remote models to presets
        let remote_presets: Vec<ModelPreset> = remote_models.into_iter().map(Into::into).collect();
        let existing_presets = self.local_models.clone();
        let mut merged_presets = Self::merge_presets(remote_presets, existing_presets);
        merged_presets = self.filter_visible_models(merged_presets);

        // Ensure one default per provider
        self.ensure_defaults(&mut merged_presets);

        merged_presets
    }

    /// Filter to only visible models
    fn filter_visible_models(&self, models: Vec<ModelPreset>) -> Vec<ModelPreset> {
        models
            .into_iter()
            .filter(|model| model.show_in_picker && model.supported_in_api)
            .collect()
    }

    /// Merge remote and local presets, preferring remote when duplicates exist
    pub(super) fn merge_presets(
        remote_presets: Vec<ModelPreset>,
        existing_presets: Vec<ModelPreset>,
    ) -> Vec<ModelPreset> {
        if remote_presets.is_empty() {
            return existing_presets;
        }

        let remote_slugs: HashSet<String> = remote_presets.iter().map(|preset| preset.model.clone()).collect();

        let mut merged_presets = remote_presets;
        for mut preset in existing_presets {
            if remote_slugs.contains(&preset.model) {
                continue;
            }
            preset.is_default = false;
            merged_presets.push(preset);
        }

        merged_presets
    }

    /// Ensure there's at least one default model
    fn ensure_defaults(&self, presets: &mut [ModelPreset]) {
        let has_default = presets.iter().any(|p| p.is_default);
        if !has_default && let Some(first) = presets.first_mut() {
            first.is_default = true;
        }
    }
}
