//! Single source of truth for the hand-written (non-OpenRouter) model catalog.
//!
//! One `model_id_table!` invocation per provider file defines, per variant:
//! provider, canonical id string, the set of strings that parse to the
//! variant, display name, and description. The aggregator accessors below
//! delegate to the per-provider accessors in legacy row order instead of each
//! repeating a ~150-arm match.
//!
//! Deliberately NOT in the table:
//! - Generated OpenRouter variants (served by `openrouter_metadata()`).
//! - `Custom(provider, model)` (runtime strings).
//! - Parse preamble rules (ZAI shadow guards, `opencode*/` prefix routing,
//!   OpenRouter fallback) — those stay order-sensitive in `parse.rs`.
//!
//! A row omits `parse` when its canonical `id` is the string that parses to it
//! (the common case); the macro then derives that parse arm from `id`. A
//! non-empty `parse: [...]` replaces that arm: list the canonical `id` first,
//! then aliases. Write `parse: []` only for picker-only or prefix-routed rows:
//! - OpenCode Zen/Go variants parse only via their `opencode*/` prefixes; their
//!   bare ids intentionally resolve to the native variants.
//! - Qwen variants are picker-only; their ids resolve to the native
//!   DeepSeek/ZAI variants.
//!
//! Provider files are chained in legacy row order, which preserves the legacy
//! resolution where two rows share a parseable string (e.g. `gpt-oss-20b`
//! resolves to `OpenAIGptOss20b`, not `LlamaCppGptOss20b`). To add a provider:
//! create its row file with suffixed `fns:` names and append it to every
//! aggregator chain below.

use crate::models::Provider;

use super::ModelId;

#[macro_use]
mod macro_def;

mod anthropic;
mod copilot;
mod deepseek;
mod evolink;
mod gemini;
mod hugging_face;
mod llama_cpp;
mod merge_gateway;
mod meta;
mod mimo;
mod minimax;
mod mistral;
mod moonshot;
mod nvidia;
mod ollama;
mod openai;
mod opencode_go;
mod stepfun;
mod vercel;
mod xai;
mod zai;

