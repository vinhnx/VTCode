//! Turns the model metadata in `docs/models.json` into Rust literals.
#![allow(missing_docs, reason = "A build script has no public API.")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

use anyhow::{Context as _, Result, ensure};
use indexmap::IndexMap;
use serde::Deserialize;

/// OpenRouter section of `docs/models.json`, for builds from a published crate.
const EMBEDDED_OPENROUTER_MODELS: &str = include_str!("build_data/openrouter_models.json");

#[derive(Deserialize)]
struct ProviderCatalog {
    #[serde(default)]
    default_model: String,
    #[serde(default)]
    models: IndexMap<String, Model>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    context: usize,
    #[serde(default, alias = "output_tokens")]
    max_output_tokens: Option<usize>,
    #[serde(default)]
    reasoning: bool,
    #[serde(default)]
    reasoning_efforts: Vec<String>,
    #[serde(default)]
    is_pro: bool,
    lightweight_model: Option<String>,
    #[serde(default = "enabled")]
    tool_call: bool,
    #[serde(default)]
    modalities: Modalities,
    #[serde(default)]
    capabilities: Capabilities,
    #[serde(default)]
    cost: Pricing,
    #[serde(default = "enabled")]
    supports_sampling: bool,
    #[serde(default = "enabled")]
    supports_logprobs: bool,
    prompt_cache_ttl: Option<String>,
    prompt_contract: Option<String>,
    vtcode: Option<BuiltIn>,
}

fn enabled() -> bool {
    true
}

#[derive(Default, Deserialize)]
struct Modalities {
    #[serde(default)]
    input: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Capabilities {
    caching: bool,
    context_caching: bool,
    structured_output: bool,
}

#[derive(Default, Deserialize)]
struct Pricing {
    input: Option<f64>,
    output: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
}

/// Marks an OpenRouter model that has a `ModelId` variant.
#[derive(Deserialize)]
struct BuiltIn {
    variant: String,
    constant: String,
    display: String,
    description: String,
    efficient: bool,
    top_tier: bool,
    generation: String,
}

fn main() -> Result<()> {
    let docs = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../../../docs/models.json");
    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    println!("cargo:rerun-if-changed=build_data/openrouter_models.json");

    let mut catalog: IndexMap<String, ProviderCatalog> = IndexMap::new();
    if docs.exists() {
        println!("cargo:rerun-if-changed={}", docs.display());
        let source = fs::read_to_string(&docs).with_context(|| format!("Failed to read {}", docs.display()))?;
        catalog = serde_json::from_str(&source).context("Failed to parse docs/models.json")?;
    }
    write_capabilities(&out_dir, &catalog)?;

    let mut openrouter: ProviderCatalog = match catalog.swap_remove("openrouter") {
        Some(openrouter) => openrouter,
        None => serde_json::from_str(EMBEDDED_OPENROUTER_MODELS)
            .context("Failed to parse the embedded OpenRouter model metadata")?,
    };
    openrouter.models.sort_keys();
    write_openrouter(&out_dir, &openrouter)
}

/// `{:?}` of a string, number, `Option` or slice of those is a Rust literal.
fn write_capabilities(out_dir: &Path, catalog: &IndexMap<String, ProviderCatalog>) -> Result<()> {
    let mut entries: Vec<(&str, &Model)> = catalog
        .iter()
        .flat_map(|(provider, section)| {
            let provider = if provider == "google" { "gemini" } else { provider };
            section.models.values().map(move |model| (provider, model))
        })
        .collect();
    entries.sort_by_key(|(provider, model)| (*provider, model.id.as_str()));

    let mut out = String::from("&[\n");
    for (provider, model) in entries {
        let input = &model.modalities.input;
        writeln!(
            out,
            "ModelCatalogEntry {{ provider: {provider:?}, id: {:?}, display_name: {:?}, description: {:?}, \
             context_window: {}, max_output_tokens: {:?}, reasoning: {}, reasoning_efforts: &{:?}, is_pro: {}, \
             lightweight_model: {:?}, tool_call: {}, vision: {}, input_modalities: &{input:?}, caching: {}, \
             structured_output: {}, supports_sampling: {}, supports_logprobs: {}, prompt_cache_ttl: {:?}, \
             prompt_contract: {:?}, pricing: ModelPricing {{ input: {:?}, output: {:?}, cache_read: {:?}, \
             cache_write: {:?} }} }},",
            model.id,
            model.name,
            model.description,
            model.context,
            model.max_output_tokens,
            model.reasoning,
            model.reasoning_efforts,
            model.is_pro,
            model.lightweight_model,
            model.tool_call,
            input.iter().any(|modality| modality == "image" || modality == "video"),
            model.capabilities.caching || model.capabilities.context_caching,
            model.capabilities.structured_output,
            model.supports_sampling,
            model.supports_logprobs,
            model.prompt_cache_ttl,
            model.prompt_contract,
            model.cost.input,
            model.cost.output,
            model.cost.cache_read,
            model.cost.cache_write,
        )?;
    }
    out.push(']');
    fs::write(out_dir.join("model_capabilities.rs"), out).context("Failed to write the model capabilities")
}

fn write_openrouter(out_dir: &Path, openrouter: &ProviderCatalog) -> Result<()> {
    let mut rows = String::from("&[\n");
    let mut constants = String::new();
    for model in openrouter.models.values() {
        let Some(built_in) = &model.vtcode else {
            println!("cargo:warning=Skipping OpenRouter model '{}' without vtcode metadata", model.id);
            continue;
        };
        let BuiltIn {
            variant,
            constant,
            display,
            description,
            efficient,
            top_tier,
            generation,
        } = built_in;
        writeln!(constants, "pub const {constant}: &str = {:?};", model.id)?;
        writeln!(
            rows,
            "ModelRow::new(ModelId::{variant}, Provider::OpenRouter, {:?}, &[], {generation:?}, {display:?}, \
             {description:?}){}{},",
            model.id,
            if *efficient { ".efficient()" } else { "" },
            if *top_tier { ".top_tier()" } else { "" },
        )?;
    }
    rows.push(']');

    let default = &openrouter.default_model;
    let ids = |keep: fn(&Model) -> bool| -> Vec<&str> {
        let built_in = openrouter.models.values().filter(|model| model.vtcode.is_some());
        built_in.filter(|model| keep(model)).map(|model| model.id.as_str()).collect()
    };
    let supported = ids(|_| true);
    ensure!(supported.contains(&default.as_str()), "default OpenRouter model '{default}' has no vtcode metadata");
    writeln!(constants, "pub const DEFAULT_MODEL: &str = {default:?};")?;
    writeln!(constants, "pub const SUPPORTED_MODELS: &[&str] = &{supported:?};")?;
    writeln!(constants, "pub const REASONING_MODELS: &[&str] = &{:?};", ids(|model| model.reasoning))?;
    writeln!(constants, "pub const TOOL_UNAVAILABLE_MODELS: &[&str] = &{:?};", ids(|model| !model.tool_call))?;

    fs::write(out_dir.join("openrouter_rows.rs"), rows).context("Failed to write the OpenRouter model rows")?;
    fs::write(out_dir.join("openrouter_constants.rs"), constants).context("Failed to write the OpenRouter constants")
}
