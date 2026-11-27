//! Desktop-local pins for the Workspace sidebar.
//!
//! Pinning is a client-only shortcut: it promotes a thread, project, or tag
//! into the sidebar's Pinned section without changing the underlying session
//! archive, recent-workspace list, or tag registry. The state lives in
//! `desktop/preferences.json` alongside `ProjectTagsState`, so no protocol,
//! service, or migration change is needed. Every function here is pure;
//! callers own persistence and rendering.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::project_tags::normalize_tag;

/// A pinned project stays reachable even after it ages out of the eight-item
/// recent-workspace list. The cap only bounds the persisted list, not reachability.
pub(super) const MAX_PINNED_WORKSPACES: usize = 24;
/// Kept below the server's 200-session page so the persisted pin list cannot
/// grow without bound as threads come and go. Counted across all workspaces:
/// a workspace switch must not multiply the ceiling.
pub(super) const MAX_PINNED_THREADS: usize = 100;
/// Mirrors the per-workspace tag limit: pins are a short quick-access list.
pub(super) const MAX_PINNED_TAGS: usize = 20;

/// Persisted pin state. Pinned threads are keyed by the workspace recorded on
/// the session summary, so switching projects always swaps the pinned list
/// with the session list it belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct PinnedState {
    /// Workspace paths in pin order (most recently pinned first).
    pub(super) workspaces: Vec<String>,
    /// Workspace path -> session ids in pin order.
    pub(super) threads: BTreeMap<String, Vec<String>>,
    /// Normalized tag names in pin order.
    pub(super) tags: Vec<String>,
}

impl PinnedState {
    /// Whether a project is pinned.
    pub(super) fn is_workspace_pinned(&self, path: &str) -> bool {
        self.workspaces.iter().any(|pinned| pinned == path)
    }

    /// Pin or unpin a project. Returns whether anything changed.
    pub(super) fn toggle_workspace(&mut self, path: &str) -> bool {
        if let Some(index) = self.workspaces.iter().position(|pinned| pinned == path) {
            let _ = self.workspaces.remove(index);
            return true;
        }
        if self.workspaces.len() >= MAX_PINNED_WORKSPACES {
            return false;
        }
        self.workspaces.insert(0, path.to_owned());
        true
    }

    /// Pinned projects first in pin order, followed by the recent list with
    /// duplicates removed. A pinned path absent from `recent` stays visible.
    pub(super) fn ordered_workspaces(&self, recent: &[String]) -> Vec<String> {
        let mut seen = BTreeSet::new();
        self.workspaces
            .iter()
            .chain(recent.iter())
            .filter(|path| seen.insert((*path).as_str()))
            .cloned()
            .collect()
    }

    /// Whether a thread is pinned in its own workspace.
    pub(super) fn is_thread_pinned(&self, workspace: &str, session_id: &str) -> bool {
        self.thread_pin_index(workspace, session_id).is_some()
    }

    /// Position of a pinned thread within its workspace, most recently pinned
    /// first. `None` for unpinned or unknown threads.
    pub(super) fn thread_pin_index(&self, workspace: &str, session_id: &str) -> Option<usize> {
        self.threads
            .get(workspace)
            .and_then(|ids| ids.iter().position(|pinned| pinned == session_id))
    }

    /// Pin or unpin a thread within its workspace. Returns whether anything changed.
    /// Empty keys are refused: an open tab whose workspace has been cleared by a
    /// switch must never persist a pin that no session can ever match.
    pub(super) fn toggle_thread(&mut self, workspace: &str, session_id: &str) -> bool {
        if workspace.trim().is_empty() || session_id.trim().is_empty() {
            return false;
        }
        if let Some(ids) = self.threads.get_mut(workspace)
            && let Some(index) = ids.iter().position(|pinned| pinned == session_id)
        {
            let _ = ids.remove(index);
            if ids.is_empty() {
                let _ = self.threads.remove(workspace);
            }
            return true;
        }
        if self.threads.values().map(Vec::len).sum::<usize>() >= MAX_PINNED_THREADS {
            return false;
        }
        self.threads
            .entry(workspace.to_owned())
            .or_default()
            .insert(0, session_id.to_owned());
        true
    }

    /// Forget a deleted thread wherever it was pinned. Returns whether anything changed.
    pub(super) fn remove_thread(&mut self, session_id: &str) -> bool {
        let mut changed = false;
        let workspaces = self.threads.keys().cloned().collect::<Vec<_>>();
        for workspace in workspaces {
            let Some(ids) = self.threads.get_mut(&workspace) else {
                continue;
            };
            let before = ids.len();
            ids.retain(|pinned| pinned != session_id);
            changed |= ids.len() != before;
            if ids.is_empty() {
                let _ = self.threads.remove(&workspace);
            }
        }
        changed
    }

    /// Whether a tag is pinned.
    pub(super) fn is_tag_pinned(&self, tag: &str) -> bool {
        self.tags.iter().any(|pinned| pinned == tag)
    }

    /// Pin or unpin a normalized tag name. Returns whether anything changed.
    pub(super) fn toggle_tag(&mut self, raw: &str) -> bool {
        let Some(tag) = normalize_tag(raw) else {
            return false;
        };
        if let Some(index) = self.tags.iter().position(|pinned| pinned == &tag) {
            let _ = self.tags.remove(index);
            return true;
        }
        if self.tags.len() >= MAX_PINNED_TAGS {
            return false;
        }
        self.tags.insert(0, tag);
        true
    }

    /// Pinned tags that still exist, in pin order. Stale pins stay in storage
    /// so a re-created tag keeps its shortcut, but never render as phantoms.
    pub(super) fn existing_tags<'a>(&'a self, all: &'a BTreeMap<String, usize>) -> impl Iterator<Item = &'a str> {
        self.tags.iter().filter(|tag| all.contains_key(*tag)).map(String::as_str)
    }

    /// Follow a tag rename, moving its pin onto the surviving name.
    pub(super) fn rename_tag(&mut self, from: &str, raw_to: &str) -> bool {
        let Some(to) = normalize_tag(raw_to) else {
            return false;
        };
        if from == to {
            return false;
        }
        let mut changed = false;
        for tag in &mut self.tags {
            if *tag == from {
                *tag = to.clone();
                changed = true;
            }
        }
        if changed {
            let mut seen = BTreeSet::new();
            self.tags.retain(|tag| seen.insert(tag.clone()));
        }
        changed
    }

    /// Drop a deleted tag's pin.
    pub(super) fn delete_tag(&mut self, tag: &str) -> bool {
        let before = self.tags.len();
        self.tags.retain(|pinned| pinned != tag);
        self.tags.len() != before
    }
}

#[cfg(test)]
mod tests;