impl ModelId {
    /// Canonical id string for table-backed variants; `None` for
    /// OpenRouter and `Custom` variants.
    pub(super) fn table_id(&self) -> Option<&'static str> {
        Self::table_id_gemini(self)
            .or_else(|| Self::table_id_openai(self))
            .or_else(|| Self::table_id_anthropic(self))
            .or_else(|| Self::table_id_copilot(self))
            .or_else(|| Self::table_id_deepseek(self))
            .or_else(|| Self::table_id_meta(self))
            .or_else(|| Self::table_id_nvidia(self))
            .or_else(|| Self::table_id_merge_gateway(self))
            .or_else(|| Self::table_id_mistral(self))
            .or_else(|| Self::table_id_hugging_face(self))
            .or_else(|| Self::table_id_stepfun(self))
            .or_else(|| Self::table_id_evolink(self))
            .or_else(|| Self::table_id_zai(self))
            .or_else(|| Self::table_id_mimo(self))
            .or_else(|| Self::table_id_moonshot(self))
            .or_else(|| Self::table_id_opencode_go(self))
            .or_else(|| Self::table_id_ollama(self))
            .or_else(|| Self::table_id_llama_cpp(self))
            .or_else(|| Self::table_id_minimax(self))
            .or_else(|| Self::table_id_xai(self))
            .or_else(|| Self::table_id_vercel(self))
    }

    /// Display name for table-backed variants.
    pub(super) fn table_display(&self) -> Option<&'static str> {
        Self::table_display_gemini(self)
            .or_else(|| Self::table_display_openai(self))
            .or_else(|| Self::table_display_anthropic(self))
            .or_else(|| Self::table_display_copilot(self))
            .or_else(|| Self::table_display_deepseek(self))
            .or_else(|| Self::table_display_meta(self))
            .or_else(|| Self::table_display_nvidia(self))
            .or_else(|| Self::table_display_merge_gateway(self))
            .or_else(|| Self::table_display_mistral(self))
            .or_else(|| Self::table_display_hugging_face(self))
            .or_else(|| Self::table_display_stepfun(self))
            .or_else(|| Self::table_display_evolink(self))
            .or_else(|| Self::table_display_zai(self))
            .or_else(|| Self::table_display_mimo(self))
            .or_else(|| Self::table_display_moonshot(self))
            .or_else(|| Self::table_display_opencode_go(self))
            .or_else(|| Self::table_display_ollama(self))
            .or_else(|| Self::table_display_llama_cpp(self))
            .or_else(|| Self::table_display_minimax(self))
            .or_else(|| Self::table_display_xai(self))
            .or_else(|| Self::table_display_vercel(self))
    }

    /// Description for table-backed variants.
    pub(super) fn table_description(&self) -> Option<&'static str> {
        Self::table_description_gemini(self)
            .or_else(|| Self::table_description_openai(self))
            .or_else(|| Self::table_description_anthropic(self))
            .or_else(|| Self::table_description_copilot(self))
            .or_else(|| Self::table_description_deepseek(self))
            .or_else(|| Self::table_description_meta(self))
            .or_else(|| Self::table_description_nvidia(self))
            .or_else(|| Self::table_description_merge_gateway(self))
            .or_else(|| Self::table_description_mistral(self))
            .or_else(|| Self::table_description_hugging_face(self))
            .or_else(|| Self::table_description_stepfun(self))
            .or_else(|| Self::table_description_evolink(self))
            .or_else(|| Self::table_description_zai(self))
            .or_else(|| Self::table_description_mimo(self))
            .or_else(|| Self::table_description_moonshot(self))
            .or_else(|| Self::table_description_opencode_go(self))
            .or_else(|| Self::table_description_ollama(self))
            .or_else(|| Self::table_description_llama_cpp(self))
            .or_else(|| Self::table_description_minimax(self))
            .or_else(|| Self::table_description_xai(self))
            .or_else(|| Self::table_description_vercel(self))
    }

    /// Provider for table-backed variants.
    pub(super) fn table_provider(&self) -> Option<Provider> {
        Self::table_provider_gemini(self)
            .or_else(|| Self::table_provider_openai(self))
            .or_else(|| Self::table_provider_anthropic(self))
            .or_else(|| Self::table_provider_copilot(self))
            .or_else(|| Self::table_provider_deepseek(self))
            .or_else(|| Self::table_provider_meta(self))
            .or_else(|| Self::table_provider_nvidia(self))
            .or_else(|| Self::table_provider_merge_gateway(self))
            .or_else(|| Self::table_provider_mistral(self))
            .or_else(|| Self::table_provider_hugging_face(self))
            .or_else(|| Self::table_provider_stepfun(self))
            .or_else(|| Self::table_provider_evolink(self))
            .or_else(|| Self::table_provider_zai(self))
            .or_else(|| Self::table_provider_mimo(self))
            .or_else(|| Self::table_provider_moonshot(self))
            .or_else(|| Self::table_provider_opencode_go(self))
            .or_else(|| Self::table_provider_ollama(self))
            .or_else(|| Self::table_provider_llama_cpp(self))
            .or_else(|| Self::table_provider_minimax(self))
            .or_else(|| Self::table_provider_xai(self))
            .or_else(|| Self::table_provider_vercel(self))
    }

    /// Resolve a bare model string to a table-backed variant. Providers are
    /// checked in legacy row order so shared strings keep legacy resolution.
    pub(super) fn parse_table(s: &str) -> Option<ModelId> {
        Self::parse_table_gemini(s)
            .or_else(|| Self::parse_table_openai(s))
            .or_else(|| Self::parse_table_anthropic(s))
            .or_else(|| Self::parse_table_copilot(s))
            .or_else(|| Self::parse_table_deepseek(s))
            .or_else(|| Self::parse_table_meta(s))
            .or_else(|| Self::parse_table_nvidia(s))
            .or_else(|| Self::parse_table_merge_gateway(s))
            .or_else(|| Self::parse_table_mistral(s))
            .or_else(|| Self::parse_table_hugging_face(s))
            .or_else(|| Self::parse_table_stepfun(s))
            .or_else(|| Self::parse_table_evolink(s))
            .or_else(|| Self::parse_table_zai(s))
            .or_else(|| Self::parse_table_mimo(s))
            .or_else(|| Self::parse_table_moonshot(s))
            .or_else(|| Self::parse_table_opencode_go(s))
            .or_else(|| Self::parse_table_ollama(s))
            .or_else(|| Self::parse_table_llama_cpp(s))
            .or_else(|| Self::parse_table_minimax(s))
            .or_else(|| Self::parse_table_xai(s))
            .or_else(|| Self::parse_table_vercel(s))
    }
}

#[cfg(test)]
mod tests;
