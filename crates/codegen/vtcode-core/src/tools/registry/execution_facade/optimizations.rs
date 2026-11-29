//! Per-call performance bookkeeping for the execution facade: memory-pool
//! auto-tuning and the hot tool-cache lookup. Neither changes which tool runs.

use std::sync::Arc;

use crate::core::memory_pool::SizeRecommendation;
use crate::tools::traits::Tool;

use super::ToolRegistry;

impl ToolRegistry {
    /// Auto-tune the memory pool and look up the hot-cached tool for
    /// `canonical_name`, refreshing its entry when the call used an alias.
    ///
    /// The cache is keyed by canonical name, so the lookup must follow alias
    /// resolution: keyed by the raw alias, aliased tools would never hit.
    pub(super) fn apply_call_optimizations(&self, requested_name: &str, canonical_name: &str) -> Option<Arc<dyn Tool>> {
        if self.optimization_config.memory_pool.enabled {
            let recommendation = self.memory_pool.auto_tune(&self.optimization_config.memory_pool);
            let all_maintain = matches!(
                (
                    recommendation.string_size_recommendation,
                    recommendation.value_size_recommendation,
                    recommendation.vec_size_recommendation
                ),
                (SizeRecommendation::Maintain, SizeRecommendation::Maintain, SizeRecommendation::Maintain)
            );
            if !all_maintain {
                tracing::debug!(
                    "Memory pool tuning recommendation: string={:?}, value={:?}, vec={:?}, allocations_avoided={}",
                    recommendation.string_size_recommendation,
                    recommendation.value_size_recommendation,
                    recommendation.vec_size_recommendation,
                    recommendation.total_allocations_avoided
                );
            }
        }

        if !self.optimization_config.tool_registry.use_optimized_registry {
            return None;
        }
        let cached_tool = self.hot_tool_cache.read().peek(canonical_name).cloned();
        if let Some(tool_arc) = cached_tool.as_ref()
            && canonical_name != requested_name
        {
            self.hot_tool_cache.write().put(canonical_name.to_owned(), tool_arc.clone());
        }
        cached_tool
    }
}
