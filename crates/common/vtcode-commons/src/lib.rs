#![allow(
    missing_docs,
    clippy::expect_used,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
//! Shared primitives and helper types reused across VT Code crates.
//!
//! This crate provides the foundational building blocks that both the core
//! agent library (`vtcode-core`) and the terminal UI (`vtcode-ui`) depend on.
//! Modules include ANSI processing, diff rendering, file traversal, color
//! policy, error classification, and shared protocol types.
//!
//! Items live here (rather than `vtcode-ui`) when they are consumed by
//! `vtcode-core` or the main binary -- keeping the dependency direction clean.
//!
//! See `docs/modules/vtcode_commons_reference.md` for ready-to-use adapters.

pub mod activity_summary;
pub mod ansi;
pub mod ansi_capabilities;
pub mod ansi_codes;
pub mod ascii;
pub mod async_utils;
pub mod at_pattern;
pub mod cached_style_parser;
pub mod cgp;
pub mod clipboard_5522;
pub mod color256_theme;
pub mod color_policy;
pub mod colors;
pub mod config_keys;
pub mod content_search;
pub mod diff;
pub mod diff_paths;
pub mod diff_preview;
pub mod diff_theme;
pub mod display_width;
pub mod editor;
pub mod env_lock;
pub mod error_category;
pub mod errors;
pub mod exclusions;
pub mod file_input;
pub mod formatting;
pub mod fs;
pub mod git_branch;
pub mod history_scope;
pub mod http;
pub mod http_body;
pub mod image;
pub mod interjection;
pub mod interner;
pub mod json_extract;
pub mod lexical;
pub mod line_blocks;
pub mod line_framing;
pub mod llm;
pub mod local_backends;
pub mod lr_map;
pub mod mcp_tool_names;
pub mod memory;
pub mod message_metadata;
pub mod message_timestamp;
pub mod misconfiguration;
pub mod modal_hints;
pub mod model_family;
pub mod network_guard;
pub mod owned_processes;
pub mod path_search;
pub mod paths;
pub mod preview;
pub mod process_exit;
pub mod program_resume;
pub mod program_status;
pub mod project;
pub mod prompt_history;
pub mod prompt_tokens;
pub mod provider;
pub mod reasoning;
pub mod reference;
pub mod retry;
pub mod runtime_diagnostics;
pub mod sanitizer;
pub mod search;
pub mod serde_helpers;
pub mod slug;
pub mod spawn_program;
#[doc(hidden)]
pub mod startup_trace;
pub mod stop_hints;
pub mod styling;
pub mod sync;
pub mod task_guard;
pub mod telemetry;
pub mod terminal_capabilities;
pub mod terminal_detection;
pub mod text_fence;
pub mod thread_safety;
pub mod tokens;
pub mod tool_headlines;
pub mod tool_intent;
pub mod tool_types;
pub mod trace_flush;
pub mod tracker_title;
pub mod tty;
pub mod ui_protocol;
pub mod unicode;
pub mod untrusted_xml;
pub mod utf8_stream;
pub mod utils;
pub mod validation;
pub mod verification_signal;
pub mod vtcode_paths;
pub mod vtcodegitignore;
pub mod walk;
pub mod workspace_snapshot;
pub use colors::{blend_colors, color_from_hex, style};
pub use editor::{
    EditorPoint, EditorTarget, normalize_editor_hash_fragment, parse_editor_target, resolve_editor_path,
    resolve_editor_target,
};
pub use error_category::{
    BackoffStrategy, ErrorCategory, RejectedCredentialSource, Retryability, SafeguardDenial, SafeguardKind,
    classify_anyhow_error, classify_error_message, is_context_capacity_error, is_context_capacity_message,
    is_retryable_llm_error_message,
};
pub use errors::{DisplayErrorFormatter, ErrorFormatter, ErrorReporter, MultiErrors, NoopErrorReporter};
pub use interjection::{
    EventQueue, FormattedInterjection, InterjectionBuffer, LARGE_PROMPT_THRESHOLD, PendingInterjection,
    drain_formatted, format_interjection, user_query,
};
pub use interner::{StringId, StringInterner};
pub use misconfiguration::{
    ConfigGuidance, MisconfigurationKind, detect_misconfiguration, detect_misconfiguration_in_anyhow,
    detect_misconfiguration_in_llm_error, is_misconfiguration,
};
pub use modal_hints::{
    APPROVAL_NAVIGATE_CANCEL, APPROVAL_NAVIGATE_DENY, APPROVAL_NAVIGATE_STOP, choose_handling_line, truncate_modal_text,
};
pub use paths::{
    PathExt, PathResolver, PathScope, StrPathExt, WorkspacePathDisplay, WorkspacePaths, canonicalize,
    canonicalize_async, file_name_from_path, is_safe_relative_path, normalize_ascii_identifier, resolve_workspace_path,
    safe_archive_relative_path, validate_no_escaping_symlink_ancestors, workspace_relative_display,
    workspace_relative_slash,
};
pub use project::{ProjectOverview, build_project_overview};
pub use reference::{MemoryErrorReporter, MemoryTelemetry, StaticWorkspacePaths};
pub use stop_hints::{STOP_HINT_COMPACT, STOP_HINT_INLINE, with_stop_hint};
pub use styling::{ColorPalette, DiffColorPalette, render_styled};
pub use task_guard::TaskGuard;
pub use telemetry::{NoopTelemetry, TelemetrySink};
pub use tokens::{
    CHARS_PER_TOKEN, estimate_tokens, format_token_count, heuristic_tokens_from_byte_len,
    heuristic_tokens_from_byte_len_u64, truncate_to_tokens,
};
pub use unicode::{UNICODE_MONITOR, UnicodeMonitor, UnicodeValidationContext};
pub use utf8_stream::Utf8StreamDecoder;
pub use validation::{EmptyCollectionError, NonEmptySlice, NonEmptyString, NonEmptyStringError, NonEmptyVec};
pub use vtcode_paths::{
    MigrationEntry, MigrationFailure, MigrationReport, MigrationSkip, MigrationSkipReason, VtCodePaths,
};

/// Canonical runtime diagnostic sanitization.
pub mod diagnostics;

#[cfg(test)]
mod stream_generative_tests;
