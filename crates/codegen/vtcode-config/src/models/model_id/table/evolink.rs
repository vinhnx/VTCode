//! `evolink` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_evolink,
        display: table_display_evolink,
        description: table_description_evolink,
        provider: table_provider_evolink,
        parse: parse_table_evolink,
    },
    EvolinkGpt56 {
        provider: Evolink,
        id: "evolink/gpt-5.6",
        display: "GPT-5.6 (Evolink)",
        description: "GPT-5.6 served through the Evolink gateway via OpenAI Chat Completions.",
    },
    EvolinkGpt56Sol {
        provider: Evolink,
        id: "evolink/gpt-5.6-sol",
        display: "GPT-5.6 Sol (Evolink)",
        description: "GPT-5.6 Sol served through the Evolink gateway via OpenAI Chat Completions.",
    },
    EvolinkGemini37Flash {
        provider: Evolink,
        id: "evolink/gemini-3.7-flash",
        // Legacy id removed from the catalog: keep persisted configs parseable.
        parse: ["evolink/gemini-3.7-flash", "evolink/gemini-3.1-pro-preview"],
        display: "Gemini 3.7 Flash (Evolink)",
        description: "Gemini 3.7 Flash served through the Evolink gateway via OpenAI Chat Completions.",
    },
    EvolinkMinimaxM3 {
        provider: Evolink,
        id: "evolink/MiniMax-M3",
        display: "MiniMax-M3 (Evolink)",
        description: "MiniMax-M3 frontier multimodal model served through the Evolink gateway.",
    },
    EvolinkClaudeSonnet5 {
        provider: Evolink,
        id: "evolink/claude-sonnet-5",
        // Legacy id removed from the catalog: keep persisted configs parseable.
        parse: ["evolink/claude-sonnet-5", "evolink/claude-haiku-4-5-20251001"],
        display: "Claude Sonnet 5 (Evolink)",
        description: "Claude Sonnet 5 served through the Evolink gateway via Anthropic Messages API.",
    },
    EvolinkClaudeOpus5 {
        provider: Evolink,
        id: "evolink/claude-opus-5",
        display: "Claude Opus 5 (Evolink)",
        description: "Claude Opus 5 served through the Evolink gateway via Anthropic Messages API.",
    },
    EvolinkClaudeOpus55 {
        provider: Evolink,
        id: "evolink/claude-opus-5-5",
        display: "Claude Opus 5.5 (Evolink)",
        description: "Claude Opus 5.5 served through the Evolink gateway via Anthropic Messages API.",
    },
    EvolinkClaudeSonnet56 {
        provider: Evolink,
        id: "evolink/claude-sonnet-5-6",
        display: "Claude Sonnet 5.6 (Evolink)",
        description: "Claude Sonnet 5.6 served through the Evolink gateway via Anthropic Messages API.",
    },
    EvolinkClaudeOpus56 {
        provider: Evolink,
        id: "evolink/claude-opus-5-6",
        display: "Claude Opus 5.6 (Evolink)",
        description: "Claude Opus 5.6 served through the Evolink gateway via Anthropic Messages API.",
    },
    // Z.AI models
}
