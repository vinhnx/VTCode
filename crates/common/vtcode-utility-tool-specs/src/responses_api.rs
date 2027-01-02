use crate::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponsesApiTool {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub strict: bool,
    pub parameters: JsonSchema,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FreeformTool {
    name: String,
    description: String,
    format: FreeformToolFormat,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FreeformToolFormat {
    lark_grammar: Option<String>,
    examples: Vec<String>,
}
