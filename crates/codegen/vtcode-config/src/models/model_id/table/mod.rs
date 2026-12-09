//! Single source of truth for the hand-written (non-OpenRouter) model catalog.
//!
//! One `model_id_table!` invocation defines, per variant: provider, canonical id
//! string, the set of strings that parse to the variant, display name, and
//! description. The accessor modules (`as_str`, `display`, `description`,
//! `provider`, `parse`) delegate here instead of each repeating a ~100-arm match.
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
//! Row order matters only where two rows share a parseable string; rows are kept
//! in enum declaration order, which preserves the legacy resolution (e.g.
//! `gpt-oss-20b` resolves to `OpenAIGptOss20b`, not `LlamaCppGptOss20b`).

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

#[macro_use]
mod macro_def;

model_id_table! {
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
    GPT62Astra {
        provider: OpenAI,
        id: models::openai::GPT_6_2_ASTRA,
        display: "GPT-6.2 Astra",
        description: "Most capable model for hardest end-to-end work with complex reasoning, coding, computer use, document creation, and Multi-agent delegation",
    },
    GPT62Sol {
        provider: OpenAI,
        id: models::openai::GPT_6_2_SOL,
        display: "GPT-6.2 Sol",
        description: "Go-to model for everyday work from coding to agents at scale, with Multi-agent delegation",
    },
    GPT6Astra {
        provider: OpenAI,
        id: models::openai::GPT_6_ASTRA,
        display: "GPT-6 Astra",
        description: "Most capable model for hardest end-to-end work with complex reasoning, coding, computer use, research, and document creation",
    },
    GPT6Sol {
        provider: OpenAI,
        id: models::openai::GPT_6_SOL,
        display: "GPT-6 Sol",
        description: "Cost-efficient high-end model in the GPT-6 series for demanding professional work",
    },
    GPT61Sol {
        provider: OpenAI,
        id: models::openai::GPT_6_1_SOL,
        display: "GPT-6.1 Sol",
        description: "Near-Astra performance for complex coding, computer use, and professional work at a lower cost",
    },
    GPT61Terra {
        provider: OpenAI,
        id: models::openai::GPT_6_1_TERRA,
        display: "GPT-6.1 Terra",
        description: "Fast, efficient model for visual reasoning, precise computer use, and clear, natural writing",
    },
    GPT6Luna {
        provider: OpenAI,
        id: models::openai::GPT_6_LUNA,
        display: "GPT-6 Luna",
        description: "Fast cost-efficient model in the GPT-6 series for high-volume latency-sensitive workloads",
    },
    GPT56Sol {
        provider: OpenAI,
        id: models::openai::GPT_5_6_SOL,
        parse: [models::openai::GPT_5_6_SOL, models::openai::GPT_5_6, models::GPT],
        display: "GPT-5.6 Sol",
        description: "Frontier model for complex professional work in the GPT-5.6 family",
    },
    GPT56Terra {
        provider: OpenAI,
        id: models::openai::GPT_5_6_TERRA,
        display: "GPT-5.6 Terra",
        description: "GPT-5.6 model that balances intelligence and cost",
    },
    GPT56Luna {
        provider: OpenAI,
        id: models::openai::GPT_5_6_LUNA,
        display: "GPT-5.6 Luna",
        description: "GPT-5.6 model optimized for cost-sensitive workloads",
    },
    OpenAIGptOss20b {
        provider: OpenAI,
        id: models::openai::GPT_OSS_20B,
        display: "GPT-OSS 20B",
        description: "OpenAI's open-source 20B parameter GPT-OSS model using harmony tokenization",
    },
    OpenAIGptOss120b {
        provider: OpenAI,
        id: models::openai::GPT_OSS_120B,
        display: "GPT-OSS 120B",
        description: "OpenAI's open-source 120B parameter GPT-OSS model using harmony tokenization",
    },
    // Anthropic models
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
    // GitHub Copilot models
    CopilotAuto {
        provider: Copilot,
        id: models::copilot::AUTO,
        display: "GitHub Copilot Auto",
        description: "GitHub Copilot preview provider with automatic model selection via the official Copilot CLI",
    },
    CopilotGPT52Codex {
        provider: Copilot,
        id: models::copilot::GPT_5_CODEX,
        display: "GitHub Copilot GPT-5.2 Codex",
        description: "GitHub Copilot GPT-5.2 Codex option for agentic software engineering workflows",
    },
    CopilotGPT51CodexMax {
        provider: Copilot,
        id: models::copilot::GPT_5_1_CODEX_MAX,
        display: "GitHub Copilot GPT-5.1 Codex Max",
        description: "GitHub Copilot GPT-5.1 Codex Max option for longer-running engineering tasks",
    },
    CopilotGPT54 {
        provider: Copilot,
        id: models::copilot::GPT_5_4,
        display: "GitHub Copilot GPT-5.4",
        description: "GitHub Copilot GPT-5.4 option for complex professional work and long context",
    },
    CopilotGPT54Mini {
        provider: Copilot,
        id: models::copilot::GPT_5_4_MINI,
        display: "GitHub Copilot GPT-5.4 Mini",
        description: "GitHub Copilot GPT-5.4 Mini option for faster, lighter-weight tasks",
    },
    // DeepSeek models
    DeepSeekFlash {
        provider: DeepSeek,
        id: models::deepseek::DEEPSEEK_FLASH,
        display: "DeepSeek V4.1 Flash",
        description: "Latest flash model with improved reasoning, efficiency, and agent capabilities",
    },
    // Official Meta AI models
    MetaMuseSpark13 {
        provider: Meta,
        id: models::meta::MUSE_SPARK_1_3,
        display: "Muse Spark 1.3 (Meta AI)",
        description: "Official Meta AI Muse Spark 1.3 Standard-tier flagship tuned for agentic workflows with always-on reasoning and long context",
    },
    MetaMuseSpark13Contributor {
        provider: Meta,
        id: models::meta::MUSE_SPARK_1_3_CONTRIBUTOR,
        display: "Muse Spark 1.3 Contributor (Meta AI)",
        description: "Official Meta AI Muse Spark 1.3 Contributor-tier variant with always-on reasoning and long context",
    },
    MetaMuseWonder10 {
        provider: Meta,
        id: models::meta::MUSE_WONDER_1_0,
        display: "Muse Wonder 1.0 (Meta AI)",
        description: "Meta Muse Wonder frontier model for coding, long-running agents, and advanced computer use with Active Memory and Active Focus",
    },
    MetaMuseWonderFull10 {
        provider: Meta,
        id: models::meta::MUSE_WONDER_FULL_1_0,
        display: "Muse Wonder Full 1.0 (Meta AI)",
        description: "Meta's most advanced Muse Wonder Full model for critical workflows with SOTA agentic and coding performance",
    },
    MetaMuseEmber11 {
        provider: Meta,
        id: models::meta::MUSE_EMBER_1_1,
        display: "Muse Ember 1.1 (Meta AI)",
        description: "Official Meta AI Muse Ember 1.1 efficient execution model for high-volume sub-agent tasks, tool calls, routing, and long-context multimodal work with always-on reasoning; improved agents, coding, and multimodal work over Muse Ember 1.0",
    },
    MetaMuseEmber10 { provider: Meta, id: models::meta::MUSE_EMBER_1_0, parse: [models::meta::MUSE_EMBER_1_0], display: "Muse Ember 1.0 (Meta AI)", description: "Official Meta AI Muse Ember efficient execution model for high-volume sub-agent tasks, tool calls, routing, and long-context multimodal work with always-on reasoning" },
    // NVIDIA NIM models
    NvidiaNemotron3Ultra550bA55b {
        provider: NVIDIA,
        id: models::nvidia::NEMOTRON_3_ULTRA_550B_A55B,
        display: "Nemotron 3 Ultra (NVIDIA)",
        description: "NVIDIA's flagship Nemotron 3 Ultra model for long-context agentic reasoning, coding, planning, and tool use via NVIDIA NIM",
    },
    NvidiaNemotron3Super120bA12b {
        provider: NVIDIA,
        id: models::nvidia::NEMOTRON_3_SUPER_120B_A12B,
        display: "Nemotron 3 Super (NVIDIA)",
        description: "Efficient NVIDIA Nemotron 3 Super model for long-context reasoning, agentic workflows, and tool use via NVIDIA NIM",
    },
    NvidiaNemotron3Nano30bA3b {
        provider: NVIDIA,
        id: models::nvidia::NEMOTRON_3_NANO_30B_A3B,
        display: "Nemotron 3 Nano (NVIDIA)",
        description: "Efficient NVIDIA Nemotron 3 Nano model for coding, reasoning, instruction following, and tool use via NVIDIA NIM",
    },
    // Merge Gateway routes
    MergeGatewayDefaultRouting {
        provider: MergeGateway,
        id: models::merge_gateway::DEFAULT_ROUTING,
        display: "Default Routing (Merge Gateway)",
        description: "Merge Gateway's automatic route selection across configured model vendors",
    },
    MergeGatewayOpenAIGpt62Astra {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_2_ASTRA,
        display: "GPT-6.2 Astra (Merge Gateway)",
        description: "OpenAI GPT-6.2 Astra accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt62Sol {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_2_SOL,
        display: "GPT-6.2 Sol (Merge Gateway)",
        description: "OpenAI GPT-6.2 Sol accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayAnthropicClaudeOpus5 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_OPUS_5,
        display: "Claude Opus 5 (Merge Gateway)",
        description: "Anthropic Claude Opus 5 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayAnthropicClaudeOpus55 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_OPUS_5_5,
        display: "Claude Opus 5.5 (Merge Gateway)",
        description: "Anthropic Claude Opus 5.5 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayAnthropicClaudeSonnet5 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_SONNET_5,
        display: "Claude Sonnet 5 (Merge Gateway)",
        description: "Anthropic Claude Sonnet 5 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayAnthropicClaudeSonnet55 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_SONNET_5_5,
        display: "Claude Sonnet 5.5 (Merge Gateway)",
        description: "Anthropic Claude Sonnet 5.5 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayDeepseekFlash {
        provider: MergeGateway,
        id: models::merge_gateway::DEEPSEEK_FLASH,
        display: "DeepSeek V4.1 Flash 1017 (Merge Gateway)",
        description: "DeepSeek V4.1 Flash 1017 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayXaiGrok46 {
        provider: MergeGateway,
        id: models::merge_gateway::XAI_GROK_4_6,
        display: "Grok 4.6 (Merge Gateway)",
        description: "xAI Grok 4.6 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayXaiGrok47 {
        provider: MergeGateway,
        id: models::merge_gateway::XAI_GROK_4_7,
        display: "Grok 4.7 (Merge Gateway)",
        description: "xAI Grok 4.7 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayMinimaxH3 {
        provider: MergeGateway,
        id: models::merge_gateway::MINIMAX_H3,
        display: "MiniMax H3 (Merge Gateway)",
        description: "MiniMax H3 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayMinimaxM31Flash {
        provider: MergeGateway,
        id: models::merge_gateway::MINIMAX_M3_1_FLASH,
        display: "MiniMax M3.1 Flash (Merge Gateway)",
        description: "MiniMax M3.1 Flash accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayMoonshotKimiK3 {
        provider: MergeGateway,
        id: models::merge_gateway::MOONSHOT_KIMI_K3,
        display: "Kimi K3 (Merge Gateway)",
        description: "Moonshot Kimi K3 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayMoonshotKimiK31Pro {
        provider: MergeGateway,
        id: models::merge_gateway::MOONSHOT_KIMI_K3_1_PRO,
        display: "Kimi K3.1 Pro (Merge Gateway)",
        description: "Moonshot Kimi K3.1 Pro accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayThinkingMachinesInkling {
        provider: MergeGateway,
        id: models::merge_gateway::THINKINGMACHINES_INKLING,
        display: "Inkling (Merge Gateway)",
        description: "Thinking Machines Inkling accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayZaiGlm53Flash {
        provider: MergeGateway,
        id: models::merge_gateway::ZAI_GLM_5_3_FLASH,
        display: "GLM-5.3 Flash (Merge Gateway)",
        description: "Z.AI GLM-5.3 Flash efficient multimodal model via Merge Gateway",
    },
    MergeGatewayZaiGlm53Flashx {
        provider: MergeGateway,
        id: models::merge_gateway::ZAI_GLM_5_3_FLASHX,
        display: "GLM-5.3 FlashX (Merge Gateway)",
        description: "Z.AI GLM-5.3 FlashX high-speed efficient multimodal model via Merge Gateway",
    },
    MergeGatewayOpenAIGpt56Luna {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_5_6_LUNA,
        display: "GPT-5.6 Luna (Merge Gateway)",
        description: "OpenAI GPT-5.6 Luna accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt56Sol {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_5_6_SOL,
        display: "GPT-5.6 Sol (Merge Gateway)",
        description: "OpenAI GPT-5.6 Sol accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt56Terra {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_5_6_TERRA,
        display: "GPT-5.6 Terra (Merge Gateway)",
        description: "OpenAI GPT-5.6 Terra accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt6Astra {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_ASTRA,
        display: "GPT-6 Astra (Merge Gateway)",
        description: "OpenAI GPT-6 Astra accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt6Sol {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_SOL,
        display: "GPT-6 Sol (Merge Gateway)",
        description: "OpenAI GPT-6 Sol accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt61Sol {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_1_SOL,
        display: "GPT-6.1 Sol (Merge Gateway)",
        description: "OpenAI GPT-6.1 Sol accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt61Terra {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_1_TERRA,
        display: "GPT-6.1 Terra (Merge Gateway)",
        description: "OpenAI GPT-6.1 Terra accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayOpenAIGpt6Luna {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_LUNA,
        display: "GPT-6 Luna (Merge Gateway)",
        description: "OpenAI GPT-6 Luna accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayGoogleGemini38Flash {
        provider: MergeGateway,
        id: models::merge_gateway::GOOGLE_GEMINI_3_8_FLASH,
        display: "Gemini 3.8 Flash (Merge Gateway)",
        description: "Google Gemini 3.8 Flash accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayGoogleGemini4Argon {
        provider: MergeGateway,
        id: models::merge_gateway::GOOGLE_GEMINI_4_ARGON,
        display: "Gemini 4 Argon (Merge Gateway)",
        description: "Google Gemini 4 Argon flagship reasoning model accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayGoogleGemini4Carbon {
        provider: MergeGateway,
        id: models::merge_gateway::GOOGLE_GEMINI_4_CARBON,
        display: "Gemini 4 Carbon (Merge Gateway)",
        description: "Google Gemini 4 Carbon strongest reasoning model accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayGoogleGemini4Neon {
        provider: MergeGateway,
        id: models::merge_gateway::GOOGLE_GEMINI_4_NEON,
        display: "Gemini 4 Neon (Merge Gateway)",
        description: "Google Gemini 4 Neon frontier coding, knowledge work, and science model accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayGoogleGemini4Hydrogen {
        provider: MergeGateway,
        id: models::merge_gateway::GOOGLE_GEMINI_4_HYDROGEN,
        display: "Gemini 4 Hydrogen (Merge Gateway)",
        description: "Google Gemini 4 Hydrogen fast and efficient coding and agentic model accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayAnthropicClaudeHaiku4520251001 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_HAIKU_4_5_20251001,
        display: "Claude Haiku 4.5 (Merge Gateway)",
        description: "Anthropic Claude Haiku 4.5 fast, cost-efficient model accessed through Merge Gateway",
    },
    MergeGatewayAnthropicClaudeHaiku55 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_HAIKU_5_5,
        display: "Claude Haiku 5.5 (Merge Gateway)",
        description: "Anthropic Claude Haiku 5.5 fast, cost-efficient model accessed through Merge Gateway (reasoning not forwarded: no joint reasoning+tools vendor yet)",
    },
    MergeGatewayAnthropicClaudeFable51 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_FABLE_5_1,
        display: "Claude Fable 5.1 (Merge Gateway)",
        description: "Anthropic Claude Fable 5.1 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayAnthropicClaudeFable52 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_FABLE_5_2,
        display: "Claude Fable 5.2 (Merge Gateway)",
        description: "Anthropic Claude Fable 5.2 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayXiaomimimoMimoV26Pro {
        provider: MergeGateway,
        id: models::merge_gateway::XIAOMIMIMO_MIMO_V2_6_PRO,
        display: "MiMo V2.6 Pro (Merge Gateway)",
        description: "Xiaomi MiMo V2.6 Pro flagship reasoning model accessed through Merge Gateway",
    },
    MergeGatewayXiaomimimoMimoV26Flash {
        provider: MergeGateway,
        id: models::merge_gateway::XIAOMIMIMO_MIMO_V2_6_FLASH,
        display: "MiMo V2.6 Flash (Merge Gateway)",
        description: "Xiaomi MiMo V2.6 Flash efficient reasoning model accessed through Merge Gateway",
    },
    MergeGatewayMistralLarge4 {
        provider: MergeGateway,
        id: models::merge_gateway::MISTRAL_LARGE_4,
        display: "Mistral Large 4 (Merge Gateway)",
        description: "Mistral Large 4 open-weight MoE flagship with 1M context accessed through Merge Gateway",
    },
    MergeGatewayMetaMuseSparkOpen {
        provider: MergeGateway,
        id: models::merge_gateway::META_MUSE_SPARK_OPEN,
        display: "Muse Spark Open (Merge Gateway)",
        description: "Meta Muse Spark Open 816B-A42B open-weight flagship for coding and agentic work with 1M context accessed through Merge Gateway",
    },
    // Mistral models
    MistralLarge3 {
        provider: Mistral,
        id: models::mistral::MISTRAL_LARGE_3,
        display: "Mistral Large 3",
        description: "State-of-the-art open-weight general-purpose multimodal model with Mixture-of-Experts architecture",
    },
    MistralLarge4 {
        provider: Mistral,
        id: models::mistral::MISTRAL_LARGE_4,
        parse: [models::mistral::MISTRAL_LARGE_4, "mistral-large-2610", "mistral-large-4-0"],
        display: "Mistral Large 4",
        description: "Open-weight MoE flagship (49B active / 1.05T total) with 1M context and multimodal support",
    },
    // Hugging Face models
    HuggingFaceOpenAIGptOss20b {
        provider: HuggingFace,
        id: models::huggingface::OPENAI_GPT_OSS_20B_MODEL_ID,
        // Bare id stays parseable for persisted profiles; the HF provider
        // strips the synthetic suffix before sending on the wire.
        parse: [models::huggingface::OPENAI_GPT_OSS_20B_MODEL_ID, models::huggingface::OPENAI_GPT_OSS_20B],
        display: "GPT-OSS 20B (HF)",
        description: "OpenAI GPT-OSS 20B via Hugging Face router",
    },
    HuggingFaceOpenAIGptOss120b {
        provider: HuggingFace,
        id: models::huggingface::OPENAI_GPT_OSS_120B_MODEL_ID,
        // Bare id stays parseable for persisted profiles; see above.
        parse: [models::huggingface::OPENAI_GPT_OSS_120B_MODEL_ID, models::huggingface::OPENAI_GPT_OSS_120B],
        display: "GPT-OSS 120B (HF)",
        description: "OpenAI GPT-OSS 120B via Hugging Face router",
    },
    HuggingFaceGlm53FlashTogether {
        provider: HuggingFace,
        id: models::huggingface::ZAI_GLM_5_3_FLASH_TOGETHER,
        display: "GLM-5.3 Flash (Together)",
        description: "Z.ai GLM-5.3 Flash via Together inference provider on HuggingFace router. Efficient multimodal model with hybrid sparse+linear attention (320B/18B, 1M context, native vision).",
    },
    HuggingFaceGlm53Together {
        provider: HuggingFace,
        id: models::huggingface::ZAI_GLM_5_3_TOGETHER,
        display: "GLM-5.3 (Together)",
        description: "Z.ai GLM-5.3 via Together inference provider on HuggingFace router. Frontier coding model with 1M context.",
    },
    HuggingFaceKimiK3Together {
        provider: HuggingFace,
        id: models::huggingface::KIMI_K3_TOGETHER,
        display: "Kimi K3 (Together)",
        description: "Kimi K3 2.8T flagship with 1M context and native vision via Together inference provider on HuggingFace router.",
    },
    HuggingFaceMinimaxM3Novita {
        provider: HuggingFace,
        id: models::huggingface::MINIMAX_M3_NOVITA,
        display: "MiniMax-M3 (Novita)",
        description: "MiniMax-M3 model via Novita inference provider on HuggingFace router. Frontier multimodal coding model with 1M context window.",
    },
    HuggingFaceMuseSparkOpenBaseten {
        provider: HuggingFace,
        id: models::huggingface::META_MUSE_SPARK_OPEN_BASETEN,
        parse: [
            models::huggingface::META_MUSE_SPARK_OPEN_BASETEN,
            "meta-models/Muse-Spark-Open-816B-A42B",
        ],
        display: "Muse Spark Open (HF/Baseten)",
        description: "Meta Muse Spark Open 816B-A42B open-weight flagship for coding and agentic work with 1M context via Baseten on HuggingFace router.",
    },
    // StepFun models
    StepFun5 {
        provider: StepFun,
        id: models::stepfun::STEP_5,
        display: "Step 5",
        description: "StepFun's flagship agentic model with 1M context, native image/video input, and tool calling.",
    },
    // Evolink gateway models (namespaced; the provider strips the `evolink/` prefix)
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
    // Z.AI models
    ZaiGlm53 {
        provider: ZAI,
        id: models::zai::GLM_5_3,
        display: "GLM 5.3",
        description: "Z.ai flagship coding model with frontier long-horizon agentic performance and 1M-token context",
    },
    ZaiGlm53Flash {
        provider: ZAI,
        id: models::zai::GLM_5_3_FLASH,
        display: "GLM 5.3 Flash",
        description: "Z.ai efficient multimodal model with hybrid sparse+linear attention, 320B total / 18B active, 1M context and native vision",
    },
    ZaiGlm53Flashx {
        provider: ZAI,
        id: models::zai::GLM_5_3_FLASHX,
        display: "GLM 5.3 FlashX",
        description: "Z.ai high-speed Flash variant with faster inference (up to 200 tok/s), 320B total / 18B active, 1M context and native vision",
    },
    ZaiGlm54 {
        provider: ZAI,
        id: models::zai::GLM_5_4,
        display: "GLM 5.4",
        description: "Z.ai flagship Loop Transformer model with generalized coding, 1M context and native vision",
    },
    // MiMo models
    MiMoV26Pro {
        provider: MiMo,
        id: models::mimo::MIMO_V2_6_PRO,
        display: "MiMo V2.6 Pro",
        description: "Xiaomi's flagship reasoning model with advanced capabilities (1M context)",
    },
    MiMoV26Flash {
        provider: MiMo,
        id: models::mimo::MIMO_V2_6_FLASH,
        display: "MiMo V2.6 Flash",
        description: "Xiaomi's efficient high-volume model for professional office scenarios (1M context)",
    },
    MiMoV26ProUltraspeed {
        provider: MiMo,
        id: models::mimo::MIMO_V2_6_PRO_ULTRASPEED,
        display: "MiMo V2.6 Pro UltraSpeed",
        description: "Xiaomi's fastest flagship variant for real-time production scenarios (1M context)",
    },
    // Moonshot models
    MoonshotKimiK31Pro {
        provider: Moonshot,
        id: models::moonshot::KIMI_K3_1_PRO,
        display: "Kimi K3.1 Pro (Moonshot)",
        description: "Kimi K3.1 Pro - Moonshot.ai's 3T-class open-weight flagship with 1M context and always-on reasoning",
    },
    MoonshotKimiK3 {
        provider: Moonshot,
        id: models::moonshot::KIMI_K3,
        display: "Kimi K3 (Moonshot)",
        description: "Kimi K3 - Moonshot.ai's 2.8T parameter flagship with Delta Attention, native vision, 1M context, and always-on deep reasoning",
    },
    // OpenCode Zen models (parse only via the `opencode/`/`opencode-zen/` prefix)
    // OpenCode Go models (parse only via the `opencode-go/` prefix)
    OpenCodeGoGlm53 {
        provider: OpenCodeGo,
        id: models::opencode_go::GLM_5_3,
        parse: [],
        display: "GLM-5.3 (OpenCode Go)",
        description: "GLM-5.3 included with the OpenCode Go subscription for frontier long-horizon coding",
    },
    OpenCodeGoGpt56Luna {
        provider: OpenCodeGo,
        id: models::opencode_go::GPT_5_6_LUNA,
        parse: [],
        display: "GPT-5.6 Luna (OpenCode Go)",
        description: "GPT-5.6 Luna included with the OpenCode Go subscription for cost-sensitive workloads",
    },
    OpenCodeGoKimiK3 {
        provider: OpenCodeGo,
        id: models::opencode_go::KIMI_K3,
        parse: [],
        display: "Kimi K3 (OpenCode Go)",
        description: "Kimi K3 included with the OpenCode Go subscription for frontier agentic coding",
    },
    OpenCodeGoMinimaxM3 {
        provider: OpenCodeGo,
        id: models::opencode_go::MINIMAX_M3,
        parse: [],
        display: "MiniMax-M3 (OpenCode Go)",
        description: "MiniMax-M3 included with the OpenCode Go subscription for frontier agentic coding",
    },
    // Ollama models
    OllamaGptOss20b {
        provider: Ollama,
        id: models::ollama::GPT_OSS_20B,
        display: "GPT-OSS 20B (local)",
        description: "Local GPT-OSS 20B deployment served via Ollama with no external API dependency",
    },
    OllamaGptOss20bCloud {
        provider: OllamaCloud,
        id: models::ollama::GPT_OSS_20B_CLOUD,
        display: "GPT-OSS 20B (cloud)",
        description: "Cloud-hosted GPT-OSS 20B accessed through Ollama Cloud for efficient reasoning tasks",
    },
    OllamaGptOss120bCloud {
        provider: OllamaCloud,
        id: models::ollama::GPT_OSS_120B_CLOUD,
        display: "GPT-OSS 120B (cloud)",
        description: "Cloud-hosted GPT-OSS 120B accessed through Ollama Cloud for larger reasoning tasks",
    },
    OllamaMinimaxM3Cloud {
        provider: OllamaCloud,
        id: models::ollama::MINIMAX_M3_CLOUD,
        display: "MiniMax-M3 (cloud)",
        description: "Cloud-hosted MiniMax-M3 model served via Ollama Cloud",
    },
    OllamaMinimaxM31FlashCloud {
        provider: OllamaCloud,
        id: models::ollama::MINIMAX_M3_1_FLASH_CLOUD,
        display: "MiniMax M3.1 Flash (cloud)",
        description: "Cloud-hosted ultra-efficient MiniMax M3.1 Flash for agentic coding and computer use with native vision and thinking via Ollama Cloud",
    },
    OllamaGlm53Cloud {
        provider: OllamaCloud,
        id: models::ollama::GLM_5_3_CLOUD,
        display: "GLM-5.3 (cloud)",
        description: "Cloud-hosted GLM-5.3 flagship model for long-horizon tasks with 1M context via Ollama Cloud",
    },
    OllamaGlm53FlashCloud {
        provider: OllamaCloud,
        id: models::ollama::GLM_5_3_FLASH_CLOUD,
        display: "GLM-5.3 Flash (cloud)",
        description: "Cloud-hosted multimodal GLM-5.3 Flash model for coding and agentic workflows with 1M context via Ollama Cloud",
    },
    OllamaMistralLarge4Cloud {
        provider: OllamaCloud,
        id: models::ollama::MISTRAL_LARGE_4_CLOUD,
        display: "Mistral Large 4 (cloud)",
        description: "Cloud-hosted multimodal Mistral Large 4 model for coding and agentic workflows with 1M context via Ollama Cloud",
    },
    OllamaMuseSparkOpenCloud {
        provider: OllamaCloud,
        id: models::ollama::MUSE_SPARK_OPEN_CLOUD,
        display: "Muse Spark Open (cloud)",
        description: "Cloud-hosted multimodal Muse Spark Open model for coding, agentic workflows, and long-context reasoning via Ollama Cloud",
    },
    OllamaDeepSeekV41FlashCloud {
        provider: OllamaCloud,
        id: models::ollama::DEEPSEEK_V4_1_FLASH_CLOUD,
        display: "DeepSeek V4.1 Flash (cloud)",
        description: "Cloud-hosted multimodal DeepSeek V4.1 Flash model with 1M context via Ollama Cloud",
    },
    OllamaKimiK3Cloud {
        provider: OllamaCloud,
        id: models::ollama::KIMI_K3_CLOUD,
        display: "Kimi-K3 (cloud)",
        description: "Cloud-hosted Kimi K3 flagship model with 1M context and native vision via Ollama Cloud",
    },
    OllamaQwen435bA3b {
        provider: Ollama,
        id: models::ollama::QWEN4_35B_A3B,
        display: "Qwen4 35B A3B (Ollama)",
        description: "Qwen's newest efficient open model for coding, agents, and vision with a 1M-token context",
    },
    OllamaQwen3827b {
        provider: Ollama,
        id: models::ollama::QWEN3_8_27B,
        display: "Qwen3.8 27B (Ollama)",
        description: "Dense Qwen3.8 model for coding and long-horizon agentic work",
    },
    OllamaGemma4E4b {
        provider: Ollama,
        id: models::ollama::GEMMA_4_E4B,
        // Canonical id first (a parse list replaces the id arm); legacy `gemma4` keeps old configs parsing.
        parse: [models::ollama::GEMMA_4_E4B, "gemma4"],
        display: "Gemma 4 E4B (Ollama)",
        description: "Compact Gemma 4 model for local reasoning and multimodal coding",
    },
    OllamaGemma426bA4b {
        provider: Ollama,
        id: models::ollama::GEMMA_4_26B,
        display: "Gemma 4 26B A4B (Ollama)",
        description: "Gemma 4 workstation MoE for coding and agentic workflows",
    },
    OllamaInkling2Mini {
        provider: Ollama,
        id: models::ollama::INKLING_2_MINI_26B_A5B,
        display: "Inkling 2 Mini (Ollama)",
        description: "Compact coding and computer-use model with a 1M-token context",
    },
    OllamaInkling2SmallCloud {
        provider: OllamaCloud,
        id: models::ollama::INKLING_2_SMALL_CLOUD,
        display: "Inkling 2 Small (Ollama Cloud)",
        description: "Frontier agentic coding and knowledge model with vision and a 1M-token context",
    },
    // llama.cpp models
    LlamaCppQwen435bA3b {
        provider: LlamaCpp,
        id: models::llamacpp::QWEN4_35B_A3B,
        display: "Qwen4 35B A3B (llama.cpp)",
        description: "Qwen's newest efficient open model for coding, agents, and vision with a 1M-token context",
    },
    LlamaCppQwen3827b {
        provider: LlamaCpp,
        id: models::llamacpp::QWEN3_8_27B,
        display: "Qwen3.8 27B (llama.cpp)",
        description: "Dense Qwen3.8 model for coding and long-horizon agentic work",
    },
    LlamaCppGemma426bA4b {
        provider: LlamaCpp,
        id: models::llamacpp::GEMMA_4_26B_A4B,
        display: "Gemma 4 26B A4B (llama.cpp)",
        description: "Gemma 4 desktop MoE model served through llama.cpp with strong reasoning and fast local inference",
    },
    LlamaCppGemma4E4b {
        provider: LlamaCpp,
        id: models::llamacpp::GEMMA_4_E4B,
        display: "Gemma 4 E4B (llama.cpp)",
        description: "Tiny-footprint Gemma 4 local model served through llama.cpp for phones and low-end laptops",
    },
    LlamaCppGptOss20b {
        provider: LlamaCpp,
        id: models::llamacpp::GPT_OSS_20B,
        display: "GPT-OSS 20B (llama.cpp)",
        description: "OpenAI's open-weight GPT-OSS 20B model served locally through llama.cpp",
    },
    LlamaCppInkling2Mini {
        provider: LlamaCpp,
        id: models::llamacpp::INKLING_2_MINI,
        display: "Inkling 2 Mini (llama.cpp)",
        description: "Compact coding and computer-use model with a 1M-token context",
    },
    // MiniMax models
    MinimaxM4 {
        provider: Minimax,
        id: models::minimax::MINIMAX_M4,
        display: "MiniMax M4",
        description: "2.74T-parameter natively multimodal flagship with 66B active parameters per token and a 1M-token context window",
    },
    MinimaxM3 {
        provider: Minimax,
        id: models::minimax::MINIMAX_M3,
        display: "MiniMax-M3",
        description: "Frontier multimodal coding model with 1M context window",
    },
    MinimaxM31Flash {
        provider: Minimax,
        id: models::minimax::MINIMAX_M3_1_FLASH,
        display: "MiniMax-M3.1-Flash",
        description: "Latest ultra-efficient multimodal model with 1M context and tunable thinking depth",
    },
    // xAI models
    XaiGrok46 {
        provider: XAI,
        id: models::xai::GROK_4_6,
        display: "Grok 4.6",
        description: "xAI's flagship reasoning model with reasoning_effort support (500k context)",
    },
    XaiGrok47 {
        provider: XAI,
        id: models::xai::GROK_4_7,
        display: "Grok 4.7",
        description: "xAI's flagship reasoning model with reasoning_effort support (500k context)",
    },
    // Vercel AI Gateway models (ids use the gateway's native `vendor/model` format)
    VercelAnthropicClaudeSonnet5 {
        provider: Vercel,
        id: models::vercel::ANTHROPIC_CLAUDE_SONNET_5,
        display: "Claude Sonnet 5 (Vercel AI Gateway)",
        description: "Anthropic Claude Sonnet 5 served through the Vercel AI Gateway (ai-gateway.vercel.sh)",
    },
    VercelAnthropicClaudeOpus5 {
        provider: Vercel,
        id: models::vercel::ANTHROPIC_CLAUDE_OPUS_5,
        display: "Claude Opus 5 (Vercel AI Gateway)",
        description: "Anthropic Claude Opus 5 flagship model served through the Vercel AI Gateway (ai-gateway.vercel.sh)",
    },
    VercelAnthropicClaudeOpus55 {
        provider: Vercel,
        id: models::vercel::ANTHROPIC_CLAUDE_OPUS_5_5,
        display: "Claude Opus 5.5 (Vercel AI Gateway)",
        description: "Anthropic Claude Opus 5.5 flagship model served through the Vercel AI Gateway (ai-gateway.vercel.sh)",
    },
    VercelAnthropicClaudeHaiku45 {
        provider: Vercel,
        id: models::vercel::ANTHROPIC_CLAUDE_HAIKU_4_5,
        display: "Claude Haiku 4.5 (Vercel AI Gateway)",
        description: "Anthropic Claude Haiku 4.5 fast, cost-efficient model served through the Vercel AI Gateway",
    },
    VercelOpenAiGpt56Sol {
        provider: Vercel,
        id: models::vercel::OPENAI_GPT_5_6_SOL,
        display: "GPT-5.6 Sol (Vercel AI Gateway)",
        description: "OpenAI GPT-5.6 Sol flagship reasoning model served through the Vercel AI Gateway",
    },
    VercelOpenAiGpt6Astra {
        provider: Vercel,
        id: models::vercel::OPENAI_GPT_6_ASTRA,
        display: "GPT-6 Astra (Vercel AI Gateway)",
        description: "OpenAI GPT-6 Astra flagship reasoning model served through the Vercel AI Gateway",
    },
    VercelOpenAiGpt56Luna {
        provider: Vercel,
        id: models::vercel::OPENAI_GPT_5_6_LUNA,
        display: "GPT-5.6 Luna (Vercel AI Gateway)",
        description: "OpenAI GPT-5.6 Luna cost-efficient reasoning model served through the Vercel AI Gateway",
    },
    VercelOpenAiGpt6Sol {
        provider: Vercel,
        id: models::vercel::OPENAI_GPT_6_SOL,
        display: "GPT-6 Sol (Vercel AI Gateway)",
        description: "OpenAI GPT-6 Sol cost-efficient high-end reasoning model served through the Vercel AI Gateway",
    },
    VercelOpenAiGpt6Luna {
        provider: Vercel,
        id: models::vercel::OPENAI_GPT_6_LUNA,
        display: "GPT-6 Luna (Vercel AI Gateway)",
        description: "OpenAI GPT-6 Luna fast cost-efficient reasoning model served through the Vercel AI Gateway",
    },
    VercelGoogleGemini38Flash {
        provider: Vercel,
        id: models::vercel::GOOGLE_GEMINI_3_8_FLASH,
        display: "Gemini 3.8 Flash (Vercel AI Gateway)",
        description: "Google Gemini 3.8 Flash fast, cost-efficient model served through the Vercel AI Gateway",
    },
    VercelDeepseekFlash {
        provider: Vercel,
        id: models::vercel::DEEPSEEK_FLASH,
        display: "DeepSeek V4.1 Flash (Vercel AI Gateway)",
        description: "DeepSeek V4.1 Flash latest flash model served through the Vercel AI Gateway",
    },
    VercelMoonshotaiKimiK3 {
        provider: Vercel,
        id: models::vercel::MOONSHOTAI_KIMI_K3,
        display: "Kimi K3 (Vercel AI Gateway)",
        description: "Moonshot AI Kimi K3 flagship reasoning model served through the Vercel AI Gateway",
    },
    VercelMinimaxM3 {
        provider: Vercel,
        id: models::vercel::MINIMAX_M3,
        display: "MiniMax M3 (Vercel AI Gateway)",
        description: "MiniMax M3 model served through the Vercel AI Gateway",
    },
    VercelSpacexaiGrok47 {
        provider: Vercel,
        id: models::vercel::SPACEXAI_GROK_4_7,
        display: "Grok 4.7 (Vercel AI Gateway)",
        description: "xAI Grok 4.7 reasoning model served through the Vercel AI Gateway",
    },
}

#[cfg(test)]
mod tests;
