//! Merge Gateway wire/domain contract boundary.
//!
//! Focused serde-friendly models for catalog and Responses payloads.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use vtcode_commons::tool_types::CompactStr;

fn default_list_object() -> CompactStr {
    "list".into()
}

fn default_usd() -> CompactStr {
    "USD".into()
}

fn default_standard_service_tiers() -> Vec<MergeServiceTier> {
    vec![MergeServiceTier::Standard]
}

fn is_false(value: &bool) -> bool {
    !*value
}

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $value:literal,)+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant,)+
            #[serde(other)]
            Unknown,
        }
    };
}

string_enum! {
    MergeAvailabilityStatus {
        Available => "available",
        Deprecated => "deprecated",
    }
}

string_enum! {
    MergeInputModality {
        Text => "text",
        Image => "image",
        Document => "document",
        Embedding => "embedding",
    }
}

string_enum! {
    MergeOutputModality {
        Text => "text",
        ToolUse => "tool_use",
        Embedding => "embedding",
    }
}

string_enum! {
    MergeServiceTier {
        Standard => "standard",
        Flex => "flex",
        Priority => "priority",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MergeModelsListQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeModelCatalogResponse {
    #[serde(default = "default_list_object")]
    pub object: CompactStr,
    pub data: Vec<MergeModelRecord>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<CompactStr>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeModelRecord {
    pub availability_status: MergeAvailabilityStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<CompactStr>,
    pub model: CompactStr,
    pub provider: CompactStr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vendors: BTreeMap<CompactStr, MergeVendorModelInfo>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeVendorModelInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_date: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_status: Option<MergeAvailabilityStatus>,
    pub capabilities: MergeVendorCapabilities,
    pub pricing: MergeModelPricing,
    #[serde(default = "default_standard_service_tiers", skip_serializing_if = "Vec::is_empty")]
    pub service_tiers: Vec<MergeServiceTier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zdr: Option<bool>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeVendorCapabilities {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input: Vec<MergeInputModality>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output: Vec<MergeOutputModality>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub supports_tool_calling: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub supports_tool_choice: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub supports_structured_outputs: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<MergeReasoningCapability>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

impl MergeVendorCapabilities {
    pub fn supports_reasoning(&self) -> bool {
        self.reasoning.is_some()
    }

    pub fn reasoning_controls(&self) -> Vec<CompactStr> {
        self.reasoning
            .as_ref()
            .map(|reasoning| reasoning.controls.clone())
            .unwrap_or_default()
    }

    pub fn reasoning_disable_supported(&self) -> bool {
        self.reasoning
            .as_ref()
            .map(|reasoning| reasoning.disable_supported)
            .unwrap_or(false)
    }
}

/// Per-vendor reasoning capability advertised through Merge's `/v1/models`
/// catalog. Reasoning controls are route-specific: either a provider-native
/// `reasoning_effort` or a Gateway-managed `thinking.budget_tokens`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeReasoningCapability {
    #[serde(default, skip_serializing_if = "is_false")]
    pub configurable: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disable_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_style: Option<CompactStr>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeModelPricing {
    #[serde(default = "default_usd", skip_serializing_if = "is_default_usd")]
    pub currency: CompactStr,
    pub input_per_million: f64,
    pub output_per_million: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flex: Option<MergeTierPricing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<MergeTierPricing>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

fn is_default_usd(value: &CompactStr) -> bool {
    value.as_str() == "USD"
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeTierPricing {
    pub input_per_million: f64,
    pub output_per_million: f64,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merge_models_catalog_decodes_pagination_and_capabilities() {
        let payload = json!({
            "object": "list",
            "data": [
                {
                    "availability_status": "available",
                    "created_at": "2025-05-14T00:00:00Z",
                    "display_name": "Claude Opus 4.6",
                    "model": "anthropic/claude-opus-4.6",
                    "provider": "anthropic",
                    "updated_at": "2026-03-01T00:00:00Z",
                    "vendors": {
                        "anthropic": {
                            "availability_status": "available",
                            "capabilities": {
                                "input": ["text", "image"],
                                "output": ["text", "tool_use"],
                                "streaming": true,
                                "supports_structured_outputs": true,
                                "supports_tool_calling": true,
                                "supports_tool_choice": true
                            },
                            "context_window": 1_000_000,
                            "launch_date": "2025-05-14",
                            "max_output_tokens": 32_768,
                            "pricing": {
                                "currency": "USD",
                                "input_per_million": 2.5,
                                "output_per_million": 10.0,
                                "flex": {
                                    "input_per_million": 1.25,
                                    "output_per_million": 5.0
                                }
                            },
                            "service_tiers": ["standard", "flex"],
                            "future_flag": true
                        }
                    },
                    "future_model_field": "kept"
                }
            ],
            "has_more": true,
            "next_cursor": "cursor_2",
            "future_envelope_field": {"page": 1}
        });

        let response: MergeModelCatalogResponse = serde_json::from_value(payload).expect("catalog payload");
        assert!(response.has_more);
        assert_eq!(response.next_cursor.as_deref(), Some("cursor_2"));
        assert_eq!(response.extra.get("future_envelope_field").expect("extra envelope"), &json!({"page": 1}));

        let record = &response.data[0];
        assert_eq!(record.model, "anthropic/claude-opus-4.6");
        assert_eq!(record.display_name.as_deref(), Some("Claude Opus 4.6"));
        assert_eq!(record.extra.get("future_model_field").expect("extra model"), &json!("kept"));

        let vendor = record.vendors.get("anthropic").expect("vendor info");
        assert_eq!(vendor.availability_status, Some(MergeAvailabilityStatus::Available));
        assert_eq!(vendor.capabilities.input, vec![MergeInputModality::Text, MergeInputModality::Image]);
        assert_eq!(vendor.capabilities.output, vec![MergeOutputModality::Text, MergeOutputModality::ToolUse]);
        assert!(vendor.capabilities.streaming);
        assert!(vendor.capabilities.supports_structured_outputs);
        assert!(vendor.capabilities.supports_tool_calling);
        assert!(vendor.capabilities.supports_tool_choice);
        assert_eq!(vendor.context_window, Some(1_000_000));
        assert_eq!(vendor.max_output_tokens, Some(32_768));
        assert_eq!(vendor.service_tiers, vec![MergeServiceTier::Standard, MergeServiceTier::Flex]);
        assert_eq!(vendor.pricing.currency, "USD");
        assert!((vendor.pricing.input_per_million - 2.5).abs() < f64::EPSILON);
        assert!((vendor.pricing.output_per_million - 10.0).abs() < f64::EPSILON);
        assert!((vendor.pricing.flex.as_ref().expect("flex pricing").input_per_million - 1.25).abs() < f64::EPSILON);
        assert!((vendor.pricing.flex.as_ref().expect("flex pricing").output_per_million - 5.0).abs() < f64::EPSILON);
        assert_eq!(vendor.extra.get("future_flag").expect("extra vendor"), &json!(true));
    }
}
