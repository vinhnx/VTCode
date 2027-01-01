//! Read-only queries across sessions for analytics and long-term learning.

use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

use chrono::Utc;
use lru::LruCache;

use crate::error::SessionStoreError;
use crate::sessions_root;

const MANIFEST_CACHE_CAPACITY: usize = 200;
const MANIFEST_CACHE_NONZERO_CAPACITY: std::num::NonZeroUsize =
    std::num::NonZeroUsize::new(MANIFEST_CACHE_CAPACITY).unwrap();
static MANIFEST_CACHE: std::sync::OnceLock<Mutex<LruCache<String, CachedManifest>>> = std::sync::OnceLock::new();

#[derive(Debug, Clone)]
struct CachedManifest {
    summary: SessionSummary,
    signature: ManifestSignature,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ManifestSignature {
    modified: Option<SystemTime>,
    len: u64,
}

fn manifest_signature(path: &Path) -> Option<ManifestSignature> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    Some(ManifestSignature {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

/// Invalidate a cached manifest after an atomic replacement.
pub(crate) fn invalidate_manifest_cache(path: &Path) {
    if let Some(cache) = MANIFEST_CACHE.get()
        && let Ok(mut cache) = cache.lock()
    {
        let key = path.to_string_lossy();
        cache.pop(key.as_ref());
    }
}

/// Lightweight summary of a single session, read from its `manifest.json`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SessionSummary {
    /// Session identifier (directory name).
    pub session_id: String,
    /// Number of completed turns.
    pub turn_count: u64,
    /// Total events recorded.
    pub event_count: u64,
    /// Lifecycle status.
    pub status: String,
    /// RFC3339 last-update timestamp (used for ordering).
    pub updated_at: String,
}

/// A single grounded fact drawn from a session's memory envelope.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct FactRecord {
    /// The fact text.
    pub fact: String,
    /// Session the fact originated from.
    pub session_id: String,
}

/// List up to `n` most-recently-updated sessions.
#[must_use]
pub fn recent_sessions(workspace: &Path, n: usize) -> Vec<SessionSummary> {
    let root = sessions_root(workspace);
    if !root.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&root) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut cache = MANIFEST_CACHE
        .get_or_init(|| Mutex::new(LruCache::new(MANIFEST_CACHE_NONZERO_CAPACITY)))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for entry in entries.filter_map(Result::ok) {
        let manifest = entry.path().join("manifest.json");
        let key = manifest.to_string_lossy().into_owned();
        let signature = manifest_signature(&manifest);
        if let Some(cached) = cache.get(&key)
            && signature == Some(cached.signature)
        {
            out.push(cached.summary.clone());
            continue;
        }
        if let Ok(bytes) = std::fs::read(&manifest)
            && let Ok(s) = serde_json::from_slice::<SessionSummary>(&bytes)
        {
            if let Some(signature) = signature.or_else(|| manifest_signature(&manifest)) {
                cache.put(key, CachedManifest { summary: s.clone(), signature });
            }
            out.push(s);
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out.truncate(n);
    out
}

/// List summaries of sessions with a live process attached, most-recently-updated first.
///
/// Liveness is the flock-backed `session.lock` check, not the manifest
/// `status` string, so crashed sessions that never emitted `thread.completed`
/// are excluded. Used by peer-messaging discovery (`list_sessions`).
#[must_use]
pub fn live_sessions(workspace: &Path) -> Vec<SessionSummary> {
    recent_sessions(workspace, usize::MAX)
        .into_iter()
        .filter(|summary| crate::retention::session_dir_is_live(&crate::session_dir(workspace, &summary.session_id)))
        .collect()
}

/// Cross-session long-term-learning query: collect grounded facts from every
/// session's derived memory envelope. This is how the agent learns across
/// sessions without loading any history into context.
pub fn query_facts(workspace: &Path, limit: usize) -> Result<Vec<FactRecord>, SessionStoreError> {
    let root = sessions_root(workspace);
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut facts: Vec<FactRecord> = Vec::new();
    let entries = std::fs::read_dir(&root).map_err(|e| SessionStoreError::io(root.clone(), e))?;
    for entry in entries.filter_map(Result::ok) {
        let memory = entry.path().join(crate::DERIVED_DIR).join("memory.json");
        let Ok(bytes) = std::fs::read(&memory) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let session_id = entry.file_name().to_string_lossy().into_owned();
        if let Some(arr) = value.get("grounded_facts").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(fact) = item.get("fact").and_then(|f| f.as_str()) {
                    facts.push(FactRecord {
                        fact: fact.to_string(),
                        session_id: session_id.clone(),
                    });
                }
            }
        }
    }
    facts.truncate(limit);
    Ok(facts)
}

#[cfg(test)]
fn count_substring_matches(text: &str, lowered_query: &str) -> usize {
    if lowered_query.is_empty() {
        return 0;
    }
    let lowered = text.to_ascii_lowercase();
    let mut count = 0;
    let mut start = 0;
    while let Some(pos) = lowered[start..].find(lowered_query) {
        count += 1;
        start += pos + lowered_query.len();
    }
    count
}

