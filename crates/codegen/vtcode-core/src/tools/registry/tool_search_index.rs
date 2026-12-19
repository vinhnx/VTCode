//! Client-side tool search engine.
//!
//! This module is intentionally isolated from the session catalog and registry
//! plumbing in `tool_catalog_facade`. It owns exactly one concern: ranking
//! tool definitions against a query string.
//!
//! The [`ToolSearchEngine`] trait is the strict interface guardrail. Callers
//! (the session catalog, executors) depend on the trait, never on the concrete
//! scoring implementation, so the current BM25 lexical engine
//! ([`ToolEmbeddingIndex`]) can be replaced by an embedding-based engine in a
//! future generation without touching any consumer.

use std::collections::HashMap;

use crate::llm::provider::ToolDefinition;

/// Strict interface for a client-side tool search engine.
///
/// This is the boundary between "how tools are ranked" and "how ranked tools
/// are consumed". Any future engine (embedding vectors, hybrid, provider API)
/// only needs to implement this trait to be swapped in.
pub trait ToolSearchEngine {
    /// Rank tools against `query`, returning at most `max_results` hits ordered
    /// by descending relevance. An empty or unmatched query yields an empty
    /// result set.
    fn search(&self, query: &str, max_results: usize) -> Vec<ToolSearchResult>;

    /// The catalog epoch this engine was built for. Consumers use it to decide
    /// whether a cached engine is still valid.
    fn epoch(&self) -> u64;
}

/// A single tool search result with a relevance score.
#[derive(Debug, Clone)]
pub struct ToolSearchResult {
    pub name: String,
    pub description: String,
    pub score: f64,
    /// Position in the slice passed to [`ToolEmbeddingIndex::build`].
    /// Lets callers route a match back to their own parallel array even
    /// when two tools share a name (a builtin and an MCP tool); name-keyed
    /// routing would misassign duplicates.
    pub index: usize,
}

/// BM25-style term-frequency tool search engine.
///
/// A pre-computed index for client-side tool search. Instead of sending all
/// tool definitions to the provider for server-side search, this index ranks
/// tools by lexical relevance locally.
///
/// The current implementation uses BM25 term-frequency scoring as a baseline.
/// A future enhancement could replace this with a proper embedding model
/// (e.g. a lightweight local model or the provider's embedding API) behind the
/// same [`ToolSearchEngine`] interface.
#[derive(Debug, Clone)]
pub struct ToolEmbeddingIndex {
    /// One entry per indexed tool with pre-computed term frequencies.
    entries: Vec<ToolIndexEntry>,
    /// Global document frequency: how many entries contain each term.
    doc_freq: HashMap<String, u32>,
    /// Average document length (term count) across all entries, precomputed at
    /// build time so `search` never rescans the corpus per query.
    avg_dl: f64,
    /// Epoch at which this index was built. Invalidated on catalog refresh.
    epoch: u64,
}

#[derive(Debug, Clone)]
struct ToolIndexEntry {
    /// Position in the build input slice (see [`ToolSearchResult::index`]).
    index: usize,
    name: String,
    lowercase_name: String,
    description: String,
    /// Pre-computed term frequencies for the lowercased terms extracted from
    /// name + description. Replaces a per-query linear scan of a `Vec<String>`
    /// with an O(1) lookup.
    term_freq: HashMap<String, u32>,
    /// Total term count (document length) for BM25 length normalization.
    term_count: usize,
}

struct ScoredToolEntry<'a> {
    entry: &'a ToolIndexEntry,
    score: f64,
}

/// BM25 term-frequency saturation parameter.
const BM25_K1: f64 = 1.5;
/// BM25 length-normalization parameter.
const BM25_B: f64 = 0.75;
/// Multiplier applied when a query term also appears in the tool name.
const NAME_MATCH_BOOST: f64 = 2.0;

/// Extract, lowercase, and trim query/document tokens using a single shared
/// rule so the index and query are tokenized identically (DRY).
///
/// Splits on every non-alphanumeric boundary, not just whitespace: tool
/// names are snake_case (`read_mail`), and a natural-language query term
/// (`mail`) must match the name segment, not only the whole underscored
/// token. Punctuation-clinging words (`"file,"`) tokenize like bare words.
fn tokenize(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric()).filter_map(|raw| {
        let normalized = raw.to_lowercase();
        // Byte length, as before segmentation: a single multibyte character
        // (e.g. one CJK ideograph) is a meaningful term, unlike "a"/"i".
        (normalized.len() > 1).then_some(normalized)
    })
}

