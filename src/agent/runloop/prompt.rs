use anyhow::Context;

use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
#[cfg(test)]
use vtcode_core::llm::provider as uni;
use vtcode_core::llm::{
    LightweightFeature, collect_single_response, create_provider_for_model_route, resolve_lightweight_route,
};

const MIN_PROMPT_LENGTH_FOR_REFINEMENT: usize = 20;
const MIN_PROMPT_WORDS_FOR_REFINEMENT: usize = 4;
const SHORT_PROMPT_WORD_THRESHOLD: usize = 6;
const MAX_REFINED_WORD_MULTIPLIER: usize = 3;
const MIN_KEYWORD_LENGTH: usize = 3;
const MIN_KEYWORD_OVERLAP_RATIO: f32 = 0.5;

#[path = "prompt_refinement.rs"]
mod prompt_refinement;
#[cfg(test)]
#[path = "prompt_tests.rs"]
mod prompt_tests;
#[cfg(test)]
use prompt_refinement::should_accept_refinement;
use prompt_refinement::{REFINEMENT_TIMEOUT, accepted_refinement, refinement_request, should_attempt_refinement};

pub(crate) async fn refine_user_prompt_if_enabled(
    raw: &str,
    cfg: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
) -> String {
    let Some(vtc) = vt_cfg else {
        return raw.to_string();
    };
    if !vtc.agent.refine_prompts_enabled {
        return raw.to_string();
    }
    if std::env::var("VTCODE_PROMPT_REFINER_STUB").is_ok() {
        return format!("[REFINED] {raw}");
    }

    if !should_attempt_refinement(raw) {
        return raw.to_string();
    }

    let routes = resolve_lightweight_route(
        cfg,
        Some(vtc),
        LightweightFeature::PromptRefinement,
        Some(vtc.agent.refine_prompts_model.as_str()),
    );
    if let Some(warning) = &routes.warning {
        tracing::warn!(warning = %warning, "prompt refinement route adjusted");
    }

    match try_refine_prompt_with_route(raw, cfg, Some(vtc), &routes.primary).await {
        Ok(Some(text)) => text,
        Ok(None) | Err(_) if routes.fallback_to_main_model().is_some() => {
            let fallback = routes.fallback_to_main_model().expect("checked fallback");
            tracing::warn!(
                model = %routes.primary.model,
                fallback_model = %fallback.model,
                "prompt refinement failed on lightweight route; retrying with main model"
            );
            match try_refine_prompt_with_route(raw, cfg, Some(vtc), fallback).await {
                Ok(Some(text)) => text,
                _ => raw.to_string(),
            }
        }
        _ => raw.to_string(),
    }
}

async fn try_refine_prompt_with_route(
    raw: &str,
    cfg: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    route: &vtcode_core::llm::ModelRoute,
) -> Result<Option<String>, anyhow::Error> {
    let Some(vt_cfg) = vt_cfg else {
        return Ok(None);
    };
    let refiner = create_provider_for_model_route(route, cfg, Some(vt_cfg))?;
    let req = refinement_request(
        refiner.as_ref(),
        raw,
        &route.model,
        refiner.supported_reasoning_efforts(&route.model),
        vt_cfg.agent.refine_temperature,
    );
    let response = tokio::time::timeout(REFINEMENT_TIMEOUT, collect_single_response(refiner.as_ref(), req))
        .await
        .context("prompt refinement timed out")??;
    Ok(accepted_refinement(raw, response))
}

// ============================================================================
// Vibe Coding Support - Lazy/Vague Request Enrichment
// ============================================================================
