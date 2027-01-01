//! Built-in and user-defined model identifiers.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use super::{ModelCatalogEntry, ModelParseError, Provider, ProviderModelSupport, model_catalog_entry};
use crate::core::{CustomProviderConfig, ProviderOverrideConfig};

#[cfg(test)]
mod debug_tests;
#[cfg(test)]
mod from_config_tests;
#[cfg(test)]
mod provider_tests;
mod table;
#[cfg(test)]
mod tests;

pub use table::ModelId;
#[cfg(test)]
pub(super) use table::OPENROUTER_VARIANTS;

/// The fixed facts about one built-in model.
pub(super) struct ModelRow {
    pub(super) variant: ModelId,
    pub(super) provider: Provider,
    /// Id sent to the provider.
    pub(super) id: &'static str,
    /// Other strings that parse to this model.
    aliases: &'static [&'static str],
    /// Version, with the number first wherever there is one.
    pub(super) generation: &'static str,
    display: &'static str,
    description: &'static str,
    /// Cheaper, faster member of its family.
    efficient: bool,
    top_tier: bool,
}

impl ModelRow {
    const fn new(
        variant: ModelId,
        provider: Provider,
        id: &'static str,
        aliases: &'static [&'static str],
        generation: &'static str,
        display: &'static str,
        description: &'static str,
    ) -> Self {
        Self {
            variant,
            provider,
            id,
            aliases,
            generation,
            display,
            description,
            efficient: false,
            top_tier: false,
        }
    }

    const fn efficient(mut self) -> Self {
        self.efficient = true;
        self
    }

    const fn top_tier(mut self) -> Self {
        self.top_tier = true;
        self
    }
}

/// Every built-in model, in display order.
fn rows() -> impl Iterator<Item = &'static ModelRow> {
    table::HAND_WRITTEN.iter().chain(table::OPENROUTER)
}

/// Numeric components of a generation string, e.g. `v2.6` -> `[2, 6]`.
fn generation_components(generation: &str) -> Vec<u64> {
    let mut components = Vec::new();
    let mut digits = String::new();
    for character in generation.chars() {
        if character.is_ascii_digit() {
            digits.push(character);
        } else if !digits.is_empty() {
            components.push(digits.parse().unwrap_or_default());
            digits.clear();
        }
    }
    if !digits.is_empty() {
        components.push(digits.parse().unwrap_or_default());
    }
    components
}

#[cfg(test)]
pub(super) fn openrouter_rows() -> &'static [ModelRow] {
    table::OPENROUTER
}

