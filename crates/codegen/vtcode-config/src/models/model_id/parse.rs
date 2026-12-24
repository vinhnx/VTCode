use std::str::FromStr;

use crate::models::ModelParseError;

use super::ModelId;

impl FromStr for ModelId {
    type Err = ModelParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        use crate::constants::models;
        let trimmed = s.trim();

        if trimmed == models::zai::GLM_5_3 {
            return Ok(ModelId::ZaiGlm53);
        }

        if trimmed == models::zai::GLM_5_4 {
            return Ok(ModelId::ZaiGlm54);
        }

        if trimmed == models::GPT_5_CODEX {
            return Ok(ModelId::GPT56Sol);
        }

        if trimmed == "gpt-5.4" {
            return Ok(ModelId::GPT56Sol);
        }

        // Retired 1017 snapshot: user configs naming it resolve to the
        // OpenRouter 1214 variant (the pre-roll precedence for this shared
        // string) so the stored model keeps working after the roll.
        if trimmed == "deepseek/deepseek-v4.1-flash-1017" {
            return Ok(ModelId::OpenRouterDeepSeekFlash);
        }

        if let Some(model) = Self::parse_openrouter_model(trimmed) {
            return Ok(model);
        }

        if let Some(model) = Self::parse_table(trimmed) {
            return Ok(model);
        }

        match trimmed {
            // OpenRouter models without generated metadata
            "moonshotai/kimi-k3" => Ok(ModelId::OpenRouterMoonshotaiKimiK3),
            _ => {
                if let Some(model) = Self::parse_openrouter_model(s) {
                    Ok(model)
                } else {
                    Err(ModelParseError::InvalidModel(s.to_string()))
                }
            }
        }
    }
}
