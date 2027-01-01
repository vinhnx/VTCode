//! Cached content search behind the `grep_file` and file-listing tools.

use crate::cache::{DEFAULT_CACHE_TTL, UnifiedCache, estimate_json_size};
use anyhow::Result;
use serde_json::Value;
use std::sync::Arc;

// Backend items (input/result types, streaming helpers) are re-exported here
// so existing `crate::tools::grep_file::*` paths keep resolving.
pub(crate) use super::grep_backend::*;

/// How many recent searches are kept.
const CACHED_SEARCHES: usize = 100;

/// Content search with an LRU cache of recent results.
pub struct GrepSearchManager {
    cache: UnifiedCache<GrepSearchInput, GrepSearchResult>,
}

impl Default for GrepSearchManager {
    fn default() -> Self {
        Self {
            cache: UnifiedCache::new(CACHED_SEARCHES, DEFAULT_CACHE_TTL),
        }
    }
}

impl GrepSearchManager {
    fn finalize_matches(mut matches: Vec<Value>, input: &GrepSearchInput) -> (Vec<Value>, bool, usize) {
        let mut truncated = false;
        let max_results = input.max_results.unwrap_or(MAX_SEARCH_RESULTS.get());

        if max_results == 0 {
            return (Vec::new(), !matches.is_empty(), 0);
        }

        // Count total "match" type entries before any truncation.
        let total_match_count = matches
            .iter()
            .filter(|e| e.get("type").and_then(Value::as_str) == Some("match"))
            .count();

        // Count only "match" type entries (not "context", "begin", "end") so that
        // context lines don't crowd out actual matches from the result set.
        let mut match_count = 0usize;
        let mut cut_index = matches.len();
        for (i, entry) in matches.iter().enumerate() {
            let is_match = entry.get("type").and_then(Value::as_str).is_some_and(|t| t == "match");
            if is_match {
                match_count += 1;
                if match_count >= max_results {
                    // Keep everything up to and including this match, plus any
                    // trailing context lines that belong to it.
                    cut_index = i + 1;
                    // Advance past trailing context lines for this match.
                    for rest in matches.iter().skip(i + 1) {
                        let tp = rest.get("type").and_then(Value::as_str);
                        if tp == Some("context") {
                            cut_index += 1;
                        } else {
                            break;
                        }
                    }
                    break;
                }
            }
        }
        // Check if there are more match-type entries beyond our cut point.
        if matches[cut_index..]
            .iter()
            .any(|e| e.get("type").and_then(Value::as_str) == Some("match"))
        {
            truncated = true;
        }
        if cut_index < matches.len() {
            matches.truncate(cut_index);
        }

        if let Some(limit) = input.max_result_bytes {
            let mut total = 0usize;
            let mut kept_count = 0;
            for entry in &matches {
                let entry_bytes = estimate_json_size(entry) as usize;
                if total + entry_bytes > limit {
                    truncated = true;
                    break;
                }
                total += entry_bytes;
                kept_count += 1;
            }
            matches.truncate(kept_count);
        }

        (matches, truncated, total_match_count)
    }

