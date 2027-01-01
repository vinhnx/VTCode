//! Ranked path search behind the CLI `@` file palette and the desktop app's file
//! mentions and Files tab, so one query ranks the same way everywhere.

use std::cmp::Reverse;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// Added to any match that sits directly in the workspace root.
const ROOT_LEVEL_BONUS: usize = 1_000;
const EXACT_PATH_BONUS: usize = 10_000;
const NAME_CONTAINS_BONUS: usize = 500;

/// Bonuses on top of a fuzzy match.
const EXACT_NAME_BONUS: usize = 5_000;
const NAME_PREFIX_BONUS: usize = 2_000;

/// Scores for a path that contains the query but has no fuzzy match.
const SUBSTRING_PATH_PREFIX: usize = 1_000;
const SUBSTRING_EXACT_NAME: usize = 2_000;
const SUBSTRING_NAME_PREFIX: usize = 200;
const SUBSTRING_SEGMENT: usize = 50;
const SUBSTRING_OCCURRENCE: usize = 10;
const SUBSTRING_DEPTH_PENALTY: usize = 5;

/// Scores workspace-relative, `/`-separated paths against one query, ignoring
/// case. Build it once per query: it owns the matcher and its scratch buffer.
struct PathScorer {
    query: String,
    pattern: Pattern,
    matcher: Matcher,
    buffer: Vec<char>,
}

impl PathScorer {
    /// `None` for a blank query, which ranks nothing.
    fn new(query: &str) -> Option<Self> {
        let query = query.trim().to_lowercase();
        (!query.is_empty()).then(|| Self {
            pattern: Pattern::parse(&query, CaseMatching::Ignore, Normalization::Smart),
            query,
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
            buffer: Vec::new(),
        })
    }

    /// Score of a lowercase `path`, or `None` when it does not match.
    fn score(&mut self, path: &str) -> Option<usize> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let fuzzy = self
            .pattern
            .score(Utf32Str::new(path, &mut self.buffer), &mut self.matcher)
            .map(|score| score as usize + self.fuzzy_bonus(path, name));
        let score = fuzzy.or_else(|| path.contains(&self.query).then(|| self.substring_score(path, name)))?;
        Some(if path.contains('/') {
            score
        } else {
            score + ROOT_LEVEL_BONUS
        })
    }

    fn fuzzy_bonus(&self, path: &str, name: &str) -> usize {
        let query = self.query.as_str();
        let contains = if name.contains(query) { NAME_CONTAINS_BONUS } else { 0 };
        contains
            + if path == query {
                EXACT_PATH_BONUS
            } else if name == query {
                EXACT_NAME_BONUS
            } else if name.starts_with(query) {
                NAME_PREFIX_BONUS
            } else {
                0
            }
    }

    fn substring_score(&self, path: &str, name: &str) -> usize {
        let query = self.query.as_str();
        if path == query {
            return EXACT_PATH_BONUS;
        }
        let mut score = 0;
        if path.starts_with(query) {
            score += SUBSTRING_PATH_PREFIX;
        }
        if name == query {
            score += SUBSTRING_EXACT_NAME;
        } else if name.contains(query) {
            score += NAME_CONTAINS_BONUS;
        }
        if name.starts_with(query) {
            score += SUBSTRING_NAME_PREFIX;
        }
        score += path.split('/').filter(|segment| segment.contains(query)).count() * SUBSTRING_SEGMENT;
        score = score.saturating_sub(path.matches('/').count() * SUBSTRING_DEPTH_PENALTY);
        score + path.matches(query).count() * SUBSTRING_OCCURRENCE
    }
}

/// Items whose path matches `query`: directories first, then best score, then
/// path. `describe` gives an item's workspace-relative path and whether it is a
/// directory. A blank query matches nothing; callers own their unfiltered view.
pub fn rank_paths<T>(
    items: impl IntoIterator<Item = T>,
    query: &str,
    describe: impl for<'a> Fn(&'a T) -> (&'a str, bool),
) -> Vec<T> {
    let Some(mut scorer) = PathScorer::new(query) else {
        return Vec::new();
    };
    let mut ranked: Vec<_> = items
        .into_iter()
        .filter_map(|item| {
            let (path, is_dir) = describe(&item);
            let path = path.to_lowercase();
            let score = scorer.score(&path)?;
            Some(((Reverse(is_dir), Reverse(score), path), item))
        })
        .collect();
    // Stable, so paths that differ only in case keep the caller's order.
    ranked.sort_by(|(a, _), (b, _)| a.cmp(b));
    ranked.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranked<'a>(paths: &[&'a str], query: &str) -> Vec<&'a str> {
        rank_paths(paths.iter().copied(), query, |path| (path.trim_end_matches('/'), path.ends_with('/')))
    }

    #[test]
    fn exact_names_lead_and_misses_drop() {
        let paths = [
            "src/domain/main_handler.rs",
            "src/utils/helpers.rs",
            "tests/main_test.rs",
            "src/main.rs",
            "main.rs",
        ];
        let hits = ranked(&paths, "main.rs");
        assert_eq!(hits[..2], ["main.rs", "src/main.rs"]);
        assert!(!hits.contains(&"src/utils/helpers.rs"));
        assert_eq!(ranked(&paths, "main").len(), 4);
    }

    #[test]
    fn matching_ignores_case_on_both_sides() {
        assert_eq!(ranked(&["docs/readme-old.txt", "README.md"], "readme.MD"), ["README.md"]);
    }

    #[test]
    fn directories_lead_better_scoring_files() {
        assert_eq!(ranked(&["docs.md", "a/b/docs/"], "docs"), ["a/b/docs/", "docs.md"]);
    }

    #[test]
    fn fuzzy_needs_the_letters_in_order() {
        assert_eq!(ranked(&["src/main.rs"], "smr"), ["src/main.rs"]);
        assert!(ranked(&["src/main.rs"], "msr").is_empty());
    }

    #[test]
    fn blank_queries_match_nothing() {
        assert!(ranked(&["a.rs"], "").is_empty());
        assert!(ranked(&["a.rs"], "  ").is_empty());
    }
}
