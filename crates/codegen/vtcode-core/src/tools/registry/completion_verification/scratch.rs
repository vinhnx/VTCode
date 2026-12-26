//! Files a run adds and later removes, such as a probe script.
//!
//! While such a file exists it is an unchecked change. Once every one of them
//! is gone and nothing else changed, the code is what it was before the first
//! was added, so whatever held then holds again.

use std::collections::HashSet;

use serde_json::Value;

use super::CompletionVerification;
use crate::config::constants::tools;

/// Changes made since the code last needed no check.
#[derive(Debug, Default)]
pub(super) struct OpenChanges {
    /// Generation in which the code last needed no check.
    base_generation: u64,
    /// Files added since then that still exist.
    added: HashSet<String>,
    /// Something other than those files changed, so only a check can settle it.
    other: bool,
    /// Generation in which the last added file was removed again.
    undone_generation: Option<u64>,
}

impl OpenChanges {
    /// Only patches report exactly what they created and removed, and they
    /// refuse to create a file that already exists.
    fn record(&mut self, name: &str, output: &Value) {
        let previews = output.get("diff").and_then(Value::as_array);
        let Some(previews) = previews.filter(|previews| name == tools::APPLY_PATCH && !previews.is_empty()) else {
            self.other = true;
            return;
        };
        for preview in previews {
            let text = |key: &str| preview.get(key).and_then(Value::as_str);
            let known = match (text("operation"), text("path")) {
                (Some("created"), Some(path)) => self.added.insert(path.to_owned()),
                (Some("updated"), Some(path)) => self.added.contains(path),
                (Some("deleted"), Some(path)) => self.added.remove(path),
                _ => false,
            };
            self.other |= !known;
        }
    }
}

impl CompletionVerification {
    /// Record a code change of unknown extent.
    pub(super) fn mutate(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.repeat_recovery_admissions.clear();
        self.open_changes.other = true;
    }

    /// Record the code change that a finished tool call reported.
    pub(super) fn mutate_with(&mut self, name: &str, output: &Value) {
        let mut changes = if self.pending() {
            std::mem::take(&mut self.open_changes)
        } else {
            OpenChanges {
                base_generation: self.generation,
                ..OpenChanges::default()
            }
        };
        self.mutate();
        changes.record(name, output);
        if changes.added.is_empty() && !changes.other {
            changes.undone_generation = Some(self.generation);
            // Finished checks of the same code count again.
            for entry in &mut self.evidence {
                if entry.generation == changes.base_generation && entry.exit_code.is_some() {
                    entry.generation = self.generation;
                }
            }
        }
        self.open_changes = changes;
    }

    pub(super) fn pending(&self) -> bool {
        if self.waived {
            return false;
        }
        if !self.pending_mutation_sessions.is_empty() {
            return true;
        }
        if self.generation == 0 {
            return false;
        }
        // Undone changes leave nothing to check, but a declared check stays due.
        if self.required_commands.is_empty() && self.open_changes.undone_generation == Some(self.generation) {
            return false;
        }
        !self.completion_checks_satisfied()
    }
}
