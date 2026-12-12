//! `meta` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_meta,
        display: table_display_meta,
        description: table_description_meta,
        provider: table_provider_meta,
        parse: parse_table_meta,
    },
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
}
