use std::str::FromStr;

use anyhow::{Result, bail};
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod inline_metadata;
pub use inline_metadata::split_task_description_metadata;

mod persistence;
pub(crate) use persistence::{
    TrackerArtifact, persist_tracker_artifacts, read_tracker_artifact, write_tracker_artifact,
};

mod schema;
pub(crate) use schema::{
    TASK_ITEMS_DESCRIPTION, task_files_property_schema, task_items_array_schema, task_status_property_schema,
    task_verify_property_schema, tracker_schema_allof,
};
#[cfg(test)]
pub(crate) use schema::{TASK_STATUS_VALUES, task_status_schema};

mod summary;
pub(crate) use summary::CreateOutcome;
pub(crate) use summary::TaskCounts;
pub(crate) use summary::status_change_message;

mod tree_view;
pub use tree_view::compact_task_tree_view_from_items;
pub(crate) use tree_view::{TaskTreeNode, compact_task_tree_view};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TaskStepMetadata {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) verify: Vec<String>,
    /// Workspace-scope evidence, kept separate from functional verification.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) scope_review: Vec<String>,
}

impl TaskStepMetadata {
    /// Whether the step carries no files, outcome, verification, or scope review.
    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty() && self.outcome.is_none() && self.verify.is_empty() && self.scope_review.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum TaskItemInput {
    Text(String),
    Structured(TaskItemInputObject),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TaskItemInputObject {
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_string_list")]
    pub(crate) files: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) outcome: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_string_list")]
    pub(crate) verify: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string_list")]
    pub(crate) scope_review: Option<Vec<String>>,
}

pub(crate) struct TaskMetadataRef<'a> {
    pub description: &'a str,
    pub metadata: &'a TaskStepMetadata,
}

pub(crate) struct ParsedTaskItem {
    pub level: usize,
    pub description: String,
    pub status: TaskTrackingStatus,
    pub metadata: TaskStepMetadata,
}

