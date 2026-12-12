//! `nvidia` rows for the hand-written model catalog. See `super` for the
//! table contract, parse-order rules, and the aggregator accessors.

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

model_id_table! {
    fns: {
        id: table_id_nvidia,
        display: table_display_nvidia,
        description: table_description_nvidia,
        provider: table_provider_nvidia,
        parse: parse_table_nvidia,
    },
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
}
