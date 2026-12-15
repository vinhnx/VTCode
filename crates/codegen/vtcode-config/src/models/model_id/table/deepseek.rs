//! `deepseek` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_deepseek,
        display: table_display_deepseek,
        description: table_description_deepseek,
        provider: table_provider_deepseek,
        parse: parse_table_deepseek,
    },
    DeepSeekFlash {
        provider: DeepSeek,
        id: models::deepseek::DEEPSEEK_FLASH,
        display: "DeepSeek V4.1 Flash 1214",
        description: "DeepSeek-V4.1-Flash-1214 served natively as deepseek-flash, with improved reasoning, efficiency, and agent capabilities",
    },
    // Official Meta AI models
}