/// Normalize both tracker variants and preserve omitted metadata only when
/// a description identifies exactly one old step and exactly one new step.
/// Creates pass no previous items; explicit empty metadata still clears it.
pub(crate) fn parse_task_items(
    items: &[TaskItemInput],
    previous: &[TaskMetadataRef<'_>],
) -> Result<Vec<ParsedTaskItem>> {
    validate_task_item_inputs(items)?;
    let mut previous_by_description = HashMap::new();
    for item in previous {
        previous_by_description
            .entry(item.description.trim())
            .and_modify(|metadata| *metadata = None)
            .or_insert(Some(item.metadata));
    }
    let mut description_counts = HashMap::new();
    for item in items {
        let raw = match item {
            TaskItemInput::Text(raw) => raw,
            TaskItemInput::Structured(input) => &input.description,
        };
        let (_, description) = parse_status_prefix(raw.trim());
        *description_counts.entry(description.trim().to_owned()).or_insert(0usize) += 1;
    }

    let mut parsed_items = Vec::with_capacity(items.len());
    for item in items {
        let raw = match item {
            TaskItemInput::Text(raw) => raw,
            TaskItemInput::Structured(input) => &input.description,
        };
        let (mut status, description) = parse_status_prefix(raw.trim());
        let description = description.trim().to_owned();
        if description.is_empty() {
            continue;
        }
        let previous_metadata = if description_counts.get(&description) == Some(&1) {
            previous_by_description.get(description.as_str()).copied().flatten()
        } else {
            None
        };
        let has_previous_scope_review = previous
            .iter()
            .any(|previous| previous.description.trim() == description && !previous.metadata.scope_review.is_empty());
        if previous_metadata.is_none()
            && previous
                .iter()
                .any(|item| item.description.trim() == description && item.metadata != &TaskStepMetadata::default())
            && !matches!(item, TaskItemInput::Structured(input) if input.files.is_some() && input.outcome.is_some() && input.verify.is_some() && (!has_previous_scope_review || input.scope_review.is_some()))
        {
            bail!(
                "Ambiguous task description '{description}': provide explicit files, outcome, verify, and scope_review metadata for duplicate steps. Use empty arrays and an empty outcome to clear them. The checklist was not changed."
            );
        }
        let mut metadata = previous_metadata.cloned().unwrap_or_default();
        if let TaskItemInput::Structured(input) = item {
            if let Some(raw_status) = input.status.as_deref() {
                status = TaskTrackingStatus::from_str(raw_status)?;
            }
            apply_metadata_input(
                &mut metadata,
                input.files.as_deref(),
                input.outcome.as_deref(),
                input.verify.as_deref(),
            );
            if let Some(scope_review) = input.scope_review.as_deref() {
                metadata.scope_review = normalize_verify_items(scope_review.iter().map(String::as_str));
            }
        }
        parsed_items.push(ParsedTaskItem {
            level: raw.chars().take_while(|character| *character == ' ').count() / 2,
            description,
            status,
            metadata,
        });
    }
    Ok(parsed_items)
}

pub(crate) fn apply_metadata_input(
    metadata: &mut TaskStepMetadata,
    files: Option<&[String]>,
    outcome: Option<&str>,
    verify: Option<&[String]>,
) {
    if let Some(files) = files {
        metadata.files = normalize_string_items(Some(files));
    }
    if let Some(outcome) = outcome {
        metadata.outcome = normalize_optional_text(Some(outcome));
    }
    if let Some(verify) = verify {
        metadata.verify = normalize_verify_items(verify.iter().map(String::as_str));
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskTrackingStatus {
    Pending,
    InProgress,
    Completed,
    Blocked,
}

impl std::fmt::Display for TaskTrackingStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl FromStr for TaskTrackingStatus {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        use vtcode_exec_events::tracker::TrackerItemStatus as Canonical;
        let canonical = Canonical::from_str(value)
            .map_err(|()| anyhow::anyhow!("Invalid status '{value}'. Use: pending, in_progress, completed, blocked"))?;
        match canonical {
            Canonical::Pending => Ok(Self::Pending),
            Canonical::InProgress => Ok(Self::InProgress),
            Canonical::Completed => Ok(Self::Completed),
            Canonical::Blocked => Ok(Self::Blocked),
            Canonical::Unknown => {
                bail!("Invalid status '{value}'. Use: pending, in_progress, completed, blocked")
            }
        }
    }
}

impl TaskTrackingStatus {
    /// The canonical durable status this tool-facing subset projects.
    const fn as_tracker(self) -> vtcode_exec_events::tracker::TrackerItemStatus {
        use vtcode_exec_events::tracker::TrackerItemStatus as Canonical;
        match self {
            Self::Pending => Canonical::Pending,
            Self::InProgress => Canonical::InProgress,
            Self::Completed => Canonical::Completed,
            Self::Blocked => Canonical::Blocked,
        }
    }

    pub(crate) fn as_str(&self) -> &'static str {
        self.as_tracker().as_str()
    }

    pub(crate) fn flat_checkbox(&self) -> &'static str {
        match self {
            Self::Pending => "[ ]",
            Self::InProgress => "[/]",
            Self::Completed => "[x]",
            Self::Blocked => "[!]",
        }
    }

    pub(crate) fn plan_checkbox(&self) -> &'static str {
        match self {
            Self::Pending => "[ ]",
            Self::InProgress => "[~]",
            Self::Completed => "[x]",
            Self::Blocked => "[!]",
        }
    }

    pub(crate) fn compact_view_symbol(&self) -> &'static str {
        match self {
            Self::Pending => "□",
            Self::InProgress => "[-]",
            Self::Completed => "[x]",
            Self::Blocked => "[!]",
        }
    }
}

pub(crate) fn parse_marked_status_prefix(value: &str) -> Option<(TaskTrackingStatus, String)> {
    let trimmed = value.trim_start();
    let mapping = [
        ("[x] ", TaskTrackingStatus::Completed),
        ("[X] ", TaskTrackingStatus::Completed),
        ("[~] ", TaskTrackingStatus::InProgress),
        ("[/] ", TaskTrackingStatus::InProgress),
        ("[!] ", TaskTrackingStatus::Blocked),
        ("[ ] ", TaskTrackingStatus::Pending),
    ];
    for (prefix, status) in mapping {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((status, rest.to_string()));
        }
    }
    None
}

