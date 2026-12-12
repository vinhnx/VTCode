//! `openai` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_openai,
        display: table_display_openai,
        description: table_description_openai,
        provider: table_provider_openai,
        parse: parse_table_openai,
    },
    GPT63Astra {
        provider: OpenAI,
        id: models::openai::GPT_6_3_ASTRA,
        display: "GPT-6.3 Astra",
        description: "Flagship model for hardest coding, visual design, and professional work, with persistent reasoning",
    },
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
}
