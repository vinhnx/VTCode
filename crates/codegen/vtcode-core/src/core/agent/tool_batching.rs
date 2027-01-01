//! Tool call batching for parallel execution.
//!
//! Groups tool calls into sequential and parallel batches based on their
//! read-only classification and preflight safety status. Read-only tools
//! can be parallelized; mutating tools must be sequential.

use serde_json::Value;

/// A single step in a fallback chain.
#[derive(Debug, Clone)]
pub struct FallbackStep {
    pub(crate) tool_name: String,
    pub(crate) args: Value,
}

/// A recommended fallback tool call if the primary fails.
#[derive(Debug, Clone)]
pub struct FallbackRecommendation {
    pub tool_name: String,
    pub args: Value,
    /// Ordered chain of additional fallbacks to try if the primary
    /// `tool_name`/`args` fails.  Each step is tried in sequence.
    pub chain: Vec<FallbackStep>,
}

impl FallbackRecommendation {
    /// Returns `true` when the recommendation carries a non-empty tool name
    /// so downstream callers can skip invalid fallbacks early.
    pub(crate) fn is_valid(&self) -> bool {
        !self.tool_name.trim().is_empty()
    }

    /// Total number of fallback steps including the primary.
    pub(crate) fn step_count(&self) -> usize {
        1 + self.chain.len()
    }

    /// Iterate all fallback steps: primary first, then chain.
    pub(crate) fn steps(&self) -> impl Iterator<Item = FallbackStep> {
        std::iter::once(FallbackStep {
            tool_name: self.tool_name.clone(),
            args: self.args.clone(),
        })
        .chain(self.chain.iter().cloned())
    }
}

/// A prepared tool call with its classification and effective arguments.
#[derive(Debug, Clone)]
pub struct PreparedToolCall {
    pub canonical_name: String,
    pub readonly_classification: bool,
    pub parallel_safe_after_preflight: bool,
    pub effective_args: Value,
    pub fallback_recommendation: Option<FallbackRecommendation>,
}

impl PreparedToolCall {
    pub(crate) fn new(
        canonical_name: String,
        readonly_classification: bool,
        parallel_safe_after_preflight: bool,
        effective_args: Value,
    ) -> Self {
        Self {
            canonical_name,
            readonly_classification,
            parallel_safe_after_preflight,
            effective_args,
            fallback_recommendation: None,
        }
    }

    pub fn with_fallback_recommendation(mut self, fallback_recommendation: Option<FallbackRecommendation>) -> Self {
        self.fallback_recommendation = fallback_recommendation;
        self
    }

    pub(crate) fn can_parallelize(&self) -> bool {
        self.readonly_classification && self.parallel_safe_after_preflight
    }
}

/// Whether a batch of tool calls should be executed sequentially or in parallel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparedToolBatchKind {
    Sequential,
    ParallelReadonly,
}

/// Plans contiguous execution groups while respecting an optional
/// parallel fan-out limit. A limit of zero means unlimited parallelism.
pub fn plan_batch_layout(
    parallelizable: impl IntoIterator<Item = bool>,
    allow_parallel: bool,
    max_parallel: usize,
) -> Vec<(PreparedToolBatchKind, usize)> {
    let mut layout = Vec::new();
    let mut parallel_batch_len = 0usize;

    for can_parallelize in parallelizable {
        if allow_parallel && can_parallelize {
            parallel_batch_len += 1;
            continue;
        }

        if parallel_batch_len > 0 {
            push_parallel_batch_layout(&mut layout, &mut parallel_batch_len, max_parallel);
        }
        layout.push((PreparedToolBatchKind::Sequential, 1));
    }

    push_parallel_batch_layout(&mut layout, &mut parallel_batch_len, max_parallel);

    layout
}

fn push_parallel_batch_layout(
    layout: &mut Vec<(PreparedToolBatchKind, usize)>,
    parallel_batch_len: &mut usize,
    max_parallel: usize,
) {
    let mut remaining = *parallel_batch_len;
    let effective_limit = if max_parallel == 0 { usize::MAX } else { max_parallel };

    while remaining > 0 {
        let batch_len = remaining.min(effective_limit);
        match batch_len {
            1 => layout.push((PreparedToolBatchKind::Sequential, 1)),
            len => layout.push((PreparedToolBatchKind::ParallelReadonly, len)),
        }
        remaining -= batch_len;
    }

    *parallel_batch_len = 0;
}

#[cfg(test)]
mod tests {
    use super::{PreparedToolBatchKind, plan_batch_layout};

    #[test]
    fn bounded_layout_splits_parallel_groups_without_reordering() {
        let layout = plan_batch_layout([true, true, true, false, true], true, 2);

        assert_eq!(
            layout,
            vec![
                (PreparedToolBatchKind::ParallelReadonly, 2),
                (PreparedToolBatchKind::Sequential, 1),
                (PreparedToolBatchKind::Sequential, 1),
                (PreparedToolBatchKind::Sequential, 1),
            ]
        );
    }

    #[test]
    fn single_parallel_call_is_serialized_when_limit_is_one() {
        let layout = plan_batch_layout([true], true, 1);

        assert_eq!(layout, vec![(PreparedToolBatchKind::Sequential, 1)]);
    }

    #[test]
    fn unlimited_layout_groups_only_contiguous_parallel_calls() {
        assert_eq!(
            plan_batch_layout([true, true, false], true, 0),
            vec![
                (PreparedToolBatchKind::ParallelReadonly, 2),
                (PreparedToolBatchKind::Sequential, 1)
            ]
        );
        assert_eq!(
            plan_batch_layout([true, false, true], true, 0),
            vec![(PreparedToolBatchKind::Sequential, 1); 3],
            "a mutating call separates reads"
        );
        assert_eq!(
            plan_batch_layout([true, true], false, 0),
            vec![(PreparedToolBatchKind::Sequential, 1); 2],
            "parallel execution is disabled"
        );
    }
}
