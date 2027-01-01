use super::*;

pub(super) const MAX_DESCRIPTION_LEN: usize = 160;

pub const DEFAULT_CHECKPOINTS_ENABLED: bool = true;
pub const DEFAULT_MAX_SNAPSHOTS: usize = 50;
pub const DEFAULT_MAX_AGE_DAYS: u64 = 30;
/// How many newest active turns a finished session keeps pinned for rewind.
/// Older entries are dropped on thread completion so their snapshots become
/// prune-eligible instead of sitting protected for the full age window.
pub const REWIND_ACTIVE_KEEP: usize = 5;
/// Format version written to new snapshots. Every older format still parses, so
/// loading needs no conversion step.
pub(super) const SNAPSHOT_SCHEMA_VERSION: u32 = 3;

/// Collect turn numbers from a navigation value: either a bare array of turns
/// (`active`) or a recovery object with an `active` array (`redo`/`pending`).
pub(super) fn collect_turn_numbers(value: &serde_json::Value, out: &mut BTreeSet<usize>) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                if let Some(turn) = item.as_u64() {
                    out.insert(turn as usize);
                }
            }
        }
        serde_json::Value::Object(map) => {
            if let Some(active) = map.get("active") {
                collect_turn_numbers(active, out);
            }
        }
        _ => {}
    }
}

pub(super) fn normalized_prompt_text(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

pub(super) fn sanitize_relative_path(path: &Path) -> Option<PathBuf> {
    if path.is_absolute() {
        return None;
    }

    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
            Component::Prefix(_) | Component::RootDir => {
                return None;
            }
        }
    }
    Some(normalized)
}

/// One workspace path a checkpoint could not snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotSkippedPath {
    /// Workspace-relative path with forward slashes (matches [`FileSnapshot::path`]).
    pub path: String,
    /// Human reason phrase; free text so old readers never choke on new reasons.
    pub reason: String,
}

/// Paths a checkpoint left out. The turn proceeds anyway; rewind surfaces
/// this so a restore never silently claims completeness it does not have.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotSkippedPaths {
    /// Total dropped paths; `sample` is bounded by filesnap's per-turn report.
    #[serde(default)]
    pub total: usize,
    /// Up to a few dropped paths with reasons (bounded sample, not exhaustive).
    #[serde(default)]
    pub sample: Vec<SnapshotSkippedPath>,
}

impl SnapshotSkippedPaths {
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Short data summary every warning site shares:
    /// `2 paths (a.mov (larger than …), and 1 more)`.
    pub fn summary(&self) -> String {
        let noun = if self.total == 1 { "path" } else { "paths" };
        if self.sample.is_empty() {
            return format!("{} {noun}", self.total);
        }
        let sample = self
            .sample
            .iter()
            .map(|skipped| format!("{} ({})", skipped.path, skipped.reason))
            .collect::<Vec<_>>()
            .join(", ");
        if self.sample.len() < self.total {
            format!("{} {noun} ({sample}, and {} more)", self.total, self.total - self.sample.len())
        } else {
            format!("{} {noun} ({sample})", self.total)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotMetadata {
    pub id: String,
    pub turn_number: usize,
    pub created_at: u64,
    pub description: String,
    pub message_count: usize,
    pub file_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touched_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_message_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_turn_id: Option<CompactStr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_turn_number: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_diagnostics: Option<SnapshotTurnDiagnostics>,
    /// Paths the capture left out; the turn proceeded anyway. `None` (and
    /// absent in old records) means a complete capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_paths: Option<SnapshotSkippedPaths>,
}

impl SnapshotMetadata {
    pub fn resolved_prompt_text<'a>(&'a self, conversation: &'a [SessionMessage]) -> Option<String> {
        self.prompt_text
            .as_deref()
            .and_then(normalized_prompt_text)
            .map(str::to_string)
            .or_else(|| SnapshotManager::derive_prompt_metadata(conversation).0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SnapshotTurnDiagnostics {
    #[serde(default)]
    pub usage: Usage,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub elapsed_ms: u64,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub requested_tool_calls: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub admitted_tool_calls: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub unadmitted_tool_calls: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub failed_tool_calls: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub denied_tool_calls: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub preflight_failures: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub reused_results: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub spooled_results: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub raw_spooled_bytes: u64,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub model_visible_output_bytes: u64,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub suppressed_tool_previews: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub model_visible_tool_preview_budget_exhausted: bool,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub low_signal_tool_calls: u32,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub recovery_activations: u32,
    /// Exec sessions still running when the turn ended (bounded, newest
    /// first). Downstream consumers use this to correlate cross-turn resume
    /// hints; empty when every command settled within the turn.
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub in_progress_exec_sessions: Vec<CompactStr>,
}

impl SnapshotTurnDiagnostics {
    /// Attach the in-progress exec session ids captured at turn end.
    ///
    /// Kept as a builder step because the ids come from the live exec-session
    /// registry (async), not from the synchronous turn-state counters.
    /// Bound shares `vtcode_exec_events::MAX_IN_PROGRESS_EXEC_SESSIONS` with
    /// `TurnCompletedEvent` so checkpoint and event streams cannot drift.
    #[must_use]
    pub fn with_in_progress_exec_sessions(mut self, sessions: Vec<crate::tools::types::VTCodeExecSession>) -> Self {
        self.in_progress_exec_sessions = sessions
            .into_iter()
            .take(MAX_IN_PROGRESS_EXEC_SESSIONS)
            .map(|session| CompactStr::from(session.id.as_str().to_string()))
            .collect();
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct SnapshotTurnContext {
    pub(crate) session_id: Option<CompactStr>,
    pub(crate) runtime_turn_id: Option<CompactStr>,
    pub(crate) session_turn_number: Option<usize>,
    pub(crate) turn_diagnostics: Option<SnapshotTurnDiagnostics>,
    pub(crate) touched_files: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum FileEncoding {
    Utf8,
    Base64,
    /// A filesnap turn reference, not inline file contents. Old readers reject
    /// this variant rather than treating an absent payload as an empty file.
    Filesnap,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileSnapshot {
    pub(crate) path: String,
    pub(crate) deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) encoding: Option<FileEncoding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) data: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredSnapshot {
    pub metadata: SnapshotMetadata,
    pub(crate) conversation: Vec<SessionMessage>,
    pub(crate) files: Vec<FileSnapshot>,
    /// Format version of the file. `None` means it predates explicit versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) schema_version: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevertScope {
    Conversation,
    Code,
    Both,
}

impl RevertScope {
    pub fn includes_code(self) -> bool {
        matches!(self, Self::Code | Self::Both)
    }

    pub fn includes_conversation(self) -> bool {
        matches!(self, Self::Conversation | Self::Both)
    }
}

pub struct SnapshotConfig {
    pub enabled: bool,
    pub(crate) workspace: PathBuf,
    pub storage_dir: Option<PathBuf>,
    pub max_snapshots: usize,
    pub max_age_days: Option<u64>,
}

impl SnapshotConfig {
    pub fn new(workspace: PathBuf) -> Self {
        Self {
            enabled: DEFAULT_CHECKPOINTS_ENABLED,
            workspace,
            storage_dir: None,
            max_snapshots: DEFAULT_MAX_SNAPSHOTS,
            max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
        }
    }

    pub(super) fn storage_dir(&self) -> PathBuf {
        self.storage_dir
            .clone()
            .unwrap_or_else(|| self.workspace.join(".vtcode").join("checkpoints"))
    }
}
