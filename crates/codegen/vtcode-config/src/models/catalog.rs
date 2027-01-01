//! Capabilities and prices per provider route, generated from `docs/models.json`.

use crate::models::Provider;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelPricing {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelCatalogEntry {
    pub(crate) provider: &'static str,
    id: &'static str,
    pub display_name: &'static str,
    pub(crate) description: &'static str,
    pub context_window: usize,
    max_output_tokens: Option<usize>,
    pub reasoning: bool,
    pub reasoning_efforts: &'static [&'static str],
    pub(crate) is_pro: bool,
    pub lightweight_model: Option<&'static str>,
    pub tool_call: bool,
    pub(crate) vision: bool,
    pub input_modalities: &'static [&'static str],
    pub caching: bool,
    pub(crate) structured_output: bool,
    pub supports_sampling: bool,
    pub supports_logprobs: bool,
    pub(crate) prompt_cache_ttl: Option<&'static str>,
    pub prompt_contract: Option<&'static str>,
    pub pricing: ModelPricing,
}

impl ModelCatalogEntry {
    /// The model's documented output-token ceiling, when the catalog has one.
    #[must_use]
    pub fn max_output_tokens(&self) -> Option<usize> {
        self.max_output_tokens
    }
}

/// Every route, sorted by provider and then by id.
static ENTRIES: &[ModelCatalogEntry] = include!(concat!(env!("OUT_DIR"), "/model_capabilities.rs"));

fn provider_entries(provider: &str) -> &'static [ModelCatalogEntry] {
    let provider = provider.parse().map_or(provider, |known: Provider| known.name());
    let start = ENTRIES.partition_point(|entry| entry.provider < provider);
    let end = ENTRIES.partition_point(|entry| entry.provider <= provider);
    &ENTRIES[start..end]
}

/// The catalog entry for `id` on `provider`.
///
/// An exact match wins, because gateways store prefixed ids
/// (`openai/gpt-5.6-luna`). Otherwise a prefix that names the provider itself is
/// dropped, so `openai/gpt-5.6-luna` also resolves on `openai`. Any other prefix
/// stays unresolved: it must not inherit the bare model's capabilities.
pub fn model_catalog_entry(provider: &str, id: &str) -> Option<ModelCatalogEntry> {
    let entries = provider_entries(provider);
    let find = |id: &str| {
        entries
            .binary_search_by(|entry| entry.id.cmp(id))
            .ok()
            .map(|index| entries[index])
    };
    find(id).or_else(|| {
        let (prefix, bare) = id.split_once('/')?;
        prefix.eq_ignore_ascii_case(entries.first()?.provider).then(|| find(bare))?
    })
}

/// Catalog model ids for `provider`, or `None` when the catalog does not know it.
pub fn supported_models_for_provider(provider: &str) -> Option<Vec<&'static str>> {
    let entries = provider_entries(provider);
    (!entries.is_empty()).then(|| entries.iter().map(|entry| entry.id).collect())
}

/// Providers that have catalog entries, in name order.
pub fn catalog_provider_keys() -> Vec<&'static str> {
    let mut keys: Vec<_> = ENTRIES.iter().map(|entry| entry.provider).collect();
    keys.dedup();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ModelId;

    #[test]
    fn prefixed_request_model_resolves_on_bare_provider() {
        // Regression for `openai/gpt-5.6-luna` on provider `openai` resolving
        // to empty `supported:` and omitting reasoning effort: exact bare hit
        // and prefixed fallback must agree, while gateway prefixed entries
        // keep their exact match.
        let bare = model_catalog_entry("openai", "gpt-5.6-luna").expect("bare openai entry exists");
        let prefixed = model_catalog_entry("openai", "openai/gpt-5.6-luna").expect("prefixed fallback must resolve");
        assert_eq!(bare.reasoning_efforts, prefixed.reasoning_efforts);
        assert!(!prefixed.reasoning_efforts.is_empty());

        let gateway =
            model_catalog_entry("merge-gateway", "openai/gpt-5.6-luna").expect("gateway prefixed entry exists");
        assert!(!gateway.reasoning_efforts.is_empty());

        // Asymmetric boundary: unknown model stays missing on both shapes,
        // and an unrelated prefix must not resolve to the bare model.
        assert!(model_catalog_entry("openai", "no-such-model-xyz").is_none());
        assert!(model_catalog_entry("openai", "openai/no-such-model-xyz").is_none());
        assert!(model_catalog_entry("openai", "other-org/gpt-5.6-luna").is_none());
    }

    #[test]
    fn minimax_m4_catalog_has_effort_and_context_metadata() {
        let entry = model_catalog_entry("minimax", "MiniMax-M4").expect("MiniMax M4 catalog entry exists");

        assert_eq!(entry.context_window, 1_000_000);
        assert_eq!(entry.reasoning_efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(entry.input_modalities, ["text", "image"]);
        assert!(entry.reasoning);
        assert!(entry.tool_call);
    }

    #[test]
    fn generation_at_least_compares_numeric_components_across_families() {
        assert!(ModelId::GPT62Sol.generation_at_least("6.2"));
        assert!(ModelId::GPT62Astra.generation_at_least("6.1"));
        assert!(ModelId::GPT62Sol.generation_at_least("6"));
        assert!(ModelId::MergeGatewayOpenAIGpt62Sol.generation_at_least("6.2"));

        assert!(!ModelId::GPT61Sol.generation_at_least("6.2"));
        assert!(!ModelId::GPT6Sol.generation_at_least("6.2"));
        assert!(!ModelId::GPT56Sol.generation_at_least("6.2"));
        assert!(!ModelId::MergeGatewayDefaultRouting.generation_at_least("6.2"));
    }

    #[test]
    fn generation_sort_key_orders_versions_newest_first_and_keeps_ties_stable() {
        let mut models = vec![
            ModelId::GPT56Sol, // 5.6
            ModelId::GPT62Sol, // 6.2
            ModelId::GPT6Sol,  // 6
            ModelId::GPT61Sol, // 6.1
        ];
        models.sort_by_key(|model| model.generation_sort_key());
        assert_eq!(
            models,
            [
                ModelId::GPT62Sol,
                ModelId::GPT61Sol,
                ModelId::GPT6Sol,
                ModelId::GPT56Sol
            ]
        );

        // Equal generations keep their arrival order (stable sort).
        let mut ties = vec![ModelId::GPT6Luna, ModelId::GPT6Astra, ModelId::GPT6Sol]; // all "6"
        ties.sort_by_key(|model| model.generation_sort_key());
        assert_eq!(ties, [ModelId::GPT6Luna, ModelId::GPT6Astra, ModelId::GPT6Sol]);

        // Generations with no numeric component sort after versioned ones.
        let mut mixed = vec![ModelId::OllamaGptOss20b, ModelId::GPT6Sol]; // "oss", "6"
        mixed.sort_by_key(|model| model.generation_sort_key());
        assert_eq!(mixed, [ModelId::GPT6Sol, ModelId::OllamaGptOss20b]);
    }
}
