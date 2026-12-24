//! Fuzzy text search shared by core and UI surfaces.
//!
//! Canonical home for the nucleo-matcher-backed query primitives. Both
//! `vtcode-core` (slash-command suggestions, tool routing) and `vtcode-ui`
//! (modal lists, palettes) delegate here so the matcher behavior cannot drift.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// Normalizes a user-provided query by trimming whitespace, collapsing internal
/// spaces, and converting everything to lowercase.
///
/// ```
/// # use vtcode_commons::search::normalize_query;
/// assert_eq!(normalize_query("  Foo   Bar  "), "foo bar");
/// assert!(normalize_query("   ").is_empty());
/// ```
#[must_use]
pub fn normalize_query(query: &str) -> String {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut normalized = String::with_capacity(trimmed.len());
    let mut last_was_space = false;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            if !last_was_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            last_was_space = true;
        } else {
            normalized.extend(ch.to_lowercase());
            last_was_space = false;
        }
    }

    normalized.trim_end().to_owned()
}

/// A reusable fuzzy query that parses the search pattern and allocates its
/// `Matcher` and scratch buffer exactly once, then scores many candidates.
///
/// The one-shot helpers [`fuzzy_score`] and [`fuzzy_match`] rebuild all of
/// this state on every call. When scoring a collection (command palettes,
/// history pickers, file lists) prefer building a single `FuzzyQuery` before
/// the loop and reusing it per candidate to avoid the per-item pattern parse
/// and matcher allocation.
pub struct FuzzyQuery {
    pattern: Pattern,
    matcher: Matcher,
    buffer: Vec<char>,
    empty: bool,
}

impl FuzzyQuery {
    /// Compile a query once for repeated scoring.
    #[must_use]
    pub fn new(query: &str) -> Self {
        Self {
            pattern: Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart),
            matcher: Matcher::new(Config::DEFAULT),
            buffer: Vec::new(),
            empty: query.is_empty(),
        }
    }

    /// Score a candidate against the compiled query.
    ///
    /// Returns `Some(0)` for an empty query (matches everything), `Some(score)`
    /// on a fuzzy match, and `None` when the candidate does not match.
    pub fn score(&mut self, candidate: &str) -> Option<u32> {
        if self.empty {
            return Some(0);
        }
        let utf32_candidate = Utf32Str::new(candidate, &mut self.buffer);
        self.pattern.score(utf32_candidate, &mut self.matcher)
    }

    /// Returns true when the candidate fuzzy-matches the compiled query.
    pub fn matches(&mut self, candidate: &str) -> bool {
        if self.empty {
            return true;
        }
        self.score(candidate).is_some()
    }
}

/// Returns true when every term in the query appears as a fuzzy match
/// within the candidate text using nucleo-matcher.
pub fn fuzzy_match(query: &str, candidate: &str) -> bool {
    FuzzyQuery::new(query).matches(candidate)
}

/// Returns true when the characters from `needle` can be found in order within
/// `haystack`.
///
/// Kept for source compatibility with the published crate. New code should use
/// [`fuzzy_match`] or [`FuzzyQuery`], which share the canonical nucleo-matcher
/// behavior used by every other fuzzy-search surface.
#[deprecated(note = "use vtcode_commons::search::fuzzy_match or FuzzyQuery")]
pub fn fuzzy_subsequence(needle: &str, haystack: &str) -> bool {
    if needle.is_empty() {
        return true;
    }

    let mut needle_chars = needle.chars();
    let mut current = match needle_chars.next() {
        Some(value) => value,
        None => return true,
    };

    for ch in haystack.chars() {
        if ch == current {
            match needle_chars.next() {
                Some(next) => current = next,
                None => return true,
            }
        }
    }

    false
}

/// Returns a score for the fuzzy match between query and candidate using nucleo-matcher.
/// Returns None if no match is found, Some(score) if a match exists.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<u32> {
    FuzzyQuery::new(query).score(candidate)
}

