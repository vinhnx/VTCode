use std::path::PathBuf;

use thiserror::Error;

/// Errors produced while parsing or applying agent patches.
#[derive(Debug, Error)]
pub enum PatchError {
    #[error("cannot parse empty patch input")]
    EmptyInput,

    #[error("patch does not contain any operations")]
    NoOperations,

    #[error("invalid patch format: {0}")]
    InvalidFormat(String),

    #[error("invalid patch hunk on line {line}: {message}")]
    InvalidHunk { line: usize, message: String },

    #[error("invalid patch operation for '{path}': {reason}")]
    InvalidOperation { path: String, reason: String },

    #[error(
        "patch chunks for '{path}' match overlapping file ranges. Fix: disambiguate the @@ context lines so each hunk targets a distinct range."
    )]
    OverlappingChunks { path: String },

    #[error(
        "patch target '{path}' already exists. Fix: use '*** Update File' to modify it, or choose a different path."
    )]
    TargetAlreadyExists { path: String },

    #[error("cannot apply a text diff to directory '{path}'. Fix: point the hunk at a file instead.")]
    NotAFile { path: String },

    #[error(
        "patch move destination '{path}' {reason}. Fix: choose a different '*** Move to:' path or remove the existing target."
    )]
    DestinationExists { path: String, reason: &'static str },

    #[error("invalid path for {operation}: {path} ({reason})")]
    InvalidPath {
        operation: &'static str,
        path: String,
        reason: String,
    },

    #[error("file '{path}' not found for update")]
    MissingFile { path: String },

    #[error(
        "failed to locate context '{context}' in '{path}'. Fix: Use read_file to get exact content, then copy the context lines precisely."
    )]
    ContextNotFound { path: String, context: String },

    #[error(
        "failed to locate expected lines in '{path}':\n{snippet}\n\nFix: Use complete current context/deletion lines; internal whitespace and full-line content must match. Use read_file first, then use those exact lines in your patch."
    )]
    SegmentNotFound { path: String, snippet: String },

    #[error(
        "patch context in '{path}' matches redacted source; repeated reads show the same redaction. Split the edit around the hidden line when possible. Editing the hidden line requires user assistance."
    )]
    RedactedContext { path: String },

    #[error(
        "semantic patch anchor '{anchor}' for '{path}' could not be resolved safely: {reason}\n\nFix: Use a more specific @@ anchor such as a function/class name, or copy exact context lines from read_file."
    )]
    SemanticResolutionFailed {
        path: String,
        anchor: String,
        reason: String,
    },

    #[error(
        "semantic patch anchor '{anchor}' for '{path}' matched {candidate_count} possible locations. Use a more specific @@ anchor or smaller hunk."
    )]
    SemanticAmbiguous {
        path: String,
        anchor: String,
        candidate_count: usize,
    },

    #[error("I/O error while {action} '{path}': {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to generate temporary path for '{path}': {source}")]
    TempPath {
        path: PathBuf,
        #[source]
        source: std::time::SystemTimeError,
    },

    #[error("failed to rollback patch after error ({original}): {rollback}")]
    Recovery {
        original: Box<PatchError>,
        #[source]
        rollback: Box<PatchError>,
    },

    #[error("{original}")]
    RolledBack {
        #[source]
        original: Box<PatchError>,
    },
}

impl PatchError {
    /// A redaction mismatch never contains the underlying source text.
    pub(crate) fn redacted_context_path(&self) -> Option<&str> {
        match self {
            Self::RedactedContext { path } => Some(path),
            Self::RolledBack { original } => original.redacted_context_path(),
            _ => None,
        }
    }

    /// Only exact text/context failures qualify for a fresh recovery read.
    pub(crate) fn context_mismatch(&self) -> Option<(&str, &str)> {
        match self {
            Self::ContextNotFound { path, context } => Some((path, context)),
            Self::SegmentNotFound { path, snippet } => Some((path, snippet)),
            Self::RolledBack { original } => original.context_mismatch(),
            // A failed rollback requires resolving partial state first.
            _ => None,
        }
    }
}
