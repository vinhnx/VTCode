use std::io;

use anstream::AutoStream;

use vtcode_commons::ansi_capabilities::AnsiCapabilities;
use vtcode_commons::ui_protocol::ToolOutputId;
use vtcode_config::loader::SyntaxHighlightingConfig;

pub use crate::utils::message_style::MessageStyle;

mod compact;
mod core;
mod display_mode;
mod json_payload;
mod links;
mod markdown;
mod output;
mod sink;
mod styles;

use sink::InlineSink;

pub use display_mode::SharedToolDisplayMode;
pub use links::apply_file_opener_config;
use links::{
    make_clickable_target, should_strip_inline_local_link_underline, terminal_table_content_width,
    transcript_table_frame_width,
};
use sink::{contains_markdown_fence, looks_like_diff};

/// Canonical diagnostic persistence callback installed by the runtime.
pub use vtcode_commons::diagnostics::DiagnosticSink;

/// Renderer with deferred output buffering
pub struct AnsiRenderer {
    writer: AutoStream<io::Stdout>,
    buffer: String,
    color: bool,
    sink: Option<InlineSink>,
    /// Host-driven session output is rendered from lifecycle events by the
    /// remote host. Keep interaction commands and diagnostic persistence, but
    /// suppress transcript line/markdown rendering and direct stdout writes so
    /// the host JSON-RPC stdout transport stays clean and streaming stays O(n).
    silent: bool,
    last_line_was_empty: bool,
    highlight_config: SyntaxHighlightingConfig,
    capabilities: AnsiCapabilities,
    reasoning_visible: bool,
    screen_reader_mode: bool,
    show_diagnostics_in_transcript: bool,
    show_message_timestamps: bool,
    /// A completed agent response rendered this turn. The single wall-clock
    /// footer is emitted at turn end so intermediate responses stay unstamped.
    pending_response_footer: bool,
    /// Defer the wall-clock footer to the turn boundary.
    ///
    /// Armed by [`AnsiRenderer::begin_turn_message_timestamp`] for the duration
    /// of a turn. Outside a turn (session-exit reprint, pre-turn prompt replies)
    /// responses stamp immediately, so out-of-turn callers never owe the
    /// renderer a flush to keep their clock.
    defer_turn_footer: bool,
    /// When the armed turn began, for the footer's elapsed half. Cleared with
    /// the footer itself at [`AnsiRenderer::finish_turn_message_timestamp`].
    turn_started_at: Option<std::time::Instant>,
    tool_display_mode: SharedToolDisplayMode,
    communication_style: vtcode_commons::ui_protocol::CommunicationStyle,
    diff_preview_mode: vtcode_commons::ui_protocol::DiffPreviewMode,
    compact_command_group: Option<compact::CompactGroup>,
    next_compact_group_id: u64,
    pending_tool_output_anchor: Option<ToolOutputId>,
    /// Capture id for the next exec-session expand notice. Set by the tool
    /// output handler after recording the complete session capture; consumed
    /// when the bounded body emits its `click to expand` row.
    session_expand_anchor: Option<ToolOutputId>,
    /// Force the next stream body onto the exec-session dim/expand path.
    /// Needed for `unified_exec` follow-ups: the tool name alone cannot tell a
    /// session poll from a command launch.
    session_body: bool,
    /// Active session poll/wait run: consecutive follow-ups for one session
    /// share a single header instead of one per round-trip (desktop parity).
    /// Cleared by any other header and at group boundaries.
    session_poll_run: Option<vtcode_commons::tool_headlines::SessionPollKey>,
    /// Follow-ups rendered in the active run (1 after the first header).
    poll_run_attempts: usize,
    /// Accumulated `waited_seconds` across the active run.
    poll_run_waited_secs: f64,
    /// Last follow-up hint printed within the active poll run, so an
    /// identical consecutive hint renders once instead of once per wait.
    last_poll_hint: Option<String>,
    /// A live PTY block was emitted for the current tool call. Session
    /// follow-ups use it as their body, so completion must not append a
    /// duplicate transcript block.
    live_stream_active: bool,
    diagnostic_sink: Option<DiagnosticSink>,
    diagnostic_history: std::collections::VecDeque<vtcode_commons::diagnostics::Diagnostic>,
}

#[cfg(test)]
mod tests;