/// Byte position of an already-normalized needle in `haystack` under ASCII
/// case folding, without allocating lowercased copies. This returns the
/// same position `haystack.to_ascii_lowercase().find(needle)` would: both
/// folds are length-preserving and compare non-ASCII bytes exactly.
fn find_normalized_query(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Order slash commands for a typed query: name prefixes alphabetically, or
/// else fuzzy matches with names ahead of descriptions. `text` returns each
/// command's name and description. The CLI palette and the desktop composer
/// share this, so a query suggests the same command in both.
pub fn rank_commands<'a, T>(commands: &'a [T], query: &str, text: impl Fn(&'a T) -> (&'a str, &'a str)) -> Vec<&'a T> {
    struct ScoredCommand<'a, T> {
        command: &'a T,
        name: &'a str,
        name_match: bool,
        name_prefix: bool,
        name_pos: usize,
        description_pos: usize,
        name_score: u32,
        description_score: u32,
    }

    let normalized_query = normalize_query(query);
    if normalized_query.is_empty() {
        return commands.iter().collect();
    }

    let mut prefix_matches: Vec<&T> = commands
        .iter()
        .filter(|info| text(info).0.starts_with(normalized_query.as_str()))
        .collect();
    if !prefix_matches.is_empty() {
        prefix_matches.sort_by(|a, b| text(a).0.cmp(text(b).0));
        return prefix_matches;
    }

    let mut query = FuzzyQuery::new(&normalized_query);
    let mut scored: Vec<ScoredCommand<'_, T>> = commands
        .iter()
        .filter_map(|info| {
            let (name, description) = text(info);
            let name_score = query.score(name);
            let description_score = query.score(description);
            if name_score.is_none() && description_score.is_none() {
                return None;
            }

            let name_pos = find_normalized_query(name, &normalized_query);

            Some(ScoredCommand {
                command: info,
                name,
                name_match: name_score.is_some(),
                name_prefix: name_pos == Some(0),
                name_pos: name_pos.unwrap_or(usize::MAX),
                description_pos: find_normalized_query(description, &normalized_query).unwrap_or(usize::MAX),
                name_score: name_score.unwrap_or(0),
                description_score: description_score.unwrap_or(0),
            })
        })
        .collect();

    scored.sort_by(|left, right| {
        (
            !left.name_match,
            !left.name_prefix,
            left.name_pos == usize::MAX,
            std::cmp::Reverse(left.name_score),
            left.name_pos,
            left.description_pos == usize::MAX,
            std::cmp::Reverse(left.description_score),
            left.description_pos,
            left.name.len(),
            left.name,
        )
            .cmp(&(
                !right.name_match,
                !right.name_prefix,
                right.name_pos == usize::MAX,
                std::cmp::Reverse(right.name_score),
                right.name_pos,
                right.description_pos == usize::MAX,
                std::cmp::Reverse(right.description_score),
                right.description_pos,
                right.name.len(),
                right.name,
            ))
    });

    scored.into_iter().map(|scored| scored.command).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_rank_by_name_before_description() {
        let commands = [
            ("review", "Review the working tree"),
            ("model", "Choose a model"),
            ("mode", "Switch the primary agent"),
            ("effort", "Set reasoning for the model"),
        ];
        let rank = |query: &str| {
            rank_commands(&commands, query, |command| (command.0, command.1))
                .into_iter()
                .map(|command| command.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(rank("  "), ["review", "model", "mode", "effort"], "no query keeps the catalog order");
        assert_eq!(rank("MOD"), ["mode", "model"], "prefix matches hide description matches");
        assert_eq!(rank("odel"), ["model", "effort"], "a name match precedes a description match");
        assert!(rank("zzz").is_empty());
    }

    #[test]
    fn normalize_query_trims_and_lowercases() {
        let normalized = normalize_query("   Foo   Bar   BAZ  ");
        assert_eq!(normalized, "foo bar baz");
    }

    #[test]
    fn normalize_query_handles_whitespace_only() {
        assert!(normalize_query("   ").is_empty());
    }

    #[test]
    #[allow(
        deprecated,
        reason = "This test pins the behavior of the deprecated compatibility shim itself."
    )]
    fn fuzzy_subsequence_requires_in_order_match() {
        assert!(fuzzy_subsequence("abc", "a_b_c"));
        assert!(!fuzzy_subsequence("abc", "acb"));
    }

    #[test]
    fn fuzzy_match_supports_multiple_terms() {
        assert!(fuzzy_match("run cmd", "run command"));
        assert!(!fuzzy_match("missing", "run command"));
    }

    #[test]
    fn fuzzy_match_with_nucleo_basic() {
        assert!(fuzzy_match("smr", "src/main.rs"));
        assert!(fuzzy_match("src main", "src/main.rs"));
        assert!(fuzzy_match("main", "src/main.rs"));
        assert!(!fuzzy_match("xyz", "src/main.rs"));
    }

    #[test]
    fn fuzzy_score_returns_some_for_matches() {
        assert!(fuzzy_score("smr", "src/main.rs").is_some());
        assert!(fuzzy_score("main", "src/main.rs").is_some());
    }

    #[test]
    fn fuzzy_score_returns_none_for_non_matches() {
        assert!(fuzzy_score("xyz", "src/main.rs").is_none());
    }

    #[test]
    fn fuzzy_query_reuse_matches_one_shot() {
        let candidates = ["src/main.rs", "src/lib.rs", "docs/readme.md", "xyz"];
        let mut query = FuzzyQuery::new("main");
        for candidate in candidates {
            assert_eq!(query.score(candidate), fuzzy_score("main", candidate));
        }
    }

    #[test]
    fn fuzzy_query_empty_matches_everything() {
        let mut query = FuzzyQuery::new("");
        assert_eq!(query.score("anything"), Some(0));
        assert!(query.matches("anything"));
    }
}