impl ModelId {
    /// This model's row; `None` only for [`ModelId::Custom`].
    fn row(&self) -> Option<&'static ModelRow> {
        rows().find(|row| row.variant == *self)
    }

    /// The model identifier used in API calls and configuration.
    pub fn as_str(&self) -> Cow<'static, str> {
        match self {
            ModelId::Custom(_, model) => Cow::Owned(model.clone()),
            known => Cow::Borrowed(known.row().map_or("", |row| row.id)),
        }
    }

    /// Human-readable name.
    pub fn display_name(&self) -> Cow<'static, str> {
        match self.row() {
            Some(row) => Cow::Borrowed(row.display),
            None => self.as_str(),
        }
    }

    pub fn description(&self) -> Cow<'static, str> {
        Cow::Borrowed(self.row().map_or("User-defined model", |row| row.description))
    }

    /// Raw provider key for this model.
    ///
    /// A custom model keeps the user-declared key even when it is not a
    /// built-in [`Provider`]. Capability lookups must use this rather than
    /// [`Self::provider`], whose fallback would attribute a custom route to
    /// OpenAI's catalog.
    fn provider_key(&self) -> &str {
        match self {
            ModelId::Custom(provider_key, _) => provider_key,
            known => known.provider().name(),
        }
    }

    /// Get the provider for this model
    pub fn provider(&self) -> Provider {
        match self {
            ModelId::Custom(provider_key, _) => provider_key.parse().unwrap_or_default(),
            known => known.row().map_or(Provider::OpenRouter, |row| row.provider),
        }
    }

    /// The provider to ask about capabilities. A custom route whose key is not
    /// a built-in provider has none.
    fn capability_provider(&self) -> Option<Provider> {
        self.provider_key().parse().ok()
    }

    /// Whether this model supports configurable reasoning effort levels
    pub fn supports_reasoning_effort(&self) -> bool {
        self.capability_provider()
            .is_some_and(|provider| provider.supports_reasoning_effort(&self.as_str()))
    }

    /// Whether this model exposes structured reasoning output.
    pub fn supports_reasoning(&self) -> bool {
        self.capability_provider()
            .is_some_and(|provider| provider.supports_reasoning(&self.as_str()))
    }

    fn catalog_entry(&self) -> Option<ModelCatalogEntry> {
        model_catalog_entry(self.provider_key(), &self.as_str())
    }

    /// Preferred built-in lightweight sibling or lower-tier fallback for this model.
    pub fn preferred_lightweight_variant(&self) -> Option<Self> {
        let target = self.catalog_entry()?.lightweight_model?;
        let provider = self.provider();
        rows()
            .find(|row| row.provider == provider && row.id == target && row.variant != *self)
            .map(|row| row.variant.clone())
    }

    /// Attempt to find a non-reasoning variant for this model.
    pub fn non_reasoning_variant(&self) -> Option<Self> {
        if self.provider() != Provider::OpenRouter {
            return self
                .preferred_lightweight_variant()
                .filter(|candidate| !candidate.provider().supports_reasoning(&candidate.as_str()));
        }
        // OpenRouter ids read `vendor/model`: offer the same vendor's best non-reasoning model.
        let (vendor, _) = self.row()?.id.split_once('/')?;
        table::OPENROUTER
            .iter()
            .filter(|row| self.supports_reasoning() && row.id.split_once('/').is_some_and(|(other, _)| other == vendor))
            .filter(|row| !row.variant.supports_reasoning())
            .min_by_key(|row| (!row.efficient, row.display))
            .map(|row| row.variant.clone())
    }

    /// Check if this is an optimized/efficient variant
    pub fn is_efficient_variant(&self) -> bool {
        self.row().is_some_and(|row| row.efficient)
    }

    /// Check if this is a top-tier model
    pub fn is_top_tier(&self) -> bool {
        self.row().is_some_and(|row| row.top_tier)
    }

    /// Determine whether the model supports tool calls/function execution
    pub fn supports_tool_calls(&self) -> bool {
        self.catalog_entry().is_none_or(|entry| entry.tool_call)
    }

    /// Ordered list of supported input modalities when VT Code has metadata for this model.
    pub fn input_modalities(&self) -> &'static [&'static str] {
        self.catalog_entry().map_or(&[], |entry| entry.input_modalities)
    }

    /// Get the generation/version string for this model
    pub fn generation(&self) -> &'static str {
        self.row().map_or("unknown", |row| row.generation)
    }

    /// Whether this model's generation is at least `generation` by numeric
    /// components, e.g. `6.2` >= `6.1`, `6` < `6.2`. Models with no digits sort
    /// below every numeric generation.
    pub fn generation_at_least(&self, generation: &str) -> bool {
        generation_components(self.generation()) >= generation_components(generation)
    }

    /// Sort key that orders models by generation, newest first. Models without
    /// digits sort last, and equal keys keep their input order when used with a
    /// stable sort.
    pub fn generation_sort_key(&self) -> Reverse<Vec<u64>> {
        Reverse(generation_components(self.generation()))
    }

    /// Determine if this model supports optimized apply_patch tool
    pub fn supports_apply_patch_tool(&self) -> bool {
        false
    }

    /// Get recommended fallback models in order of preference
    pub fn fallback_models() -> Vec<ModelId> {
        vec![
            ModelId::ClaudeSonnet56,
            ModelId::ClaudeOpus56,
            ModelId::GPT56Sol,
            ModelId::Gemini38Flash,
            ModelId::OpenAIGptOss20b,
            ModelId::ZaiGlm53,
        ]
    }

    /// Get provider-specific defaults for single agent
    pub fn default_single_for_provider(provider: Provider) -> Self {
        let id = provider.default_model();
        match provider {
            Provider::OpenAI => ModelId::GPT56Sol,
            Provider::Anthropic => ModelId::ClaudeSonnet5,
            _ => rows()
                .find(|row| row.provider == provider && row.id == id)
                .map_or_else(|| ModelId::Custom(provider.to_string(), id.to_string()), |row| row.variant.clone()),
        }
    }

    /// Get all available models as a vector
    pub fn all_models() -> Vec<ModelId> {
        rows().map(|row| row.variant.clone()).collect()
    }

    /// Get all models for a specific provider
    pub fn models_for_provider(provider: Provider) -> Vec<ModelId> {
        Self::all_models()
            .into_iter()
            .filter(|model| model.provider() == provider)
            .collect()
    }

    /// Return all models including user-defined overrides from config.
    ///
    /// Merges the hardcoded model list with custom models defined in
    /// `[providers.<name>]` config sections. Custom models are appended
    /// as `ModelId::Custom` variants keyed by provider name.
    pub fn all_models_with_overrides(overrides: &BTreeMap<String, ProviderOverrideConfig>) -> Vec<ModelId> {
        let mut models = Self::all_models();
        for (provider_key, config) in overrides {
            for model_name in &config.models {
                let trimmed = model_name.trim().to_string();
                if !trimmed.is_empty() {
                    models.push(ModelId::Custom(provider_key.clone(), trimmed));
                }
            }
        }
        models
    }

    /// Resolve a model identifier against a configuration, falling back to
    /// [`ModelId::from_str`].
    ///
    /// Models declared under the active provider in `[providers.<name>]`
    /// overrides or by a `[[custom_providers]]` profile are represented as
    /// [`ModelId::Custom`]. Matching is scoped to the active provider to avoid
    /// mis-routing a model ID shared across providers, mirroring the catalog
    /// and custom-provider branches of the subagent resolution path.
    ///
    /// An active-provider declaration is authoritative when the catalog would
    /// attribute the same slug to a *different* provider — for example a custom
    /// gateway serving `gpt-5.6-sol`, a setup shown in `docs/config/models.md`.
    /// Catalog identity is still preferred for a declaration under the model's
    /// own provider, so no catalog metadata is lost there. Local-provider
    /// pass-through (arbitrary Ollama/llama.cpp IDs) is intentionally not
    /// handled here.
    pub fn from_config(
        model: &str,
        provider: &str,
        provider_overrides: &BTreeMap<String, ProviderOverrideConfig>,
        custom_providers: &[CustomProviderConfig],
    ) -> Result<Self, ModelParseError> {
        let trimmed = model.trim();
        let hinted_provider = provider.trim().parse::<Provider>().ok();
        let declared =
            Self::declared_custom_model(trimmed, provider, hinted_provider, provider_overrides, custom_providers);
        let catalog = Self::from_str(trimmed).ok();

        if let Some(declared) = &declared
            && catalog.as_ref().is_none_or(|parsed| Some(parsed.provider()) != hinted_provider)
        {
            return Ok(declared.clone());
        }
        if let Some(parsed) = catalog {
            return Ok(parsed);
        }
        if let Some(declared) = declared {
            return Ok(declared);
        }
        Self::from_str(trimmed)
    }

    /// Find a model explicitly declared by the active provider, keeping the
    /// same scoped matching rules as the resolution paths elsewhere.
    fn declared_custom_model(
        trimmed: &str,
        provider: &str,
        hinted_provider: Option<Provider>,
        provider_overrides: &BTreeMap<String, ProviderOverrideConfig>,
        custom_providers: &[CustomProviderConfig],
    ) -> Option<Self> {
        for (provider_key, override_cfg) in provider_overrides {
            let matches_hint = match hinted_provider {
                Some(active) => provider_key.parse::<Provider>().ok() == Some(active),
                None => provider_key.eq_ignore_ascii_case(provider.trim()),
            };
            if matches_hint && override_cfg.models.iter().any(|candidate| candidate.trim() == trimmed) {
                return Some(ModelId::Custom(provider_key.clone(), trimmed.to_owned()));
            }
        }
        for custom in custom_providers {
            if custom.name.eq_ignore_ascii_case(provider.trim())
                && custom.effective_models().iter().any(|candidate| candidate == trimmed)
            {
                return Some(ModelId::Custom(custom.name.to_lowercase(), trimmed.to_owned()));
            }
        }
        None
    }

    /// Newest top-tier model for a provider, resolved from the compiled catalog.
    ///
    /// Candidates sort by [`ModelId::generation_sort_key`] (newest first),
    /// then by within-generation tier rank, then (stable) catalog order.
    /// This keeps runtime defaults on SOTA without pinned per-generation
    /// constants: adding a newer top-tier model moves the default
    /// automatically, and a same-generation flagship tier (Anthropic Opus)
    /// wins over its sibling tiers instead of falling back to catalog order.
    /// Providers without a top-tier entry (local engines, niche vendors)
    /// return `None` so callers fall back to their curated `DEFAULT_MODEL`.
    pub(crate) fn latest_flagship(provider: Provider) -> Option<Self> {
        let mut candidates: Vec<Self> = Self::all_models()
            .into_iter()
            .filter(|model| model.provider() == provider && model.is_top_tier())
            .collect();
        candidates.sort_by_key(|model| (model.generation_sort_key(), Reverse(flagship_tier_rank(model))));
        candidates.into_iter().next()
    }
}