    /// Perform an actual content search with the given input parameters
    pub(crate) async fn perform_search(&self, input: GrepSearchInput) -> Result<GrepSearchResult> {
        let timeout = input.timeout.unwrap_or(DEFAULT_SEARCH_TIMEOUT);
        // The timeout does not affect the result, so it is not part of the key.
        let input = GrepSearchInput { timeout: None, ..input };
        if let Some(cached) = self.cache.get(&input) {
            return Ok((*cached).clone());
        }

        // The search runs on a blocking thread owned by the future, so a
        // timeout stops the scan instead of leaving it running.
        let outcome = tokio::time::timeout(timeout, run_search_backend(&input)).await;
        let (matches, truncated, total_match_count) = match outcome {
            Ok(Ok(matches)) => Self::finalize_matches(matches, &input),
            Ok(Err(worker_err)) => {
                return Err(worker_err.context("content search worker failed"));
            }
            Err(_elapsed) => {
                return Err(anyhow::anyhow!(
                    "content search timed out after {}s; the search was cancelled",
                    timeout.as_secs()
                ));
            }
        };

        let result = GrepSearchResult {
            query: input.pattern.clone(),
            matches,
            truncated,
            total_matches: if truncated { Some(total_match_count) } else { None },
        };

        // Cache only searches with a real hit. A search without one still
        // carries begin/end events, and the cache does not see file changes, so
        // caching it would hide matches that are created before it expires.
        if total_match_count > 0 {
            let size_bytes = result.matches.iter().map(estimate_json_size).sum();
            self.cache.insert(input, Arc::new(result.clone()), size_bytes);
        }

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::code_language::CodeLanguage;
    use serde_json::json;
    use tempfile::TempDir;

    #[tokio::test]
    async fn perform_search_caches_matches_but_leaves_no_hit_results_uncached() {
        let workspace = TempDir::new().expect("workspace");
        std::fs::write(workspace.path().join("hit.rs"), "needle\n").expect("fixture");
        let manager = GrepSearchManager::default();

        // Negative side: a no-match search returns Ok with the empty stream
        // events (begin/end/summary) but no `match` records, and must leave
        // the cache empty. Pin the observable cache size across a repeated identical query.
        let miss_input =
            GrepSearchInput::with_defaults("absent-token".to_string(), workspace.path().to_string_lossy().into_owned());
        let first_miss = manager.perform_search(miss_input.clone()).await.expect("no-match search");
        assert!(
            !first_miss
                .matches
                .iter()
                .any(|entry| entry.get("type").and_then(Value::as_str) == Some("match")),
            "a no-hit search must carry no match records, got: {:?}",
            first_miss.matches
        );
        let second_miss = manager.perform_search(miss_input).await.expect("repeat no-match search");
        assert!(
            !second_miss
                .matches
                .iter()
                .any(|entry| entry.get("type").and_then(Value::as_str) == Some("match"))
        );
        assert_eq!(
            manager.cache.stats().current_size,
            0,
            "no-hit results must never be cached: a stale negative would hide new matches within the TTL window"
        );

        // Positive side: the same workspace caches the matching search.
        let hit_input =
            GrepSearchInput::with_defaults("needle".to_string(), workspace.path().to_string_lossy().into_owned());
        let hit = manager.perform_search(hit_input).await.expect("matching search");
        assert!(
            hit.matches
                .iter()
                .any(|entry| entry.get("type").and_then(Value::as_str) == Some("match")),
            "a hit search must carry at least one match record"
        );
        assert_eq!(manager.cache.stats().current_size, 1, "results with real matches are cached");
    }

    #[tokio::test]
    async fn code_search_literal_stream_reaps_at_candidate_cap() {
        let workspace = TempDir::new().expect("workspace");
        std::fs::write(workspace.path().join("matches.txt"), "Widget\nWidget\nWidget\n").expect("fixture");

        let outcome = search_literal_bounded("Widget", workspace.path(), &[], 2)
            .await
            .expect("bounded literal search");

        assert_eq!(outcome.candidates.len(), 2);
        assert!(outcome.truncated);
    }

    #[tokio::test]
    async fn code_search_literal_candidate_cap_selects_stable_path_prefix() {
        let workspace = TempDir::new().expect("workspace");
        for name in ["z.txt", "a.txt", "m.txt"] {
            std::fs::write(workspace.path().join(name), "Widget\nWidget\n").expect("fixture");
        }

        let first = search_literal_bounded("Widget", workspace.path(), &[], 2)
            .await
            .expect("first bounded search");
        let second = search_literal_bounded("Widget", workspace.path(), &[], 2)
            .await
            .expect("second bounded search");

        assert_eq!(first.candidates, second.candidates, "the capped prefix must be stable");
        assert!(first.truncated);
        assert!(
            first.candidates.iter().all(|candidate| candidate.path.ends_with("a.txt")),
            "sorted cap prefix should come from a.txt: {first:?}"
        );
    }

    #[tokio::test]
    async fn code_search_literal_reports_truncation_at_the_cap() {
        let workspace = TempDir::new().expect("workspace");
        std::fs::write(workspace.path().join("large.txt"), "Widget\n".repeat(50)).expect("fixture");

        let outcome = search_literal_bounded("Widget", workspace.path(), &[], 20)
            .await
            .expect("byte-bounded literal search");

        assert_eq!(outcome.candidates.len(), 20, "the cap bounds the reported matches");
        assert!(outcome.truncated);
    }

    #[tokio::test]
    async fn code_search_literal_language_prefilters_are_case_insensitive() {
        let workspace = TempDir::new().expect("workspace");
        std::fs::write(workspace.path().join("UPPER.RS"), "Widget\n").expect("Rust fixture");
        std::fs::write(workspace.path().join("DOCKERFILE"), "Widget\n").expect("Dockerfile fixture");

        let rust = search_literal_bounded("Widget", workspace.path(), &[CodeLanguage::Rust], 20)
            .await
            .expect("uppercase Rust extension");
        assert!(rust.candidates.iter().any(|candidate| {
            candidate.path.ends_with("UPPER.RS") && CodeLanguage::from_path(&candidate.path) == Some(CodeLanguage::Rust)
        }));

        let dockerfile = search_literal_bounded("Widget", workspace.path(), &[CodeLanguage::Dockerfile], 20)
            .await
            .expect("uppercase Dockerfile name");
        assert!(dockerfile.candidates.iter().any(|candidate| {
            candidate.path.ends_with("DOCKERFILE")
                && CodeLanguage::from_path(&candidate.path) == Some(CodeLanguage::Dockerfile)
        }));
    }

    #[tokio::test]
    async fn code_search_literal_alternation_matches_each_term() {
        // Reproduces the plan-mode failure in turn_724: a `|`-alternation
        // query used to return 0 because `--fixed-strings` treated the whole
        // string as one literal substring.
        let workspace = TempDir::new().expect("workspace");
        std::fs::write(workspace.path().join("a.rs"), "tokio\n").expect("fixture a");
        std::fs::write(workspace.path().join("b.rs"), "async-std\n").expect("fixture b");
        std::fs::write(workspace.path().join("c.rs"), "runtime\n").expect("fixture c");
        std::fs::write(workspace.path().join("d.rs"), "unrelated\n").expect("fixture d");

        let outcome = search_literal_bounded("tokio|async-std|runtime", workspace.path(), &[], 20)
            .await
            .expect("alternation search");

        let matched_paths: Vec<String> = outcome
            .candidates
            .iter()
            .map(|candidate| {
                candidate
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect();
        assert!(matched_paths.contains(&"a.rs".to_string()), "tokio term should match: {matched_paths:?}");
        assert!(matched_paths.contains(&"b.rs".to_string()), "async-std term should match: {matched_paths:?}");
        assert!(matched_paths.contains(&"c.rs".to_string()), "runtime term should match: {matched_paths:?}");
        assert!(
            !matched_paths.contains(&"d.rs".to_string()),
            "unrelated fixture should not match: {matched_paths:?}"
        );
        assert!(!outcome.truncated);
    }

    #[tokio::test]
    async fn code_search_literal_single_term_still_uses_fixed_strings() {
        // A single-term query with regex metacharacters must stay literal so
        // e.g. `fn main()` is not interpreted as a regex group.
        let workspace = TempDir::new().expect("workspace");
        std::fs::write(workspace.path().join("src.rs"), "fn main() {}\n").expect("fixture");

        let outcome = search_literal_bounded("fn main()", workspace.path(), &[], 20)
            .await
            .expect("single-term literal search");

        assert_eq!(outcome.candidates.len(), 1);
        assert!(outcome.candidates[0].path.ends_with("src.rs"));
    }

    #[test]
    fn split_alternation_handles_edge_cases() {
        assert_eq!(split_alternation(""), Vec::<String>::new());
        assert_eq!(split_alternation("   "), Vec::<String>::new());
        assert_eq!(split_alternation("Widget"), vec!["Widget".to_string()]);
        assert_eq!(split_alternation("  Widget  "), vec!["Widget".to_string()]);
        assert_eq!(
            split_alternation("tokio|async-std|runtime"),
            vec!["tokio".to_string(), "async-std".to_string(), "runtime".to_string()]
        );
        // Empty terms are dropped.
        assert_eq!(split_alternation("|foo|"), vec!["foo".to_string()]);
        assert_eq!(split_alternation("a||b"), vec!["a".to_string(), "b".to_string()]);
        // A single non-empty term after splitting stays single (no alternation).
        assert_eq!(split_alternation("||"), Vec::<String>::new());
    }

    #[test]
    fn finalize_matches_respects_max_bytes() {
        let mut input = GrepSearchInput::with_defaults("pat".into(), ".".into());
        input.max_result_bytes = Some(100);
        input.max_results = Some(5);

        let matches = vec![json!({"text": "12345"}), json!({"text": "6789"})];

        let (kept, truncated, _total) = GrepSearchManager::finalize_matches(matches, &input);
        assert!(!truncated);
        assert_eq!(kept.len(), 2);

        // Test with smaller limit that truncates
        input.max_result_bytes = Some(20);
        let matches = vec![json!({"text": "12345"}), json!({"text": "6789"})];
        let (kept, truncated, _total) = GrepSearchManager::finalize_matches(matches, &input);
        assert!(truncated);
        assert_eq!(kept.len(), 1); // Only first match fits in 20 bytes
    }

    #[test]
    fn finalize_matches_counts_only_match_type_entries() {
        let mut input = GrepSearchInput::with_defaults("pat".into(), ".".into());
        input.max_results = Some(2);

        // Simulate the search backend's JSON output: begin, context, match, context, end
        let matches = vec![
            json!({"type": "begin", "data": {"path": {"text": "Cargo.lock"}}}),
            json!({"type": "context", "data": {"line_number": 538, "lines": {"text": "ctx1"}}}),
            json!({"type": "context", "data": {"line_number": 539, "lines": {"text": "ctx2"}}}),
            json!({"type": "match", "data": {"line_number": 553, "lines": {"text": "match1"}}}),
            json!({"type": "context", "data": {"line_number": 554, "lines": {"text": "ctx3"}}}),
            json!({"type": "context", "data": {"line_number": 555, "lines": {"text": "ctx4"}}}),
            json!({"type": "context", "data": {"line_number": 560, "lines": {"text": "ctx5"}}}),
            json!({"type": "match", "data": {"line_number": 563, "lines": {"text": "match2"}}}),
            json!({"type": "context", "data": {"line_number": 564, "lines": {"text": "ctx6"}}}),
            json!({"type": "end", "data": {"path": {"text": "Cargo.lock"}}}),
        ];

        let (kept, truncated, total) = GrepSearchManager::finalize_matches(matches, &input);
        // Should keep all entries up through the second match's trailing context.
        // match_count reaches 2 at index 7, then trailing context at index 8 -> cut_index = 9.
        assert!(!truncated);
        assert_eq!(kept.len(), 9);
        assert_eq!(kept[3]["type"], "match");
        assert_eq!(kept[7]["type"], "match");
        assert_eq!(total, 2);
    }

    #[test]
    fn finalize_matches_truncates_when_more_match_types_than_limit() {
        let mut input = GrepSearchInput::with_defaults("pat".into(), ".".into());
        input.max_results = Some(1);

        let matches = vec![
            json!({"type": "begin", "data": {"path": {"text": "f.txt"}}}),
            json!({"type": "match", "data": {"line_number": 1, "lines": {"text": "m1"}}}),
            json!({"type": "context", "data": {"line_number": 2, "lines": {"text": "c1"}}}),
            json!({"type": "match", "data": {"line_number": 10, "lines": {"text": "m2"}}}),
            json!({"type": "context", "data": {"line_number": 11, "lines": {"text": "c2"}}}),
        ];

        let (kept, truncated, total) = GrepSearchManager::finalize_matches(matches, &input);
        assert!(truncated);
        // Keeps: begin + match1 + context after match1 = 3 entries
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[1]["type"], "match");
        assert_eq!(kept[2]["type"], "context");
        assert_eq!(total, 2); // 2 match-type entries in the raw input
    }

    #[test]
    fn test_grep_search_input_with_defaults() {
        let input = GrepSearchInput::with_defaults("pattern".to_string(), "/path".to_string());
        assert_eq!(input.pattern, "pattern");
        assert_eq!(input.path, "/path");
        assert_eq!(input.case_sensitive, Some(true));
        assert_eq!(input.include_hidden, Some(false));
        assert_eq!(input.max_results, Some(MAX_SEARCH_RESULTS.get()));
    }
}
