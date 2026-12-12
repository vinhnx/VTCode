//! `gemini` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_gemini,
        display: table_display_gemini,
        description: table_description_gemini,
        provider: table_provider_gemini,
        parse: parse_table_gemini,
    },

    // Gemini models
    Gemini38Flash {
        provider: Gemini,
        id: models::GEMINI_3_8_FLASH,
        display: "Gemini 3.8 Flash",
        description: "Most intelligent Flash for long-horizon SWE, autonomous agents, and complex enterprise workflows with 1M context and tunable thinking (low, medium, high)",
    },
    Gemini4Argon {
        provider: Gemini,
        id: models::GEMINI_4_ARGON,
        display: "Gemini 4 Argon",
        description: "Flagship reasoning model for the hardest coding, agentic, math, and science problems with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high)",
    },
    Gemini4Neon {
        provider: Gemini,
        id: models::GEMINI_4_NEON,
        display: "Gemini 4 Neon",
        description: "Frontier intelligence with fast end-to-end task completion for complex software engineering, knowledge work, and science, with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high, xhigh)",
    },
    Gemini4Hydrogen {
        provider: Gemini,
        id: models::GEMINI_4_HYDROGEN,
        display: "Gemini 4 Hydrogen",
        description: "Fast and efficient model for everyday coding and agentic workflows with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high, xhigh)",
    },
    Gemini4Carbon {
        provider: Gemini,
        id: models::GEMINI_4_CARBON,
        display: "Gemini 4 Carbon",
        description: "Strongest reasoning model for sustained agentic coding, multimodal knowledge work, scientific reasoning, and cybersecurity defense with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high)",
    },
    // OpenAI models
}