pub(crate) fn parse_status_prefix(value: &str) -> (TaskTrackingStatus, String) {
    parse_marked_status_prefix(value).unwrap_or((TaskTrackingStatus::Pending, value.trim_start().to_string()))
}

pub(crate) fn append_notes(existing: Option<String>, append: Option<&str>) -> Option<String> {
    match (existing, append) {
        (None, None) => None,
        (Some(text), None) => {
            if text.trim().is_empty() {
                None
            } else {
                Some(text)
            }
        }
        (None, Some(extra)) => {
            let trimmed = extra.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        (Some(text), Some(extra)) => {
            let left = text.trim();
            let right = extra.trim();
            if left.is_empty() && right.is_empty() {
                None
            } else if left.is_empty() {
                Some(right.to_string())
            } else if right.is_empty() {
                Some(left.to_string())
            } else {
                Some(format!("{left}\n{right}"))
            }
        }
    }
}

pub(crate) fn append_notes_section(markdown: &mut String, notes: Option<&str>) {
    if let Some(text) = notes {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            markdown.push_str("\n## Notes\n\n");
            markdown.push_str(trimmed);
            markdown.push('\n');
        }
    }
}

pub(crate) fn validate_update_shape<T>(
    items: Option<&[T]>,
    index: Option<usize>,
    index_path: Option<&str>,
    status: Option<&str>,
) -> Result<()> {
    if index.is_some() && index_path.is_some() {
        bail!("task-tracker updates cannot combine 'index' and 'index_path'");
    }

    if items.is_some() && (index.is_some() || index_path.is_some() || status.is_some()) {
        bail!("bulk task-tracker updates cannot combine 'items' with 'index', 'index_path', or 'status'");
    }

    Ok(())
}

pub(crate) fn validate_action_index_fields(action: &str, index: Option<usize>, index_path: Option<&str>) -> Result<()> {
    if action != "update" && (index.is_some() || index_path.is_some()) {
        bail!(
            "task-tracker action '{action}' cannot use 'index' or 'index_path'; indices are only valid with action='update'"
        );
    }

    Ok(())
}

/// Read the status of a single-item update. `None` keeps the current status and
/// is valid only when the update changes another field.
pub(crate) fn parse_update_status(
    status: Option<&str>,
    changes_other_field: bool,
) -> Result<Option<TaskTrackingStatus>> {
    if status.is_none() && !changes_other_field {
        bail!(
            "'status' is required for 'update' (pending|in_progress|completed|blocked) unless it changes 'files', 'outcome', 'verify', or 'notes'"
        );
    }
    status.map(TaskTrackingStatus::from_str).transpose()
}

/// Checklist replacement must not interpret encoded update commands as descriptions.
fn validate_task_item_inputs(items: &[TaskItemInput]) -> Result<()> {
    for item in items {
        let TaskItemInput::Text(text) = item else {
            continue;
        };
        let (_, description) = parse_status_prefix(text.trim());
        if let Ok(Value::Object(object)) = serde_json::from_str::<Value>(&description)
            && ["index", "index_path", "description", "status"]
                .iter()
                .any(|key| object.contains_key(*key))
        {
            bail!(
                "'items' replaces the complete checklist; JSON-encoded task updates are not task descriptions. \
                 Update an existing step directly: {{\"action\":\"update\",\"index_path\":\"1\",\"status\":\"completed\"}}. \
                 For full synchronization, send descriptions with statuses, for example \
                 {{\"action\":\"update\",\"items\":[{{\"description\":\"Original step\",\"status\":\"completed\"}}]}}. \
                 The checklist was not changed. Retry once with the intended shape."
            );
        }
    }
    Ok(())
}

pub(crate) fn is_bulk_sync_update<T>(
    items: Option<&[T]>,
    index: Option<usize>,
    index_path: Option<&str>,
    status: Option<&str>,
) -> bool {
    items.is_some() && index.is_none() && index_path.is_none() && status.is_none()
}

