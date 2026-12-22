//! `anthropic` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_anthropic,
        display: table_display_anthropic,
        description: table_description_anthropic,
        provider: table_provider_anthropic,
        parse: parse_table_anthropic,
    },
    ClaudeSonnet5 {
        provider: Anthropic,
        id: models::CLAUDE_SONNET_5,
        display: "Claude Sonnet 5",
        description: "Anthropic's best combination of speed and intelligence with adaptive thinking on by default, 1M context, and new tokenizer",
    },
    ClaudeSonnet55 {
        provider: Anthropic,
        id: models::CLAUDE_SONNET_5_5,
        display: "Claude Sonnet 5.5",
        description: "Latest Anthropic Sonnet with the best combination of speed and intelligence, adaptive thinking on by default, 1M context, 128K output, and `between_tools` as the lowest thinking setting",
    },
    ClaudeSonnet56 {
        provider: Anthropic,
        id: models::CLAUDE_SONNET_5_6,
        display: "Claude Sonnet 5.6",
        description: "Latest Anthropic Sonnet with the best combination of speed and intelligence, adaptive thinking always on, 1M context, 128K output, default effort medium",
    },
    ClaudeHaiku55 {
        provider: Anthropic,
        id: models::CLAUDE_HAIKU_5_5,
        display: "Claude Haiku 5.5",
        description: "High-volume latency-sensitive work for classification, routing, extraction, and subagents with adaptive thinking, 1M context, 128K output, and default effort medium",
    },
    ClaudeFable5 {
        provider: Anthropic,
        id: models::CLAUDE_FABLE_5,
        display: "Claude Fable 5",
        description: "Anthropic's most capable widely released model, for the most demanding reasoning and long-horizon agentic work",
    },
    ClaudeFable51 {
        provider: Anthropic,
        id: models::CLAUDE_FABLE_5_1,
        display: "Claude Fable 5.1",
        description: "Successor to Claude Fable 5 for demanding reasoning and long-horizon agentic work, adaptive thinking always on, 1M context, 128K output, cache reads at 1/4 cost",
    },
    ClaudeFable52 {
        provider: Anthropic,
        id: models::CLAUDE_FABLE_5_2,
        display: "Claude Fable 5.2",
        description: "Latest Claude Fable for demanding reasoning and long-horizon agentic work, adaptive thinking always on, 1M context, 128K output, default effort high",
    },
    ClaudeOpus5 {
        provider: Anthropic,
        id: models::CLAUDE_OPUS_5,
        display: "Claude Opus 5",
        description: "Anthropic's newest Opus-tier model with 1M context, thinking on by default, and full effort ladder support",
    },
    ClaudeOpus55 {
        provider: Anthropic,
        id: models::CLAUDE_OPUS_5_5,
        display: "Claude Opus 5.5",
        description: "Opus-tier successor for long-running agentic coding and knowledge work, adaptive thinking always on, 1M context, 128K output, default effort medium",
    },
    ClaudeOpus56 {
        provider: Anthropic,
        id: models::CLAUDE_OPUS_5_6,
        display: "Claude Opus 5.6",
        description: "Opus-tier successor for long-running agentic coding and knowledge work, adaptive thinking always on, 1M context, 128K output, default effort medium",
    },
    // GitHub Copilot models
}
