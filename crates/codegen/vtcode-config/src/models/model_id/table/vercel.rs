//! `vercel` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_vercel,
        display: table_display_vercel,
        description: table_description_vercel,
        provider: table_provider_vercel,
        parse: parse_table_vercel,
    },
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
    VercelAnthropicClaudeSonnet56 {
        provider: Vercel,
        id: models::vercel::ANTHROPIC_CLAUDE_SONNET_5_6,
        display: "Claude Sonnet 5.6 (Vercel AI Gateway)",
        description: "Anthropic Claude Sonnet 5.6 served through the Vercel AI Gateway (ai-gateway.vercel.sh)",
    },
    VercelAnthropicClaudeOpus56 {
        provider: Vercel,
        id: models::vercel::ANTHROPIC_CLAUDE_OPUS_5_6,
        display: "Claude Opus 5.6 (Vercel AI Gateway)",
        description: "Anthropic Claude Opus 5.6 flagship model served through the Vercel AI Gateway (ai-gateway.vercel.sh)",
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