pub(crate) fn deserialize_optional_string_list<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }

    let parsed = Option::<OneOrMany>::deserialize(deserializer)?;
    Ok(parsed.map(|value| match value {
        OneOrMany::One(item) => vec![item],
        OneOrMany::Many(items) => items,
    }))
}

/// Strip one balanced markdown code-span pair from a `verify` entry.
///
/// `verify` values are shell commands, and models faithfully emit them in the
/// code-spans the prompt examples use (`verify: [`cargo check`]`). A stored
/// code span is never valid shell, so the decoration must not reach
/// strings that are later compared literally or re-executed — otherwise the
/// completion gate demands an "exact command" the executor is forbidden to
/// type (preflight rejects code spans as command substitution).
fn unwrap_verify_code_span(command: &str) -> &str {
    let trimmed = command.trim();
    if trimmed.starts_with('`') && trimmed.ends_with('`') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        if !inner.contains('`') {
            return inner;
        }
    }
    trimmed
}

/// Drop a trailing `(one pass, one failure)` remark from a `verify` entry.
///
/// Models record results next to the command. The harness runs `verify` text
/// verbatim, so the remark turns a good check into a shell error that no code
/// change can clear. Only a remark that shells reject after a command is
/// dropped: plain words in unquoted, unnested parentheses that follow a
/// complete word on the same line. Subshells, quoted text, and patterns stay as
/// written.
fn strip_verify_remark(command: &str) -> &str {
    let trimmed = command.trim();
    let Some((head, remark)) = trimmed.strip_suffix(')').and_then(|rest| rest.rsplit_once('(')) else {
        return trimmed;
    };
    let plain_words = remark.chars().any(char::is_alphabetic)
        && remark
            .chars()
            .all(|character| character.is_alphanumeric() || " ,.:%/+-_".contains(character));
    let kept = head.trim_end();
    let gap = &head[kept.len()..];
    let follows_a_word = !gap.is_empty()
        && !gap.contains(['\n', '\r'])
        && !kept.ends_with([';', '&', '|', '(', '{', '\\', '$'])
        && !expects_subshell(kept);
    if plain_words && follows_a_word && shell_words::split(kept).is_ok() {
        kept
    } else {
        trimmed
    }
}

/// Whether a `(` after `command` opens a subshell in bash or zsh.
fn expects_subshell(command: &str) -> bool {
    let mut words = command.split_whitespace().rev();
    match (words.next(), words.next()) {
        (Some("!" | "time" | "coproc" | "if" | "then" | "else" | "elif" | "do" | "while" | "until") | None, _) => true,
        // `time -p`, `coproc NAME`, and zsh's `repeat COUNT`.
        (Some(option), Some("time")) => option.starts_with('-'),
        (Some(_), Some("coproc" | "repeat")) => true,
        _ => false,
    }
}

/// The runnable command in a `verify` entry, without the remark or code span
/// around it.
///
/// Callers choose where to apply this: producer ingestion
/// (`apply_metadata_input`/`apply_metadata_line`) for canonical storage, or
/// a consumer defense boundary. Markdown mirrors keep code spans.
pub(crate) fn verify_command_text(item: &str) -> &str {
    unwrap_verify_code_span(strip_verify_remark(item))
}

/// Normalize the executable `verify` item: trim, drop the decoration around
/// the command, and drop empties.
fn normalize_verify_items<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    items
        .into_iter()
        .filter_map(|item| {
            let command = verify_command_text(item);
            (!command.is_empty()).then(|| command.to_owned())
        })
        .collect()
}