/// Within-generation tier rank for flagship selection. Only families with a
/// same-generation tier ladder need a rank today (Anthropic Claude: Opus is
/// the flagship tier, ahead of Fable and Sonnet); every other model ranks 0
/// and keeps the historical stable catalog-order tie-break.
fn flagship_tier_rank(model: &ModelId) -> u8 {
    match model {
        ModelId::ClaudeOpus5 | ModelId::ClaudeOpus55 | ModelId::ClaudeOpus56 => 40,
        ModelId::ClaudeFable5 | ModelId::ClaudeFable51 | ModelId::ClaudeFable52 => 30,
        ModelId::ClaudeSonnet5 | ModelId::ClaudeSonnet55 | ModelId::ClaudeSonnet56 => 20,
        ModelId::ClaudeHaiku55 => 10,
        _ => 0,
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_str())
    }
}

impl FromStr for ModelId {
    type Err = ModelParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // A retired snapshot that stored configurations may still name.
        const RETIRED_DEEPSEEK_FLASH: &str = "deepseek/deepseek-v4.1-flash-1017";

        let id = s.trim();
        if id == RETIRED_DEEPSEEK_FLASH {
            return Ok(ModelId::OpenRouterDeepSeekFlash);
        }
        // OpenRouter wins for the `vendor/model` ids it shares with the gateways.
        table::OPENROUTER
            .iter()
            .chain(table::HAND_WRITTEN)
            .find(|row| row.id == id || row.aliases.contains(&id))
            .map(|row| row.variant.clone())
            .ok_or_else(|| ModelParseError::InvalidModel(s.to_string()))
    }
}
