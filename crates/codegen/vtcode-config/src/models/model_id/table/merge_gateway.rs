//! `merge_gateway` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_merge_gateway,
        display: table_display_merge_gateway,
        description: table_description_merge_gateway,
        provider: table_provider_merge_gateway,
        parse: parse_table_merge_gateway,
    },
    MergeGatewayDefaultRouting {
        provider: MergeGateway,
        id: models::merge_gateway::DEFAULT_ROUTING,
        display: "Default Routing (Merge Gateway)",
        description: "Merge Gateway's automatic route selection across configured model vendors",
    },
    MergeGatewayOpenAIGpt63Astra {
        provider: MergeGateway,
        id: models::merge_gateway::OPENAI_GPT_6_3_ASTRA,
        display: "GPT-6.3 Astra (Merge Gateway)",
        description: "OpenAI GPT-6.3 Astra accessed through Merge Gateway's OpenAI-compatible endpoint",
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
    MergeGatewayAnthropicClaudeOpus56 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_OPUS_5_6,
        display: "Claude Opus 5.6 (Merge Gateway)",
        description: "Anthropic Claude Opus 5.6 accessed through Merge Gateway's OpenAI-compatible endpoint",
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
    MergeGatewayAnthropicClaudeSonnet56 {
        provider: MergeGateway,
        id: models::merge_gateway::ANTHROPIC_CLAUDE_SONNET_5_6,
        display: "Claude Sonnet 5.6 (Merge Gateway)",
        description: "Anthropic Claude Sonnet 5.6 accessed through Merge Gateway's OpenAI-compatible endpoint",
    },
    MergeGatewayDeepseekFlash {
        provider: MergeGateway,
        id: models::merge_gateway::DEEPSEEK_FLASH,
        display: "DeepSeek V4.1 Flash 1214 (Merge Gateway)",
        description: "DeepSeek V4.1 Flash 1214 accessed through Merge Gateway's OpenAI-compatible endpoint",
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
}