/// Upper bound on parameter-derived index text per tool, so one huge schema
/// cannot bloat the index or skew BM25 length normalization.
const MAX_PARAMETER_INDEX_CHARS: usize = 1024;
/// Schema nesting depth walked for parameter terms (`properties` inside
/// `items`/`allOf` etc.). Deeper nesting is schema boilerplate, not signal.
const MAX_PARAMETER_DEPTH: usize = 4;

/// Collect searchable terms from a JSON Schema: every `properties` key plus
/// every `description`/`title` string, space-joined and char-capped. Pure
/// and allocation-bounded; non-object/array roots yield an empty string.
fn parameter_search_text(schema: &serde_json::Value) -> String {
    fn push_term(text: &mut String, term: &str) {
        if text.len() >= MAX_PARAMETER_INDEX_CHARS {
            return;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        let room = MAX_PARAMETER_INDEX_CHARS - text.len();
        text.extend(term.chars().take(room));
    }

    let mut text = String::new();
    let mut stack: Vec<(&serde_json::Value, usize)> = vec![(schema, 0)];
    while let Some((value, depth)) = stack.pop() {
        if text.len() >= MAX_PARAMETER_INDEX_CHARS || depth > MAX_PARAMETER_DEPTH {
            continue;
        }
        match value {
            serde_json::Value::Object(map) => {
                for (key, val) in map {
                    if key == "properties"
                        && let serde_json::Value::Object(props) = val
                    {
                        for prop in props.keys() {
                            push_term(&mut text, prop);
                        }
                    }
                    if matches!(key.as_str(), "description" | "title")
                        && let serde_json::Value::String(s) = val
                    {
                        push_term(&mut text, s);
                    }
                    stack.push((val, depth + 1));
                }
            }
            serde_json::Value::Array(items) => {
                stack.extend(items.iter().map(|item| (item, depth + 1)));
            }
            _ => {}
        }
    }
    text
}

impl ToolEmbeddingIndex {
    /// Build an index from a set of tool definitions.
    #[must_use]
    pub fn build(tools: &[ToolDefinition], epoch: u64) -> Self {
        let entries: Vec<ToolIndexEntry> = tools
            .iter()
            .enumerate()
            .filter_map(|(index, tool)| {
                let func = tool.function.as_ref()?;
                let name = func.name.clone();
                let description = func.description.clone();
                // Fold the tool's namespace name/description and its parameter
                // names/descriptions into the indexed terms (but not the
                // returned `description`) so a query for a server name — or
                // for an argument only the schema mentions, e.g. "recipient
                // email" for a `to_email` parameter — ranks the tool higher.
                // MiniMax Code (arXiv:2612.13801, Sec. 3.2) likewise ranks
                // BM25 over names, descriptions, and parameters together.
                let param_text = parameter_search_text(&func.parameters);
                let combined = match tool.namespace.as_ref() {
                    Some(namespace) => {
                        format!("{name} {description} {param_text} {} {}", namespace.name, namespace.description)
                    }
                    None => format!("{name} {description} {param_text}"),
                };
                let mut term_freq: HashMap<String, u32> = HashMap::new();
                let mut term_count = 0usize;
                for term in tokenize(&combined) {
                    *term_freq.entry(term).or_insert(0) += 1;
                    term_count += 1;
                }
                let lowercase_name = name.to_lowercase();
                Some(ToolIndexEntry {
                    index,
                    name,
                    lowercase_name,
                    description,
                    term_freq,
                    term_count,
                })
            })
            .collect();

        // Compute document frequency (unique terms per entry) and the average
        // document length once, so per-query scoring stays allocation-free.
        let mut doc_freq: HashMap<String, u32> = HashMap::new();
        let mut total_dl = 0usize;
        for entry in &entries {
            total_dl += entry.term_count;
            for term in entry.term_freq.keys() {
                *doc_freq.entry(term.clone()).or_insert(0) += 1;
            }
        }
        let avg_dl = if entries.is_empty() {
            0.0
        } else {
            total_dl as f64 / entries.len() as f64
        };

        Self { entries, doc_freq, avg_dl, epoch }
    }
}

impl ToolSearchEngine for ToolEmbeddingIndex {
    /// Search the index with a query string. Returns tools ranked by relevance.
    ///
    /// Uses BM25-inspired scoring:
    /// - Term frequency: how often the query term appears in the tool's text
    /// - Inverse document frequency: rare terms score higher
    /// - Field boost: name matches score higher than description matches
    fn search(&self, query: &str, max_results: usize) -> Vec<ToolSearchResult> {
        if max_results == 0 {
            return Vec::new();
        }
        let query_terms: Vec<String> = tokenize(query).collect();

        if query_terms.is_empty() || self.entries.is_empty() {
            return Vec::new();
        }

        let n = self.entries.len() as f64;
        let avg_dl = self.avg_dl;

        let mut results: Vec<ScoredToolEntry<'_>> = self
            .entries
            .iter()
            .map(|entry| {
                let mut score = 0.0;
                let dl = entry.term_count as f64;

                for query_term in &query_terms {
                    // Precomputed term frequency lookup (was an O(terms) scan)
                    let tf = entry.term_freq.get(query_term).copied().unwrap_or(0) as f64;

                    // Look up document frequency by term string, not positional index
                    let df = self.doc_freq.get(query_term).copied().unwrap_or(0) as f64;

                    if df == 0.0 {
                        continue;
                    }

                    // IDF component
                    let idf = ((n - df + 0.5) / (df + 0.5)).max(0.01);

                    // TF-IDF with BM25 length normalization
                    let tf_component = (tf * (BM25_K1 + 1.0)) / (tf + BM25_K1 * (1.0 - BM25_B + BM25_B * dl / avg_dl));

                    // Boost for name matches (name is more important than description)
                    let name_match_boost = if entry.lowercase_name.contains(query_term) {
                        NAME_MATCH_BOOST
                    } else {
                        1.0
                    };

                    score += idf * tf_component * name_match_boost;
                }

                ScoredToolEntry { entry, score }
            })
            .filter(|r| r.score > 0.0)
            .collect();

        results.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        results.truncate(max_results);
        results
            .into_iter()
            .map(|result| ToolSearchResult {
                name: result.entry.name.clone(),
                description: result.entry.description.clone(),
                score: result.score,
                index: result.entry.index,
            })
            .collect()
    }

    fn epoch(&self) -> u64 {
        self.epoch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_with_desc(name: &str, desc: &str) -> ToolDefinition {
        ToolDefinition::function(name.to_string(), desc.to_string(), serde_json::json!({}))
    }

    #[test]
    fn embedding_index_search_returns_ranked_results() {
        let tools = vec![
            tool_with_desc("read_file", "Read the contents of a file from disk"),
            tool_with_desc("write_file", "Write content to a file on disk"),
            tool_with_desc("search_code", "Search for code patterns using regex or structural search"),
            tool_with_desc("run_command", "Execute a shell command and return its output"),
        ];

        let index = ToolEmbeddingIndex::build(&tools, 0);

        // Search for "file read" — should rank read_file highest
        let results = index.search("file read", 3);
        assert!(!results.is_empty());
        assert_eq!(results[0].name, "read_file");

        // Search for "shell execute" — should rank run_command highest
        let results = index.search("shell execute", 3);
        assert!(!results.is_empty());
        assert_eq!(results[0].name, "run_command");

        // Search for "regex pattern" — should rank search_code highest
        let results = index.search("regex pattern", 3);
        assert!(!results.is_empty());
        assert_eq!(results[0].name, "search_code");
    }

    #[test]
    fn embedding_index_empty_query_returns_empty() {
        let tools = vec![tool_with_desc("read_file", "Read a file")];
        let index = ToolEmbeddingIndex::build(&tools, 0);
        let results = index.search("", 5);
        assert!(results.is_empty());
    }

    #[test]
    fn embedding_index_respects_max_results() {
        let tools = vec![
            tool_with_desc("tool_a", "tool a description"),
            tool_with_desc("tool_b", "tool b description"),
            tool_with_desc("tool_c", "tool c description"),
        ];
        let index = ToolEmbeddingIndex::build(&tools, 0);
        let results = index.search("tool", 2);
        assert!(results.len() <= 2);
    }

    #[test]
    fn search_preserves_exact_scores_case_tie_order_and_limits() {
        let index = ToolEmbeddingIndex::build(
            &[
                tool_with_desc("APPLE", "fruit"),
                tool_with_desc("orchard", "apple"),
                tool_with_desc("grove", "apple"),
                tool_with_desc("weather", "clouds"),
            ],
            0,
        );
        // Four equal-length documents; apple appears in three. Every matching
        // document has TF=1 and BM25 normalization=1; only APPLE gets the name boost.
        let idf = 1.5_f64 / 3.5;
        for limit in [0, 1, 2, 3, 10] {
            let results = index.search("APPLE", limit);
            let expected = ["APPLE", "orchard", "grove"];
            let names: Vec<_> = results.iter().map(|result| result.name.as_str()).collect();
            assert_eq!(names, expected[..limit.min(3)]);
            for (position, result) in results.iter().enumerate() {
                let expected_score = if position == 0 { idf * 2.0 } else { idf };
                assert_eq!(result.score.to_bits(), expected_score.to_bits());
                assert_eq!(result.description, if position == 0 { "fruit" } else { "apple" });
            }
        }
        let repeated = index.search("apple apple", 3);
        assert_eq!(
            repeated.iter().map(|result| result.score.to_bits()).collect::<Vec<_>>(),
            [idf * 4.0, idf * 2.0, idf * 2.0].map(f64::to_bits)
        );
        assert!(index.search("missing", 5).is_empty());
    }

    #[test]
    fn search_preserves_unicode_name_boost_and_namespace_descriptions() {
        let mut namespaced = tool_with_desc("orchard", "fruit");
        namespaced.namespace = Some(crate::llm::provider::ToolNamespace {
            name: "ÄPFEL".into(),
            description: "Apfelernte".into(),
        });
        let index = ToolEmbeddingIndex::build(&[namespaced, tool_with_desc("ÄPFEL", "Obst")], 0);
        let results = index.search("äpfel", 5);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].name, "ÄPFEL");
        assert_eq!(results[0].description, "Obst");
        assert_eq!(results[1].name, "orchard");
        assert_eq!(results[1].description, "fruit");
        assert!(results[0].score > results[1].score);
    }

    #[test]
    fn snake_case_name_segments_match_natural_language_terms() {
        // tool names are snake_case, queries are natural language: "mail"
        // must match the `read_mail` name segment even when the (possibly
        // capped) description never contains the word.
        let index = ToolEmbeddingIndex::build(
            &[
                tool_with_desc("read_mail", "Fetch messages from the server"),
                tool_with_desc("send_message", "Deliver a note to a person"),
            ],
            0,
        );
        let results = index.search("mail", 5);
        assert_eq!(results.len(), 1, "{results:?}");
        assert_eq!(results[0].name, "read_mail");
        // Punctuation-clinging query terms tokenize like bare words.
        assert_eq!(index.search("mail,", 5)[0].name, "read_mail");
        // Single-byte terms stay dropped; a single multibyte character
        // (é = 2 bytes) is a real term and matches a name segment.
        assert!(index.search("a", 5).is_empty(), "single-char query tokenizes to nothing");
        let accented = ToolEmbeddingIndex::build(&[tool_with_desc("é_menu", "Boissons")], 0);
        assert_eq!(accented.search("é", 5)[0].name, "é_menu");
    }

    #[test]
    fn parameter_names_and_descriptions_are_indexed() {
        // The query terms live only in the schema (parameter name and its
        // description), never in the tool name/description: indexing must
        // still surface the tool, and the returned description stays the
        // tool's own text (parameter terms are index-only).
        let send = ToolDefinition::function(
            "send_message".to_string(),
            "Deliver a note to a person".to_string(),
            serde_json::json!({
                "type": "object",
                "properties": {
                    "to_email": {
                        "type": "string",
                        "description": "recipient email address"
                    }
                }
            }),
        );
        let index = ToolEmbeddingIndex::build(&[send, tool_with_desc("fetch_weather", "Forecast for a city")], 0);

        let by_description = index.search("recipient email", 5);
        assert_eq!(by_description.len(), 1, "{by_description:?}");
        assert_eq!(by_description[0].name, "send_message");
        assert_eq!(by_description[0].description, "Deliver a note to a person");

        let by_param_name = index.search("to_email", 5);
        assert_eq!(by_param_name.len(), 1, "{by_param_name:?}");
        assert_eq!(by_param_name[0].name, "send_message");

        // Empty/absent schemas contribute nothing and cannot panic.
        let bare = ToolEmbeddingIndex::build(&[tool_with_desc("bare_tool", "Does things")], 0);
        assert!(bare.search("recipient", 5).is_empty());
        assert_eq!(parameter_search_text(&serde_json::json!("not a schema")), "");
        assert_eq!(parameter_search_text(&serde_json::json!({})), "");
    }

    #[test]
    fn embedding_index_epoch_is_preserved() {
        let tools = vec![tool_with_desc("read_file", "Read a file")];
        let index = ToolEmbeddingIndex::build(&tools, 42);
        assert_eq!(index.epoch(), 42);
    }
}