pub(crate) fn normalize_string_items(items: Option<&[String]>) -> Vec<String> {
    items
        .unwrap_or(&[])
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub(crate) fn normalize_optional_text(value: Option<&str>) -> Option<String> {
    value.map(str::trim).filter(|value| !value.is_empty()).map(ToOwned::to_owned)
}

/// Parse a `files: [...]` metadata value into trimmed non-empty paths.
/// Commas inside single/double quotes stay part of one item, and both the
/// whole-group (`[a, b]`) and per-item (`[a], [b]`) forms are unwrapped.
pub(crate) fn parse_files_metadata(value: &str) -> Vec<String> {
    super::planning_workflow::parse_bracket_list(value)
}

/// Consume one indented markdown metadata line (`files:`, `outcome:`,
/// `verify:`, `scope-review:`) into `metadata`, tracking multi-line `verify:` blocks through
/// `in_verify_block`. Returns `true` when the line was metadata.
pub(crate) fn apply_metadata_line(metadata: &mut TaskStepMetadata, raw: &str, in_verify_block: &mut bool) -> bool {
    let trimmed = raw.trim_start();

    if *in_verify_block {
        if let Some(command) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            if let Some(command) = normalize_verify_items([command]).pop() {
                metadata.verify.push(command);
            }
            return true;
        }
        *in_verify_block = false;
    }

    if let Some(rest) = trimmed.strip_prefix("files:") {
        metadata.files = parse_files_metadata(rest);
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("outcome:") {
        metadata.outcome = normalize_optional_text(Some(rest));
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("scope-review:") {
        if rest.trim().is_empty() {
            metadata.scope_review.clear();
        } else {
            metadata.scope_review.extend(normalize_verify_items([rest]));
        }
        return true;
    }
    if trimmed == "verify:" {
        metadata.verify.clear();
        *in_verify_block = true;
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("verify:") {
        metadata.verify = normalize_verify_items([rest]);
        return true;
    }

    false
}

pub(crate) fn append_task_step_metadata(markdown: &mut String, indent: &str, metadata: &TaskStepMetadata) {
    if !metadata.files.is_empty() {
        markdown.push_str(indent);
        markdown.push_str("  files: ");
        markdown.push_str(&metadata.files.join(", "));
        markdown.push('\n');
    }

    if let Some(outcome) = metadata.outcome.as_deref() {
        markdown.push_str(indent);
        markdown.push_str("  outcome: ");
        markdown.push_str(outcome);
        markdown.push('\n');
    }

    for command in &metadata.scope_review {
        markdown.push_str(indent);
        markdown.push_str("  scope-review: ");
        markdown.push_str(command);
        markdown.push('\n');
    }

    if metadata.verify.len() == 1 {
        markdown.push_str(indent);
        markdown.push_str("  verify: ");
        markdown.push_str(&metadata.verify[0]);
        markdown.push('\n');
    } else if !metadata.verify.is_empty() {
        markdown.push_str(indent);
        markdown.push_str("  verify:\n");
        for command in &metadata.verify {
            markdown.push_str(indent);
            markdown.push_str("    - ");
            markdown.push_str(command);
            markdown.push('\n');
        }
    }
}

pub(crate) fn metadata_from_input(
    files: Option<&[String]>,
    outcome: Option<&str>,
    verify: Option<&[String]>,
) -> TaskStepMetadata {
    let mut metadata = TaskStepMetadata::default();
    apply_metadata_input(&mut metadata, files, outcome, verify);
    metadata
}

/// One short description for a task row: the leading clause before detail
/// separators (` — `/` – `/` - `/`: `, `; `, `. `, ` (`).
///
/// Plan steps often carry a long detail tail
/// (`"Add X – document Y in Z, sourced from W"`); the TODO transcript and
/// panel must show only `"Add X"` so each item stays on one scannable row.
/// Inline `-> files:`/`-> verify:` suffixes are stripped first; the full text
/// stays in structured tracker metadata.
pub fn short_task_description(description: &str) -> String {
    let (clean, _, _) = split_task_description_metadata(description);
    let base = if clean.trim().is_empty() {
        description.trim()
    } else {
        clean.trim()
    };
    let first_line = base.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let collapsed = vtcode_commons::formatting::collapse_whitespace(first_line);
    if collapsed.is_empty() {
        return String::new();
    }
    let mut cut = collapsed.len();
    for separator in [" — ", " – ", " - ", ": ", "; ", ". ", " ("] {
        if let Some(index) = collapsed.find(separator) {
            cut = cut.min(index);
        }
    }
    let short = collapsed[..cut].trim().trim_end_matches([',', ';', ':', '.']).trim();
    if short.is_empty() { collapsed } else { short.to_string() }
}

#[cfg(test)]
mod tests;