/// Minimal per-session memory view persisted into `derived/memory.json`.
///
/// The serialized shape is compatible with the legacy
/// `SessionMemoryEnvelope` layout (`grounded_facts: [{fact: …}]`) so
/// `query_facts`, `search_memory`, and the legacy migration importer all read
/// the same file format.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SessionMemoryView {
    /// Short session summary (may be empty when unknown).
    pub summary: String,
    /// Grounded facts extracted from the session, in extraction order.
    pub facts: Vec<String>,
}

/// Persist a session's derived memory view to
/// `<session>/derived/memory.json` (atomic, private permissions).
///
/// This is the live producer for the per-session memory file: cross-session
/// queries (`query_facts`, `search_memory`) and the batch memory pipeline
/// observe sessions through it. Fails when the session directory cannot be
/// created or the file cannot be written; it never mutates `events.jsonl`.
pub fn write_session_memory_view(
    workspace: &Path,
    session_id: &str,
    view: &SessionMemoryView,
) -> Result<(), SessionStoreError> {
    let dir = crate::session_dir(workspace, session_id);
    crate::ensure_private_directory(&dir)?;
    crate::ensure_private_directory(&dir.join(crate::DERIVED_DIR))?;

    let envelope = serde_json::json!({
        "session_id": session_id,
        "schema_version": 3,
        "summary": view.summary,
        "grounded_facts": view
            .facts
            .iter()
            .map(|fact| serde_json::json!({ "fact": fact }))
            .collect::<Vec<_>>(),
        "touched_files": [],
        "generated_at": Utc::now().to_rfc3339(),
    });
    let bytes = serde_json::to_vec_pretty(&envelope)
        .map_err(|error| SessionStoreError::io(dir.clone(), std::io::Error::other(error)))?;
    let dest = dir.join(crate::DERIVED_DIR).join("memory.json");
    vtcode_commons::VtCodePaths::write_private_file_atomic(&dest, &bytes)
        .map_err(|error| SessionStoreError::io(dest, std::io::Error::other(error)))?;
    invalidate_manifest_cache(&dir.join("manifest.json"));
    Ok(())
}

/// Read one session's grounded facts from its derived memory view.
///
/// Returns an empty list when the view has not been written yet; unlike
/// [`query_facts`] this never scans sibling sessions.
pub fn session_memory_facts(
    workspace: &Path,
    session_id: &str,
    limit: usize,
) -> Result<Vec<FactRecord>, SessionStoreError> {
    let memory = crate::session_dir(workspace, session_id)
        .join(crate::DERIVED_DIR)
        .join("memory.json");
    let Ok(bytes) = std::fs::read(&memory) else {
        return Ok(Vec::new());
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Ok(Vec::new());
    };
    let mut facts = Vec::new();
    if let Some(arr) = value.get("grounded_facts").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(fact) = item.get("fact").and_then(|f| f.as_str()) {
                facts.push(FactRecord {
                    fact: fact.to_string(),
                    session_id: session_id.to_string(),
                });
                if facts.len() >= limit {
                    break;
                }
            }
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn count_substring_matches_counts_overlapping() {
        assert_eq!(count_substring_matches("aaaa", "aa"), 2);
        assert_eq!(count_substring_matches("ababa", "aba"), 1);
        assert_eq!(count_substring_matches("hello world", "ll"), 1);
        assert_eq!(count_substring_matches("", "x"), 0);
    }

    #[test]
    fn recent_sessions_invalidates_manifest_cache_after_replacement() {
        let dir = TempDir::new().expect("tempdir");
        let session = crate::session_dir(dir.path(), "cache-session");
        std::fs::create_dir_all(&session).expect("mkdir");
        let manifest = serde_json::json!({
            "session_id": "cache-session",
            "schema_version": 1,
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z",
            "turn_count": 1,
            "event_count": 1,
            "status": "active"
        });
        let path = session.join("manifest.json");
        std::fs::write(&path, serde_json::to_vec(&manifest).expect("serialize")).expect("write");
        assert_eq!(recent_sessions(dir.path(), 1)[0].updated_at, "2026-01-01T00:00:00Z");

        let mut replaced = manifest;
        replaced["updated_at"] = serde_json::json!("2099-01-01T00:00:00Z");
        std::fs::write(&path, serde_json::to_vec(&replaced).expect("serialize")).expect("replace");
        assert_eq!(recent_sessions(dir.path(), 1)[0].updated_at, "2099-01-01T00:00:00Z");
    }

    #[test]
    fn session_memory_facts_respects_limit_and_missing_files() {
        let dir = TempDir::new().expect("tempdir");
        assert!(
            session_memory_facts(dir.path(), "missing-session", 5)
                .expect("missing")
                .is_empty()
        );

        let view = SessionMemoryView {
            summary: String::new(),
            facts: (0..5).map(|index| format!("fact-{index}")).collect(),
        };
        write_session_memory_view(dir.path(), "limited", &view).expect("write");
        let limited = session_memory_facts(dir.path(), "limited", 3).expect("read");
        assert_eq!(limited.len(), 3);
        assert_eq!(limited[2].fact, "fact-2");
    }
}
