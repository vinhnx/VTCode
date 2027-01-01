//! The model catalog: one row per built-in model.
//!
//! A hand-written row reads
//! `Variant: Provider id also [aliases], "generation" [flags], "display name", "description";`.
//! Two providers may share an id (`gpt-oss-20b`); it parses to the first row that has it.
//!
//! OpenRouter models are listed by variant only. `build.rs` writes their rows
//! from the `openrouter` section of `docs/models.json`.

use serde::{Deserialize, Serialize};
use vtcode_macros::DebugNoInline;

use super::ModelRow;
use crate::constants::models;
use crate::models::Provider;

macro_rules! catalog {
    (
        openrouter [$($openrouter:ident),* $(,)?]
        $(
            $(#[$attr:meta])*
            $variant:ident: $provider:ident $id:expr_2021 $(, also [$($alias:expr_2021),* $(,)?])?, $generation:literal [$($flag:ident)*],
            $display:literal,
            $description:literal;
        )*
    ) => {
        /// Centralized enum for all supported model identifiers.
        ///
        /// `Debug` is derived via [`DebugNoInline`]: the built-in derive pays
        /// for a string literal and a temporary in every arm (see
        /// `docs/development/rust-performance-principles.md`).
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[derive(Clone, DebugNoInline, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum ModelId {
            $( $(#[$attr])* #[doc = $description] $variant, )*
            $( $openrouter, )*
            /// User-defined model not in the catalog: provider key and model id.
            Custom(String, String),
        }

        #[cfg(test)]
        pub(in crate::models) static OPENROUTER_VARIANTS: &[ModelId] = &[$(ModelId::$openrouter),*];

        pub(super) static HAND_WRITTEN: &[ModelRow] = &[
            $( ModelRow::new(
                ModelId::$variant,
                Provider::$provider,
                $id,
                &[$($($alias),*)?],
                $generation,
                $display,
                $description,
            )$(.$flag())*, )*
        ];
    };
}

pub(super) static OPENROUTER: &[ModelRow] = include!(concat!(env!("OUT_DIR"), "/openrouter_rows.rs"));

catalog! {
    openrouter [
        OpenRouterMoonshotaiKimiK3,
        OpenRouterMinimaxM31FlashFree,
        OpenRouterDeepSeekFlash,
        OpenRouterOpenAIGptOss120b,
        OpenRouterOpenAIGptOss120bFree,
        OpenRouterOpenAIGptOss20b,
        OpenRouterOpenAIGpt6Astra,
        OpenRouterOpenAIGpt6Sol,
        OpenRouterOpenAIGpt6Luna,
        OpenRouterMetaMuseGlimmer30b,
        OpenRouterMetaMuseSpark13,
        OpenRouterMetaMuseSparkOpen,
        OpenRouterGoogleGemini38Flash,
        OpenRouterAnthropicClaudeSonnet5,
        OpenRouterMistralaiMistralLarge2512,
        OpenRouterNexAgiDeepseekV31NexN1,
        OpenRouterZaiGlm53Flash,
        OpenRouterZaiGlm53Flashx,
        OpenRouterXAiGrok46,
        OpenRouterXAiGrok47,
        OpenRouterXiaomiMimoV26Pro,
        OpenRouterXiaomiMimoV26Flash,
        OpenRouterXiaomiMimoV26ProUltraspeed,
        OpenRouterStepfunStep5,
    ]

    Gemini38Flash: Gemini models::GEMINI_3_8_FLASH, "3.8" [efficient top_tier],
        "Gemini 3.8 Flash",
        "Most intelligent Flash for long-horizon SWE, autonomous agents, and complex enterprise workflows with 1M context and tunable thinking (low, medium, high)";
    Gemini4Argon: Gemini models::GEMINI_4_ARGON, "4" [top_tier],
        "Gemini 4 Argon",
        "Flagship reasoning model for the hardest coding, agentic, math, and science problems with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high)";
    Gemini4Carbon: Gemini models::GEMINI_4_CARBON, "4" [top_tier],
        "Gemini 4 Carbon",
        "Strongest reasoning model for sustained agentic coding, multimodal knowledge work, scientific reasoning, and cybersecurity defense with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high)";
    Gemini4Neon: Gemini models::GEMINI_4_NEON, "4" [efficient top_tier],
        "Gemini 4 Neon",
        "Frontier intelligence with fast end-to-end task completion for complex software engineering, knowledge work, and science, with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high, xhigh)";
    Gemini4Hydrogen: Gemini models::GEMINI_4_HYDROGEN, "4" [efficient top_tier],
        "Gemini 4 Hydrogen",
        "Fast and efficient model for everyday coding and agentic workflows with a unified 1M context window, long decode up to 1M output tokens, and tunable thinking (low, medium, high, xhigh)";
    GPT63Astra: OpenAI models::openai::GPT_6_3_ASTRA, "6.3" [top_tier],
        "GPT-6.3 Astra",
        "Flagship model for hardest coding, visual design, and professional work, with persistent reasoning";
    GPT62Astra: OpenAI models::openai::GPT_6_2_ASTRA, "6.2" [top_tier],
        "GPT-6.2 Astra",
        "Most capable model for hardest end-to-end work with complex reasoning, coding, computer use, document creation, and Multi-agent delegation";
    GPT62Sol: OpenAI models::openai::GPT_6_2_SOL, "6.2" [top_tier],
        "GPT-6.2 Sol",
        "Go-to model for everyday work from coding to agents at scale, with Multi-agent delegation";
    GPT6Astra: OpenAI models::openai::GPT_6_ASTRA, "6" [top_tier],
        "GPT-6 Astra",
        "Most capable model for hardest end-to-end work with complex reasoning, coding, computer use, research, and document creation";
    GPT6Sol: OpenAI models::openai::GPT_6_SOL, "6" [top_tier],
        "GPT-6 Sol",
        "Cost-efficient high-end model in the GPT-6 series for demanding professional work";
    GPT61Sol: OpenAI models::openai::GPT_6_1_SOL, "6.1" [top_tier],
        "GPT-6.1 Sol",
        "Near-Astra performance for complex coding, computer use, and professional work at a lower cost";
    GPT61Terra: OpenAI models::openai::GPT_6_1_TERRA, "6.1" [],
        "GPT-6.1 Terra",
        "Fast, efficient model for visual reasoning, precise computer use, and clear, natural writing";
    GPT6Luna: OpenAI models::openai::GPT_6_LUNA, "6" [efficient],
        "GPT-6 Luna",
        "Fast cost-efficient model in the GPT-6 series for high-volume latency-sensitive workloads";
    GPT56Sol: OpenAI models::openai::GPT_5_6_SOL, also [models::openai::GPT_5_6, models::GPT, models::GPT_5_CODEX, "gpt-5.4"], "5.6" [top_tier],
        "GPT-5.6 Sol",
        "Frontier model for complex professional work in the GPT-5.6 family";
    GPT56Terra: OpenAI models::openai::GPT_5_6_TERRA, "5.6" [],
        "GPT-5.6 Terra",
        "GPT-5.6 model that balances intelligence and cost";
    GPT56Luna: OpenAI models::openai::GPT_5_6_LUNA, "5.6" [efficient],
        "GPT-5.6 Luna",
        "GPT-5.6 model optimized for cost-sensitive workloads";
    OpenAIGptOss20b: OpenAI models::openai::GPT_OSS_20B, "5" [],
        "GPT-OSS 20B",
        "OpenAI's open-source 20B parameter GPT-OSS model using harmony tokenization";
    OpenAIGptOss120b: OpenAI models::openai::GPT_OSS_120B, "5" [],
        "GPT-OSS 120B",
        "OpenAI's open-source 120B parameter GPT-OSS model using harmony tokenization";
    #[default]
    ClaudeSonnet5: Anthropic models::CLAUDE_SONNET_5, "5" [top_tier],
        "Claude Sonnet 5",
        "Anthropic's best combination of speed and intelligence with adaptive thinking on by default, 1M context, and new tokenizer";
    ClaudeSonnet55: Anthropic models::CLAUDE_SONNET_5_5, "5.5" [top_tier],
        "Claude Sonnet 5.5",
        "Latest Anthropic Sonnet with the best combination of speed and intelligence, adaptive thinking on by default, 1M context, 128K output, and `between_tools` as the lowest thinking setting";
    ClaudeSonnet56: Anthropic models::CLAUDE_SONNET_5_6, "5.6" [top_tier],
        "Claude Sonnet 5.6",
        "Latest Anthropic Sonnet with the best combination of speed and intelligence, adaptive thinking always on, 1M context, 128K output, default effort medium";
    ClaudeHaiku55: Anthropic models::CLAUDE_HAIKU_5_5, "5.5" [efficient],
        "Claude Haiku 5.5",
        "High-volume latency-sensitive work for classification, routing, extraction, and subagents with adaptive thinking, 1M context, 128K output, and default effort medium";
    ClaudeFable5: Anthropic models::CLAUDE_FABLE_5, "5" [top_tier],
        "Claude Fable 5",
        "Anthropic's most capable widely released model, for the most demanding reasoning and long-horizon agentic work";
    ClaudeFable51: Anthropic models::CLAUDE_FABLE_5_1, "5.1" [top_tier],
        "Claude Fable 5.1",
        "Successor to Claude Fable 5 for demanding reasoning and long-horizon agentic work, adaptive thinking always on, 1M context, 128K output, cache reads at 1/4 cost";
    ClaudeFable52: Anthropic models::CLAUDE_FABLE_5_2, "5.2" [top_tier],
        "Claude Fable 5.2",
        "Latest Claude Fable for demanding reasoning and long-horizon agentic work, adaptive thinking always on, 1M context, 128K output, default effort high";
    ClaudeOpus5: Anthropic models::CLAUDE_OPUS_5, "5" [top_tier],
        "Claude Opus 5",
        "Anthropic's newest Opus-tier model with 1M context, thinking on by default, and full effort ladder support";
    ClaudeOpus55: Anthropic models::CLAUDE_OPUS_5_5, "5.5" [top_tier],
        "Claude Opus 5.5",
        "Opus-tier successor for long-running agentic coding and knowledge work, adaptive thinking always on, 1M context, 128K output, default effort medium";
    ClaudeOpus56: Anthropic models::CLAUDE_OPUS_5_6, "5.6" [top_tier],
        "Claude Opus 5.6",
        "Opus-tier successor for long-running agentic coding and knowledge work, adaptive thinking always on, 1M context, 128K output, default effort medium";
    CopilotAuto: Copilot models::copilot::AUTO, "unknown" [],
        "GitHub Copilot Auto",
        "GitHub Copilot preview provider with automatic model selection via the official Copilot CLI";
    CopilotGPT52Codex: Copilot models::copilot::GPT_5_CODEX, "unknown" [],
        "GitHub Copilot GPT-5.2 Codex",
        "GitHub Copilot GPT-5.2 Codex option for agentic software engineering workflows";
    CopilotGPT51CodexMax: Copilot models::copilot::GPT_5_1_CODEX_MAX, "unknown" [],
        "GitHub Copilot GPT-5.1 Codex Max",
        "GitHub Copilot GPT-5.1 Codex Max option for longer-running engineering tasks";
    CopilotGPT54: Copilot models::copilot::GPT_5_4, "unknown" [],
        "GitHub Copilot GPT-5.4",
        "GitHub Copilot GPT-5.4 option for complex professional work and long context";
    CopilotGPT54Mini: Copilot models::copilot::GPT_5_4_MINI, "unknown" [efficient],
        "GitHub Copilot GPT-5.4 Mini",
        "GitHub Copilot GPT-5.4 Mini option for faster, lighter-weight tasks";
    DeepSeekFlash: DeepSeek models::deepseek::DEEPSEEK_FLASH, "4" [efficient],
        "DeepSeek V4.1 Flash 1214",
        "DeepSeek-V4.1-Flash-1214 served natively as deepseek-flash, with improved reasoning, efficiency, and agent capabilities";
    MetaMuseSpark13: Meta models::meta::MUSE_SPARK_1_3, "Muse-Spark-1.3" [top_tier],
        "Muse Spark 1.3 (Meta AI)",
        "Official Meta AI Muse Spark 1.3 Standard-tier flagship tuned for agentic workflows with always-on reasoning and long context";
    MetaMuseWonder10: Meta models::meta::MUSE_WONDER_1_0, "Muse-Wonder-1.0" [top_tier],
        "Muse Wonder 1.0 (Meta AI)",
        "Meta Muse Wonder frontier model for coding, long-running agents, and advanced computer use with Active Memory and Active Focus";
    MetaMuseWonderFull10: Meta models::meta::MUSE_WONDER_FULL_1_0, "Muse-Wonder-Full-1.0" [top_tier],
        "Muse Wonder Full 1.0 (Meta AI)",
        "Meta's most advanced Muse Wonder Full model for critical workflows with SOTA agentic and coding performance";
    MetaMuseEmber11: Meta models::meta::MUSE_EMBER_1_1, "Muse-Ember-1.1" [efficient],
        "Muse Ember 1.1 (Meta AI)",
        "Official Meta AI Muse Ember 1.1 efficient execution model for high-volume sub-agent tasks, tool calls, routing, and long-context multimodal work with always-on reasoning; improved agents, coding, and multimodal work over Muse Ember 1.0";
    MetaMuseEmber10: Meta models::meta::MUSE_EMBER_1_0, "Muse-Ember-1.0" [efficient],
        "Muse Ember 1.0 (Meta AI)",
        "Official Meta AI Muse Ember efficient execution model for high-volume sub-agent tasks, tool calls, routing, and long-context multimodal work with always-on reasoning";
    NvidiaNemotron3Ultra550bA55b: NVIDIA models::nvidia::NEMOTRON_3_ULTRA_550B_A55B, "unknown" [],
        "Nemotron 3 Ultra (NVIDIA)",
        "NVIDIA's flagship Nemotron 3 Ultra model for long-context agentic reasoning, coding, planning, and tool use via NVIDIA NIM";
    NvidiaNemotron3Super120bA12b: NVIDIA models::nvidia::NEMOTRON_3_SUPER_120B_A12B, "unknown" [],
        "Nemotron 3 Super (NVIDIA)",
        "Efficient NVIDIA Nemotron 3 Super model for long-context reasoning, agentic workflows, and tool use via NVIDIA NIM";
    NvidiaNemotron3Nano30bA3b: NVIDIA models::nvidia::NEMOTRON_3_NANO_30B_A3B, "unknown" [],
        "Nemotron 3 Nano (NVIDIA)",
        "Efficient NVIDIA Nemotron 3 Nano model for coding, reasoning, instruction following, and tool use via NVIDIA NIM";
    MergeGatewayDefaultRouting: MergeGateway models::merge_gateway::DEFAULT_ROUTING, "routing" [],
        "Default Routing (Merge Gateway)",
        "Merge Gateway's automatic route selection across configured model vendors";
    MergeGatewayOpenAIGpt63Astra: MergeGateway models::merge_gateway::OPENAI_GPT_6_3_ASTRA, "6.3" [top_tier],
        "GPT-6.3 Astra (Merge Gateway)",
        "OpenAI GPT-6.3 Astra accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt62Astra: MergeGateway models::merge_gateway::OPENAI_GPT_6_2_ASTRA, "6.2" [top_tier],
        "GPT-6.2 Astra (Merge Gateway)",
        "OpenAI GPT-6.2 Astra accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt62Sol: MergeGateway models::merge_gateway::OPENAI_GPT_6_2_SOL, "6.2" [top_tier],
        "GPT-6.2 Sol (Merge Gateway)",
        "OpenAI GPT-6.2 Sol accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeOpus5: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_OPUS_5, "5" [],
        "Claude Opus 5 (Merge Gateway)",
        "Anthropic Claude Opus 5 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeOpus55: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_OPUS_5_5, "5.5" [],
        "Claude Opus 5.5 (Merge Gateway)",
        "Anthropic Claude Opus 5.5 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeOpus56: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_OPUS_5_6, "5.6" [],
        "Claude Opus 5.6 (Merge Gateway)",
        "Anthropic Claude Opus 5.6 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeSonnet5: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_SONNET_5, "5" [],
        "Claude Sonnet 5 (Merge Gateway)",
        "Anthropic Claude Sonnet 5 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeSonnet55: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_SONNET_5_5, "5.5" [],
        "Claude Sonnet 5.5 (Merge Gateway)",
        "Anthropic Claude Sonnet 5.5 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeSonnet56: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_SONNET_5_6, "5.6" [],
        "Claude Sonnet 5.6 (Merge Gateway)",
        "Anthropic Claude Sonnet 5.6 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayXaiGrok46: MergeGateway models::merge_gateway::XAI_GROK_4_6, "4.6" [top_tier],
        "Grok 4.6 (Merge Gateway)",
        "xAI Grok 4.6 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayXaiGrok47: MergeGateway models::merge_gateway::XAI_GROK_4_7, "4.7" [top_tier],
        "Grok 4.7 (Merge Gateway)",
        "xAI Grok 4.7 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayMinimaxH3: MergeGateway models::merge_gateway::MINIMAX_H3, "H3" [efficient],
        "MiniMax H3 (Merge Gateway)",
        "MiniMax H3 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayMinimaxM31Flash: MergeGateway models::merge_gateway::MINIMAX_M3_1_FLASH, "M3.1" [efficient],
        "MiniMax M3.1 Flash (Merge Gateway)",
        "MiniMax M3.1 Flash accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayMoonshotKimiK3: MergeGateway models::merge_gateway::MOONSHOT_KIMI_K3, "k3" [top_tier],
        "Kimi K3 (Merge Gateway)",
        "Moonshot Kimi K3 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayMoonshotKimiK31Pro: MergeGateway models::merge_gateway::MOONSHOT_KIMI_K3_1_PRO, "k3.1" [top_tier],
        "Kimi K3.1 Pro (Merge Gateway)",
        "Moonshot Kimi K3.1 Pro accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayThinkingMachinesInkling: MergeGateway models::merge_gateway::THINKINGMACHINES_INKLING, "Inkling" [],
        "Inkling (Merge Gateway)",
        "Thinking Machines Inkling accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayZaiGlm53Flash: MergeGateway models::merge_gateway::ZAI_GLM_5_3_FLASH, "5.3" [efficient top_tier],
        "GLM-5.3 Flash (Merge Gateway)",
        "Z.AI GLM-5.3 Flash efficient multimodal model via Merge Gateway";
    MergeGatewayZaiGlm53Flashx: MergeGateway models::merge_gateway::ZAI_GLM_5_3_FLASHX, "5.3" [efficient top_tier],
        "GLM-5.3 FlashX (Merge Gateway)",
        "Z.AI GLM-5.3 FlashX high-speed efficient multimodal model via Merge Gateway";
    MergeGatewayOpenAIGpt56Luna: MergeGateway models::merge_gateway::OPENAI_GPT_5_6_LUNA, "5.6" [efficient top_tier],
        "GPT-5.6 Luna (Merge Gateway)",
        "OpenAI GPT-5.6 Luna accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt56Sol: MergeGateway models::merge_gateway::OPENAI_GPT_5_6_SOL, "5.6" [top_tier],
        "GPT-5.6 Sol (Merge Gateway)",
        "OpenAI GPT-5.6 Sol accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt56Terra: MergeGateway models::merge_gateway::OPENAI_GPT_5_6_TERRA, "5.6" [top_tier],
        "GPT-5.6 Terra (Merge Gateway)",
        "OpenAI GPT-5.6 Terra accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayGoogleGemini38Flash: MergeGateway models::merge_gateway::GOOGLE_GEMINI_3_8_FLASH, "3.8" [efficient top_tier],
        "Gemini 3.8 Flash (Merge Gateway)",
        "Google Gemini 3.8 Flash accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayGoogleGemini4Argon: MergeGateway models::merge_gateway::GOOGLE_GEMINI_4_ARGON, "4" [top_tier],
        "Gemini 4 Argon (Merge Gateway)",
        "Google Gemini 4 Argon flagship reasoning model accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayGoogleGemini4Carbon: MergeGateway models::merge_gateway::GOOGLE_GEMINI_4_CARBON, "4" [top_tier],
        "Gemini 4 Carbon (Merge Gateway)",
        "Google Gemini 4 Carbon strongest reasoning model accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayGoogleGemini4Neon: MergeGateway models::merge_gateway::GOOGLE_GEMINI_4_NEON, "4" [efficient top_tier],
        "Gemini 4 Neon (Merge Gateway)",
        "Google Gemini 4 Neon frontier coding, knowledge work, and science model accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayGoogleGemini4Hydrogen: MergeGateway models::merge_gateway::GOOGLE_GEMINI_4_HYDROGEN, "4" [efficient top_tier],
        "Gemini 4 Hydrogen (Merge Gateway)",
        "Google Gemini 4 Hydrogen fast and efficient coding and agentic model accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeHaiku4520251001: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_HAIKU_4_5_20251001, "4.5" [],
        "Claude Haiku 4.5 (Merge Gateway)",
        "Anthropic Claude Haiku 4.5 fast, cost-efficient model accessed through Merge Gateway";
    MergeGatewayAnthropicClaudeHaiku55: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_HAIKU_5_5, "5.5" [efficient],
        "Claude Haiku 5.5 (Merge Gateway)",
        "Anthropic Claude Haiku 5.5 fast, cost-efficient model accessed through Merge Gateway (reasoning not forwarded: no joint reasoning+tools vendor yet)";
    MergeGatewayAnthropicClaudeFable51: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_FABLE_5_1, "5.1" [],
        "Claude Fable 5.1 (Merge Gateway)",
        "Anthropic Claude Fable 5.1 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayAnthropicClaudeFable52: MergeGateway models::merge_gateway::ANTHROPIC_CLAUDE_FABLE_5_2, "5.2" [],
        "Claude Fable 5.2 (Merge Gateway)",
        "Anthropic Claude Fable 5.2 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayDeepseekFlash: MergeGateway models::merge_gateway::DEEPSEEK_FLASH, "4.1" [efficient top_tier],
        "DeepSeek V4.1 Flash 1214 (Merge Gateway)",
        "DeepSeek V4.1 Flash 1214 accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt6Astra: MergeGateway models::merge_gateway::OPENAI_GPT_6_ASTRA, "6" [top_tier],
        "GPT-6 Astra (Merge Gateway)",
        "OpenAI GPT-6 Astra accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt6Sol: MergeGateway models::merge_gateway::OPENAI_GPT_6_SOL, "6" [top_tier],
        "GPT-6 Sol (Merge Gateway)",
        "OpenAI GPT-6 Sol accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt61Sol: MergeGateway models::merge_gateway::OPENAI_GPT_6_1_SOL, "6.1" [top_tier],
        "GPT-6.1 Sol (Merge Gateway)",
        "OpenAI GPT-6.1 Sol accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt61Terra: MergeGateway models::merge_gateway::OPENAI_GPT_6_1_TERRA, "6.1" [top_tier],
        "GPT-6.1 Terra (Merge Gateway)",
        "OpenAI GPT-6.1 Terra accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayOpenAIGpt6Luna: MergeGateway models::merge_gateway::OPENAI_GPT_6_LUNA, "6" [efficient top_tier],
        "GPT-6 Luna (Merge Gateway)",
        "OpenAI GPT-6 Luna accessed through Merge Gateway's OpenAI-compatible endpoint";
    MergeGatewayXiaomimimoMimoV26Pro: MergeGateway models::merge_gateway::XIAOMIMIMO_MIMO_V2_6_PRO, "v2.6" [top_tier],
        "MiMo V2.6 Pro (Merge Gateway)",
        "Xiaomi MiMo V2.6 Pro flagship reasoning model accessed through Merge Gateway";
    MergeGatewayXiaomimimoMimoV26Flash: MergeGateway models::merge_gateway::XIAOMIMIMO_MIMO_V2_6_FLASH, "v2.6" [efficient top_tier],
        "MiMo V2.6 Flash (Merge Gateway)",
        "Xiaomi MiMo V2.6 Flash efficient reasoning model accessed through Merge Gateway";
    MergeGatewayMistralLarge4: MergeGateway models::merge_gateway::MISTRAL_LARGE_4, "4" [top_tier],
        "Mistral Large 4 (Merge Gateway)",
        "Mistral Large 4 open-weight MoE flagship with 1M context accessed through Merge Gateway";
    MergeGatewayMetaMuseSparkOpen: MergeGateway models::merge_gateway::META_MUSE_SPARK_OPEN, "Muse-Spark-Open" [top_tier],
        "Muse Spark Open (Merge Gateway)",
        "Meta Muse Spark Open 816B-A42B open-weight flagship for coding and agentic work with 1M context accessed through Merge Gateway";
    MistralLarge3: Mistral models::mistral::MISTRAL_LARGE_3, "3" [],
        "Mistral Large 3",
        "State-of-the-art open-weight general-purpose multimodal model with Mixture-of-Experts architecture";
    MistralLarge4: Mistral models::mistral::MISTRAL_LARGE_4, also ["mistral-large-2610", "mistral-large-4-0"], "4" [top_tier],
        "Mistral Large 4",
        "Open-weight MoE flagship (49B active / 1.05T total) with 1M context and multimodal support";
    ZaiGlm53: ZAI models::zai::GLM_5_3, "5.3" [top_tier],
        "GLM 5.3",
        "Z.ai flagship coding model with frontier long-horizon agentic performance and 1M-token context";
    ZaiGlm53Flash: ZAI models::zai::GLM_5_3_FLASH, "5.3" [efficient top_tier],
        "GLM 5.3 Flash",
        "Z.ai efficient multimodal model with hybrid sparse+linear attention, 320B total / 18B active, 1M context and native vision";
    ZaiGlm53Flashx: ZAI models::zai::GLM_5_3_FLASHX, "5.3" [efficient top_tier],
        "GLM 5.3 FlashX",
        "Z.ai high-speed Flash variant with faster inference (up to 200 tok/s), 320B total / 18B active, 1M context and native vision";
    ZaiGlm54: ZAI models::zai::GLM_5_4, "5.4" [top_tier],
        "GLM 5.4",
        "Z.ai flagship Loop Transformer model with generalized coding, 1M context and native vision";
    MiMoV26Pro: MiMo models::mimo::MIMO_V2_6_PRO, "v2.6" [top_tier],
        "MiMo V2.6 Pro",
        "Xiaomi's flagship reasoning model with advanced capabilities (1M context)";
    MiMoV26Flash: MiMo models::mimo::MIMO_V2_6_FLASH, "v2.6" [efficient],
        "MiMo V2.6 Flash",
        "Xiaomi's efficient high-volume model for professional office scenarios (1M context)";
    MiMoV26ProUltraspeed: MiMo models::mimo::MIMO_V2_6_PRO_ULTRASPEED, "v2.6" [top_tier],
        "MiMo V2.6 Pro UltraSpeed",
        "Xiaomi's fastest flagship variant for real-time production scenarios (1M context)";
    MoonshotKimiK31Pro: Moonshot models::moonshot::KIMI_K3_1_PRO, "k3.1" [top_tier],
        "Kimi K3.1 Pro (Moonshot)",
        "Kimi K3.1 Pro - Moonshot.ai's 3T-class open-weight flagship with 1M context and always-on reasoning";
    MoonshotKimiK32Flash: Moonshot models::moonshot::KIMI_K3_2_FLASH, "k3.2" [efficient],
        "Kimi K3.2 Flash (Moonshot)",
        "Kimi K3.2 Flash - Moonshot.ai's fast, efficient K3 family model with 1M context, native image/video input, and always-on reasoning";
    MoonshotKimiK3: Moonshot models::moonshot::KIMI_K3, "k3" [top_tier],
        "Kimi K3 (Moonshot)",
        "Kimi K3 - Moonshot.ai's 2.8T parameter flagship with Delta Attention, native vision, 1M context, and always-on deep reasoning";
    OllamaGptOss20b: Ollama models::ollama::GPT_OSS_20B, "oss" [],
        "GPT-OSS 20B (local)",
        "Local GPT-OSS 20B deployment served via Ollama with no external API dependency";
    OllamaGptOss20bCloud: OllamaCloud models::ollama::GPT_OSS_20B_CLOUD, "oss-cloud" [],
        "GPT-OSS 20B (cloud)",
        "Cloud-hosted GPT-OSS 20B accessed through Ollama Cloud for efficient reasoning tasks";
    OllamaGptOss120bCloud: OllamaCloud models::ollama::GPT_OSS_120B_CLOUD, "oss-cloud" [],
        "GPT-OSS 120B (cloud)",
        "Cloud-hosted GPT-OSS 120B accessed through Ollama Cloud for larger reasoning tasks";
    OllamaGlm53Cloud: OllamaCloud models::ollama::GLM_5_3_CLOUD, "glm-5.3" [top_tier],
        "GLM-5.3 (cloud)",
        "Cloud-hosted GLM-5.3 flagship model for long-horizon tasks with 1M context via Ollama Cloud";
    OllamaGlm53FlashCloud: OllamaCloud models::ollama::GLM_5_3_FLASH_CLOUD, "5.3" [efficient top_tier],
        "GLM-5.3 Flash (cloud)",
        "Cloud-hosted multimodal GLM-5.3 Flash model for coding and agentic workflows with 1M context via Ollama Cloud";
    OllamaMinimaxM3Cloud: OllamaCloud models::ollama::MINIMAX_M3_CLOUD, "minimax-m3" [],
        "MiniMax-M3 (cloud)",
        "Cloud-hosted MiniMax-M3 model served via Ollama Cloud";
    OllamaMinimaxM31FlashCloud: OllamaCloud models::ollama::MINIMAX_M3_1_FLASH_CLOUD, "minimax-m3.1" [efficient],
        "MiniMax M3.1 Flash (cloud)",
        "Cloud-hosted ultra-efficient MiniMax M3.1 Flash for agentic coding and computer use with native vision and thinking via Ollama Cloud";
    OllamaMistralLarge4Cloud: OllamaCloud models::ollama::MISTRAL_LARGE_4_CLOUD, "4" [top_tier],
        "Mistral Large 4 (cloud)",
        "Cloud-hosted multimodal Mistral Large 4 model for coding and agentic workflows with 1M context via Ollama Cloud";
    OllamaMuseSparkOpenCloud: OllamaCloud models::ollama::MUSE_SPARK_OPEN_CLOUD, "Muse-Spark-Open" [top_tier],
        "Muse Spark Open (cloud)",
        "Cloud-hosted multimodal Muse Spark Open model for coding, agentic workflows, and long-context reasoning via Ollama Cloud";
    OllamaDeepSeekV41FlashCloud: OllamaCloud models::ollama::DEEPSEEK_V4_1_FLASH_CLOUD, "4.1" [efficient top_tier],
        "DeepSeek V4.1 Flash (cloud)",
        "Cloud-hosted multimodal DeepSeek V4.1 Flash model with 1M context via Ollama Cloud";
    OllamaKimiK3Cloud: OllamaCloud models::ollama::KIMI_K3_CLOUD, "unknown" [],
        "Kimi-K3 (cloud)",
        "Cloud-hosted Kimi K3 flagship model with 1M context and native vision via Ollama Cloud";
    OllamaQwen435bA3b: Ollama models::ollama::QWEN4_35B_A3B, "4" [],
        "Qwen4 35B A3B (Ollama)",
        "Qwen's newest efficient open model for coding, agents, and vision with a 1M-token context";
    OllamaQwen3827b: Ollama models::ollama::QWEN3_8_27B, "3.8" [],
        "Qwen3.8 27B (Ollama)",
        "Dense Qwen3.8 model for coding and long-horizon agentic work";
    OllamaGemma4E4b: Ollama models::ollama::GEMMA_4_E4B, also ["gemma4"], "4" [],
        "Gemma 4 E4B (Ollama)",
        "Compact Gemma 4 model for local reasoning and multimodal coding";
    OllamaGemma426bA4b: Ollama models::ollama::GEMMA_4_26B, "4" [],
        "Gemma 4 26B A4B (Ollama)",
        "Gemma 4 workstation MoE for coding and agentic workflows";
    OllamaInkling2Mini: Ollama models::ollama::INKLING_2_MINI_26B_A5B, "2-mini" [],
        "Inkling 2 Mini (Ollama)",
        "Compact coding and computer-use model with a 1M-token context";
    OllamaInkling2SmallCloud: OllamaCloud models::ollama::INKLING_2_SMALL_CLOUD, "2-small" [],
        "Inkling 2 Small (Ollama Cloud)",
        "Frontier agentic coding and knowledge model with vision and a 1M-token context";
    LlamaCppQwen435bA3b: LlamaCpp models::llamacpp::QWEN4_35B_A3B, "4" [],
        "Qwen4 35B A3B (llama.cpp)",
        "Qwen's newest efficient open model for coding, agents, and vision with a 1M-token context";
    LlamaCppQwen3827b: LlamaCpp models::llamacpp::QWEN3_8_27B, "3.8" [],
        "Qwen3.8 27B (llama.cpp)",
        "Dense Qwen3.8 model for coding and long-horizon agentic work";
    LlamaCppGemma426bA4b: LlamaCpp models::llamacpp::GEMMA_4_26B_A4B, "4" [],
        "Gemma 4 26B A4B (llama.cpp)",
        "Gemma 4 desktop MoE model served through llama.cpp with strong reasoning and fast local inference";
    LlamaCppGemma4E4b: LlamaCpp models::llamacpp::GEMMA_4_E4B, "4" [],
        "Gemma 4 E4B (llama.cpp)",
        "Tiny-footprint Gemma 4 local model served through llama.cpp for phones and low-end laptops";
    LlamaCppGptOss20b: LlamaCpp models::llamacpp::GPT_OSS_20B, "oss" [],
        "GPT-OSS 20B (llama.cpp)",
        "OpenAI's open-weight GPT-OSS 20B model served locally through llama.cpp";
    LlamaCppInkling2Mini: LlamaCpp models::llamacpp::INKLING_2_MINI, "2-mini" [],
        "Inkling 2 Mini (llama.cpp)",
        "Compact coding and computer-use model with a 1M-token context";
    MinimaxM4: Minimax models::minimax::MINIMAX_M4, "M4" [top_tier],
        "MiniMax M4",
        "2.74T-parameter natively multimodal flagship with 66B active parameters per token and a 1M-token context window";
    MinimaxM3: Minimax models::minimax::MINIMAX_M3, "M3" [],
        "MiniMax-M3",
        "Frontier multimodal coding model with 1M context window";
    MinimaxM31Flash: Minimax models::minimax::MINIMAX_M3_1_FLASH, "M3.1" [efficient],
        "MiniMax-M3.1-Flash",
        "Latest ultra-efficient multimodal model with 1M context and tunable thinking depth";
    HuggingFaceOpenAIGptOss20b: HuggingFace models::huggingface::OPENAI_GPT_OSS_20B_MODEL_ID, also [models::huggingface::OPENAI_GPT_OSS_20B], "oss" [],
        "GPT-OSS 20B (HF)",
        "OpenAI GPT-OSS 20B via Hugging Face router";
    HuggingFaceOpenAIGptOss120b: HuggingFace models::huggingface::OPENAI_GPT_OSS_120B_MODEL_ID, also [models::huggingface::OPENAI_GPT_OSS_120B], "oss" [],
        "GPT-OSS 120B (HF)",
        "OpenAI GPT-OSS 120B via Hugging Face router";
    HuggingFaceGlm53FlashTogether: HuggingFace models::huggingface::ZAI_GLM_5_3_FLASH_TOGETHER, "5.3" [efficient top_tier],
        "GLM-5.3 Flash (Together)",
        "Z.ai GLM-5.3 Flash via Together inference provider on HuggingFace router. Efficient multimodal model with hybrid sparse+linear attention (320B/18B, 1M context, native vision).";
    HuggingFaceGlm53Together: HuggingFace models::huggingface::ZAI_GLM_5_3_TOGETHER, "5.3" [top_tier],
        "GLM-5.3 (Together)",
        "Z.ai GLM-5.3 via Together inference provider on HuggingFace router. Frontier coding model with 1M context.";
    HuggingFaceKimiK3Together: HuggingFace models::huggingface::KIMI_K3_TOGETHER, "unknown" [],
        "Kimi K3 (Together)",
        "Kimi K3 2.8T flagship with 1M context and native vision via Together inference provider on HuggingFace router.";
    HuggingFaceMinimaxM3Novita: HuggingFace models::huggingface::MINIMAX_M3_NOVITA, "m3" [top_tier],
        "MiniMax-M3 (Novita)",
        "MiniMax-M3 model via Novita inference provider on HuggingFace router. Frontier multimodal coding model with 1M context window.";
    HuggingFaceMuseSparkOpenBaseten: HuggingFace models::huggingface::META_MUSE_SPARK_OPEN_BASETEN, also ["meta-models/Muse-Spark-Open-816B-A42B"], "Muse-Spark-Open" [top_tier],
        "Muse Spark Open (HF/Baseten)",
        "Meta Muse Spark Open 816B-A42B open-weight flagship for coding and agentic work with 1M context via Baseten on HuggingFace router.";
    StepFun5: StepFun models::stepfun::STEP_5, "5" [top_tier],
        "Step 5",
        "StepFun's flagship agentic model with 1M context, native image/video input, and tool calling.";
    XaiGrok46: XAI models::xai::GROK_4_6, "4.6" [top_tier],
        "Grok 4.6",
        "xAI's flagship reasoning model with reasoning_effort support (500k context)";
    XaiGrok47: XAI models::xai::GROK_4_7, "4.7" [top_tier],
        "Grok 4.7",
        "xAI's flagship reasoning model with reasoning_effort support (500k context)";
    VercelAnthropicClaudeSonnet5: Vercel models::vercel::ANTHROPIC_CLAUDE_SONNET_5, "5" [],
        "Claude Sonnet 5 (Vercel AI Gateway)",
        "Anthropic Claude Sonnet 5 served through the Vercel AI Gateway (ai-gateway.vercel.sh)";
    VercelAnthropicClaudeSonnet56: Vercel models::vercel::ANTHROPIC_CLAUDE_SONNET_5_6, "5.6" [],
        "Claude Sonnet 5.6 (Vercel AI Gateway)",
        "Anthropic Claude Sonnet 5.6 served through the Vercel AI Gateway (ai-gateway.vercel.sh)";
    VercelAnthropicClaudeOpus5: Vercel models::vercel::ANTHROPIC_CLAUDE_OPUS_5, "5" [],
        "Claude Opus 5 (Vercel AI Gateway)",
        "Anthropic Claude Opus 5 flagship model served through the Vercel AI Gateway (ai-gateway.vercel.sh)";
    VercelAnthropicClaudeOpus55: Vercel models::vercel::ANTHROPIC_CLAUDE_OPUS_5_5, "5.5" [],
        "Claude Opus 5.5 (Vercel AI Gateway)",
        "Anthropic Claude Opus 5.5 flagship model served through the Vercel AI Gateway (ai-gateway.vercel.sh)";
    VercelAnthropicClaudeOpus56: Vercel models::vercel::ANTHROPIC_CLAUDE_OPUS_5_6, "5.6" [],
        "Claude Opus 5.6 (Vercel AI Gateway)",
        "Anthropic Claude Opus 5.6 flagship model served through the Vercel AI Gateway (ai-gateway.vercel.sh)";
    VercelAnthropicClaudeHaiku45: Vercel models::vercel::ANTHROPIC_CLAUDE_HAIKU_4_5, "4.5" [],
        "Claude Haiku 4.5 (Vercel AI Gateway)",
        "Anthropic Claude Haiku 4.5 fast, cost-efficient model served through the Vercel AI Gateway";
    VercelOpenAiGpt56Sol: Vercel models::vercel::OPENAI_GPT_5_6_SOL, "5.6" [],
        "GPT-5.6 Sol (Vercel AI Gateway)",
        "OpenAI GPT-5.6 Sol flagship reasoning model served through the Vercel AI Gateway";
    VercelOpenAiGpt6Astra: Vercel models::vercel::OPENAI_GPT_6_ASTRA, "6" [],
        "GPT-6 Astra (Vercel AI Gateway)",
        "OpenAI GPT-6 Astra flagship reasoning model served through the Vercel AI Gateway";
    VercelOpenAiGpt56Luna: Vercel models::vercel::OPENAI_GPT_5_6_LUNA, "5.6" [],
        "GPT-5.6 Luna (Vercel AI Gateway)",
        "OpenAI GPT-5.6 Luna cost-efficient reasoning model served through the Vercel AI Gateway";
    VercelOpenAiGpt6Sol: Vercel models::vercel::OPENAI_GPT_6_SOL, "6" [],
        "GPT-6 Sol (Vercel AI Gateway)",
        "OpenAI GPT-6 Sol cost-efficient high-end reasoning model served through the Vercel AI Gateway";
    VercelOpenAiGpt6Luna: Vercel models::vercel::OPENAI_GPT_6_LUNA, "6" [],
        "GPT-6 Luna (Vercel AI Gateway)",
        "OpenAI GPT-6 Luna fast cost-efficient reasoning model served through the Vercel AI Gateway";
    VercelGoogleGemini38Flash: Vercel models::vercel::GOOGLE_GEMINI_3_8_FLASH, "3.8" [],
        "Gemini 3.8 Flash (Vercel AI Gateway)",
        "Google Gemini 3.8 Flash fast, cost-efficient model served through the Vercel AI Gateway";
    VercelDeepseekFlash: Vercel models::vercel::DEEPSEEK_FLASH, "4.1" [efficient top_tier],
        "DeepSeek V4.1 Flash (Vercel AI Gateway)",
        "DeepSeek V4.1 Flash latest flash model served through the Vercel AI Gateway";
    VercelMoonshotaiKimiK3: Vercel models::vercel::MOONSHOTAI_KIMI_K3, "k3" [],
        "Kimi K3 (Vercel AI Gateway)",
        "Moonshot AI Kimi K3 flagship reasoning model served through the Vercel AI Gateway";
    VercelMinimaxM3: Vercel models::vercel::MINIMAX_M3, "M3" [],
        "MiniMax M3 (Vercel AI Gateway)",
        "MiniMax M3 model served through the Vercel AI Gateway";
    VercelSpacexaiGrok47: Vercel models::vercel::SPACEXAI_GROK_4_7, "4.7" [top_tier],
        "Grok 4.7 (Vercel AI Gateway)",
        "xAI Grok 4.7 reasoning model served through the Vercel AI Gateway";
}
