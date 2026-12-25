use hashbrown::HashMap;
use regex::Regex;
use std::sync::LazyLock;

use crate::agent::runloop::unified::config_section_headings::normalize_config_path;

const FIELD_REFERENCE_MARKDOWN: &str = include_str!("../../../../../docs/config/config_field_reference.md");

#[derive(Debug, Clone, Default)]
pub(super) struct FieldDoc {
    pub type_name: String,
    pub default_value: String,
    pub description: String,
    pub options: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) struct FieldDocIndex {
    by_path: HashMap<String, FieldDoc>,
}

impl FieldDocIndex {
    pub(super) fn lookup(&self, path: &str) -> Option<&FieldDoc> {
        let normalized = normalize_config_path(path);
        if let Some(doc) = self.by_path.get(path).or_else(|| self.by_path.get(&normalized)) {
            return Some(doc);
        }

        let mut segments: Vec<&str> = normalized.split('.').collect();
        for index in 0..segments.len() {
            if matches!(segments[index], "*" | "[]") {
                continue;
            }

            let original = segments[index];
            segments[index] = "*";
            let candidate = segments.join(".");
            if let Some(doc) = self.by_path.get(&candidate) {
                return Some(doc);
            }
            segments[index] = original;
        }

        None
    }

    pub(super) fn sorted_paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = self.by_path.keys().map(String::as_str).collect();
        paths.sort_unstable();
        paths
    }
}

static QUOTED_VALUE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\"([^\"]+)\""#).expect("valid regex"));
static LIST_START_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([\w)"`]) ((?:Options|Examples?):)"#).expect("valid regex"));
pub(super) static FIELD_DOCS: LazyLock<FieldDocIndex> = LazyLock::new(parse_field_reference_markdown);

fn parse_field_reference_markdown() -> FieldDocIndex {
    let mut by_path = HashMap::new();

    for raw_line in FIELD_REFERENCE_MARKDOWN.lines() {
        let line = raw_line.trim();
        if !line.starts_with('|') {
            continue;
        }
        if line.contains("| Field | Type | Required | Default | Description |") {
            continue;
        }
        let columns = split_markdown_row(line);
        if columns.len() < 7 || is_separator_row(&columns) {
            continue;
        }

        let field = columns[1].trim().trim_matches('`').to_string();
        if field.is_empty() {
            continue;
        }

        let type_name = columns[2].trim().to_string();
        let default_value = columns[4].trim().trim_matches('`').to_string();
        let description = punctuate_lists(columns[5].trim());

        let options = extract_options(&description);
        by_path.insert(field, FieldDoc { type_name, default_value, description, options });
    }

    FieldDocIndex { by_path }
}

/// The generator joins doc-comment lines with spaces, so a list that had its
/// own line runs on from the sentence before it. End that sentence.
fn punctuate_lists(description: &str) -> String {
    LIST_START_RE.replace_all(description, "$1. $2").into_owned()
}

/// The rule under a table header, whatever padding a formatter gave it.
fn is_separator_row(columns: &[String]) -> bool {
    columns.iter().all(|cell| cell.chars().all(|ch| matches!(ch, '-' | ':')))
}

fn split_markdown_row(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut escaped = false;

    for ch in line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }

        if ch == '\\' {
            escaped = true;
            continue;
        }

        if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
            continue;
        }

        current.push(ch);
    }

    cells.push(current.trim().to_string());
    cells
}

fn extract_options(description: &str) -> Vec<String> {
    let options_source = description
        .split_once("Options:")
        .map(|(_, tail)| tail)
        .or_else(|| description.split_once("options:").map(|(_, tail)| tail));

    let mut values: Vec<String> = Vec::new();

    if let Some(source) = options_source {
        for capture in QUOTED_VALUE_RE.captures_iter(source) {
            if let Some(value) = capture.get(1) {
                values.push(value.as_str().to_string());
            }
        }

        if values.is_empty() {
            values.extend(extract_comma_options(source));
        }
    }

    if values.is_empty()
        && let (Some(start), Some(end)) = (description.find('('), description.find(')'))
        && end > start
    {
        // An aside such as "(optional, for UI display)" is prose, and "e.g."
        // or "etc." marks examples. Only a complete list of values offers a
        // choice; a note may precede it, as in "(inline by default; auto, inline)".
        let inside = &description[start + 1..end];
        let list = inside.rsplit(';').next().unwrap_or(inside);
        let listed = extract_comma_options(list);
        let examples = list.contains("e.g.") || list.contains("etc.");
        if !examples && listed.len() > 1 && listed.len() == list.split(',').count() {
            values.extend(listed);
        }
    }

    values.sort();
    values.dedup();
    values
}

fn extract_comma_options(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .map(|entry| entry.trim_matches('\"').trim_matches('\''))
        .filter(|entry| !entry.is_empty())
        .filter(|entry| {
            entry
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/'))
        })
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{FIELD_DOCS, extract_options, punctuate_lists};

    #[test]
    fn the_reference_table_yields_only_real_fields() {
        let stray: Vec<_> = FIELD_DOCS
            .sorted_paths()
            .into_iter()
            .filter(|path| !path.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_'))
            .collect();
        assert_eq!(stray, Vec::<&str>::new());
        assert!(FIELD_DOCS.lookup("agent.provider").is_some());
    }

    #[test]
    fn prose_in_parentheses_is_not_a_list_of_options() {
        for prose in [
            "Where to get a key (optional, for UI display)",
            "Custom directory (optional)",
            "Provider key (e.g., \"mycorp\")",
            "Shell to run (e.g. \"zsh\", \"bash\")",
            "Events (created, added, etc.)",
        ] {
            assert_eq!(extract_options(prose), Vec::<String>::new(), "{prose}");
        }
        assert_eq!(extract_options("Output style (plain, ansi)"), ["ansi", "plain"]);
        assert_eq!(
            extract_options("Surface (inline by default; auto, alternate, inline)"),
            ["alternate", "auto", "inline"]
        );
    }

    #[test]
    fn lists_start_their_own_sentence() {
        assert_eq!(punctuate_lists("Method for agents Options: \"a\""), "Method for agents. Options: \"a\"");
        assert_eq!(punctuate_lists("Name (optional) Examples: \"A\""), "Name (optional). Examples: \"A\"");
        assert_eq!(punctuate_lists("Output style. Options: a"), "Output style. Options: a");
    }

    #[test]
    fn computer_use_enabled_doc_names_every_supported_provider() {
        // The settings note is generated from the `computer_use.enabled` doc
        // comment in crates/codegen/vtcode-config/src/computer_use.rs; update
        // that source and regenerate with scripts/generate_config_field_reference.py.
        // Admission is by native route, so the note must name every provider
        // with a declared route. Adding a route fails here until the
        // regenerated note names it.
        let routes = vtcode_computer_use::gate::NATIVE_ROUTES;
        assert!(!routes.is_empty(), "a supported-list note needs at least one route");
        let doc = FIELD_DOCS
            .lookup("computer_use.enabled")
            .expect("computer_use.enabled doc")
            .description
            .clone();
        let lowered = doc.to_lowercase();
        for (provider, _protocol) in routes {
            let provider = provider.to_string().to_lowercase();
            assert!(lowered.contains(&provider), "settings note must name provider {provider}: {doc}");
        }
    }
}
