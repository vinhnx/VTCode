//! `stepfun` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_stepfun,
        display: table_display_stepfun,
        description: table_description_stepfun,
        provider: table_provider_stepfun,
        parse: parse_table_stepfun,
    },
    StepFun5 {
        provider: StepFun,
        id: models::stepfun::STEP_5,
        display: "Step 5",
        description: "StepFun's flagship agentic model with 1M context, native image/video input, and tool calling.",
    },
    // Evolink gateway models (namespaced; the provider strips the `evolink/` prefix)
}
