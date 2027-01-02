//! Compaction checkpoint: writes compaction summaries to persistent artifacts.
//!
//! Following the context engineering principle: "the summary should be written
//! into a persistent artifact, such as progress.md, so that later sessions can
//! read it." This module ensures that when compaction happens, the summary is
//! written to `.vtcode/tasks/progress.md` and `.vtcode/tasks/compaction_summary.md` so
//! that later sessions can orient from these artifacts.
//!
//! This bridges the gap between compaction (which compresses conversation history)
//! and the orient phase (which reads external artifacts at session start).

use std::path::Path;

use anyhow::Context;
use tracing::warn;

use crate::compaction::memory_envelope::SessionMemoryEnvelope;
use crate::core::agent::harness_artifacts::{COMPACTION_SUMMARY_PATH, PROGRESS_SUMMARY_PATH};

/// Write compaction summary to persistent artifacts for later sessions.
///
/// This is called after compaction completes to ensure the summary survives
/// across sessions. It writes to:
/// - [`PROGRESS_SUMMARY_PATH`] - human-readable progress summary
/// - [`COMPACTION_SUMMARY_PATH`] - detailed compaction summary
pub(crate) fn write_compaction_checkpoint(workspace_root: &Path, envelope: &SessionMemoryEnvelope) {
    let progress_path = workspace_root.join(PROGRESS_SUMMARY_PATH);
    let summary_path = workspace_root.join(COMPACTION_SUMMARY_PATH);
    for dir in [&progress_path, &summary_path].into_iter().filter_map(|path| path.parent()) {
        if let Err(e) = std::fs::create_dir_all(dir) {
            warn!(path = %dir.display(), error = %e, "failed to create checkpoint dir");
            return;
        }
    }

    // Write progress.md with the compaction summary
    let progress_content = format!(
        "# Session Progress\n\n\
         **Session:** {}\n\
         **Generated:** {}\n\n\
         ## Summary\n{}\n\n\
         ## Objective\n{}\n\n\
         ## Key Facts\n{}\n\n\
         ## Touched Files\n{}\n",
        envelope.session_id,
        envelope.generated_at,
        envelope.summary.trim(),
        envelope.objective.as_deref().unwrap_or("(not set)"),
        if envelope.grounded_facts.is_empty() {
            "(none)".to_string()
        } else {
            envelope
                .grounded_facts
                .iter()
                .map(|f| format!("- {}", f.fact))
                .collect::<Vec<_>>()
                .join("\n")
        },
        if envelope.touched_files.is_empty() {
            "(none)".to_string()
        } else {
            envelope
                .touched_files
                .iter()
                .map(|f| format!("- {f}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
    );
    if let Err(e) = std::fs::write(&progress_path, progress_content) {
        warn!(path = %progress_path.display(), error = %e, "failed to write progress checkpoint");
    }

    // Write compaction_summary.md with the full summary
    let summary_content = format!(
        "# Compaction Summary\n\n\
         **Session:** {}\n\
         **Generated:** {}\n\n\
         ## Full Summary\n{}\n\n\
         ## Constraints\n{}\n\n\
         ## Open Questions\n{}\n\n\
         ## Verification TODO\n{}\n",
        envelope.session_id,
        envelope.generated_at,
        envelope.summary.trim(),
        if envelope.constraints.is_empty() {
            "(none)".to_string()
        } else {
            envelope
                .constraints
                .iter()
                .map(|c| format!("- {c}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        if envelope.open_questions.is_empty() {
            "(none)".to_string()
        } else {
            envelope
                .open_questions
                .iter()
                .map(|q| format!("- {q}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        if envelope.verification_todo.is_empty() {
            "(none)".to_string()
        } else {
            envelope
                .verification_todo
                .iter()
                .map(|t| format!("- {t}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
    );
    if let Err(e) = std::fs::write(&summary_path, summary_content) {
        warn!(path = %summary_path.display(), error = %e, "failed to write compaction summary");
    }
}

/// Async adapter for compaction callers running on Tokio workers.
pub(crate) async fn write_compaction_checkpoint_async(workspace_root: &Path, envelope: &SessionMemoryEnvelope) {
    let workspace_root = workspace_root.to_path_buf();
    let envelope = envelope.clone();
    if let Err(error) = tokio::task::spawn_blocking(move || write_compaction_checkpoint(&workspace_root, &envelope))
        .await
        .context("Compaction checkpoint task panicked")
    {
        warn!(error = %error, "failed to persist compaction checkpoint");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_stay_inside_the_vtcode_directory() {
        let workspace = tempfile::tempdir().expect("workspace");
        let envelope = SessionMemoryEnvelope {
            session_id: "s1".to_string(),
            summary: "parser rewritten".to_string(),
            ..SessionMemoryEnvelope::default()
        };

        write_compaction_checkpoint(workspace.path(), &envelope);

        for name in ["progress.md", "compaction_summary.md"] {
            let content = std::fs::read_to_string(workspace.path().join(".vtcode/tasks").join(name)).expect(name);
            assert!(content.contains("parser rewritten"), "{name}: {content}");
        }
        let entries: Vec<_> = std::fs::read_dir(workspace.path())
            .expect("workspace entries")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(entries, [".vtcode"], "a checkpoint must not add files to the user's project");
    }
}
