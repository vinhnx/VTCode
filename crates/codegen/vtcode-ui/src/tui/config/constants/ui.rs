// Shared config defaults retain their existing TUI import paths.
pub use vtcode_config::constants::ui::{DEFAULT_INLINE_VIEWPORT_ROWS, MODAL_INSTRUCTIONS_BULLET, MODAL_MIN_HEIGHT};

pub const DEFAULT_REASONING_VISIBLE: bool = vtcode_config::constants::ui::DEFAULT_REASONING_VISIBLE;
pub const INLINE_HEADER_HEIGHT: u16 = 3;
pub const INLINE_INPUT_PADDING_HORIZONTAL: u16 = 1;
pub const INLINE_INPUT_PADDING_VERTICAL: u16 = 1;
pub const INLINE_INPUT_STATUS_HEIGHT: u16 = 1;
pub const INLINE_INPUT_MAX_LINES: usize = 10;
pub const INLINE_TRANSCRIPT_BOTTOM_PADDING: u16 = 3;
pub(crate) const INLINE_TRANSCRIPT_WIDE_GUTTER_MIN_WIDTH: u16 = 120;
pub(crate) const INLINE_TRANSCRIPT_STANDARD_GUTTER_MIN_WIDTH: u16 = 60;
pub(crate) const INLINE_TRANSCRIPT_WIDE_GUTTER_COLUMNS: u16 = 2;
pub(crate) const INLINE_TRANSCRIPT_STANDARD_GUTTER_COLUMNS: u16 = 1;

/// Effective transcript bottom padding rows for a viewport, clamped so at
/// least one content row stays visible. Single source of truth for the four
/// transcript scroll-metric sites (widget, state, two click handlers).
#[inline]
pub fn effective_transcript_bottom_padding(viewport_rows: usize) -> usize {
    usize::from(INLINE_TRANSCRIPT_BOTTOM_PADDING).min(viewport_rows.saturating_sub(1))
}
pub const INLINE_PREVIEW_ELLIPSIS: &str = crate::design::constants::INLINE_PREVIEW_ELLIPSIS;
pub const INLINE_PASTE_COLLAPSE_LINE_THRESHOLD: usize = 10;
/// Collapse the composer when pasted/typed text reaches this char count,
/// even when the line count stays below the paste threshold (e.g. minified
/// JSON, base64 image data, long single-line file-token lists).
pub const INLINE_INPUT_COMPACT_CHAR_THRESHOLD: usize = 1000;
/// Collapse the composer when this many image tokens/attachments are present
/// (`[Image #N]`, `data:image/…`, or image file paths).
pub const INLINE_INPUT_COMPACT_IMAGE_THRESHOLD: usize = 3;
/// Collapse the composer when this many `@file` reference tokens are present.
pub const INLINE_INPUT_COMPACT_FILE_TOKEN_THRESHOLD: usize = 5;
/// Head/tail snippet sizes for the generic large-input summary preview.
pub const INLINE_INPUT_COMPACT_PREVIEW_HEAD_CHARS: usize = 120;
pub const INLINE_INPUT_COMPACT_PREVIEW_TAIL_CHARS: usize = 120;
pub const INLINE_JSON_TAIL_LINES: usize = 30;
pub const INLINE_JSON_COLLAPSE_LINE_THRESHOLD: usize = 200;
pub const HEADER_HIGHLIGHT_PREVIEW_MAX_CHARS: usize = 48;
pub const INLINE_AGENT_MESSAGE_LEFT_PADDING: &str = "";
/// Agent message prefix — intentionally empty so assistant prose starts at
/// column 0 with no bullet gap. Tool headers keep their own `• ` markers.
pub const INLINE_AGENT_QUOTE_PREFIX: &str = "";
pub const INLINE_USER_MESSAGE_DIVIDER_SYMBOL: &str = "─";

/// Left gutter before tool summary headers (`• Ran`, `• Search code`, …).
pub const INLINE_TOOL_HEADER_GUTTER: &str = "";
/// Continuation indent for wrapped tool headers — hanging indent for bullet width (`• ` = 2).
pub const INLINE_TOOL_HEADER_CONTINUATION: &str = "  ";
/// Left gutter before tool detail rows (`└ Path:`, `└ Result types:`).
pub const INLINE_TOOL_DETAIL_GUTTER: &str = "";
/// Continuation indent for wrapped detail rows (aligned with tree prefix `  └ ` = 4).
pub const INLINE_TOOL_DETAIL_CONTINUATION: &str = "    ";
/// Base gutter for PTY body blocks.
pub const INLINE_PTY_BODY_GUTTER: &str = "";

/// Maximum number of message lines kept in the TUI transcript before
/// eviction begins. Older lines are dropped in chunks to amortize cost.
pub const TUI_TRANSCRIPT_MAX_MSGS: usize = 5000;
/// Number of oldest message lines removed per eviction pass.
pub const TUI_TRANSCRIPT_EVICT_CHUNK: usize = 1000;

/// Maximum full PTY/tool capture lines retained per `ToolOutputBlock` for the
/// review overlay. Older capture lines are dropped from the head so a flood
/// cannot grow without bound; the live transcript is already capped separately.
pub const TUI_TOOL_OUTPUT_CAPTURE_MAX_LINES: usize = 20_000;
/// Maximum capture lines retained over all blocks. This is the memory bound, so
/// a two-line read costs little of it and cannot displace a long build log.
pub const TUI_TOOL_OUTPUT_TOTAL_MAX_LINES: usize = 64 * TUI_TOOL_OUTPUT_CAPTURE_MAX_LINES;
/// Maximum number of retained full tool/PTY capture blocks.
pub const TUI_TOOL_OUTPUT_BLOCKS_MAX: usize = 512;
/// Blocks of older history that Transcript Review measures per frame. Counted
/// in work rather than time so a frame costs the same on every run.
pub const TUI_REVIEW_MEASURE_BATCH_BLOCKS: usize = 256;
/// Source bytes after which a Transcript Review measuring batch stops.
pub const TUI_REVIEW_MEASURE_BATCH_BYTES: usize = 1024 * 1024;
/// Maximum compact-activity rows retained (FIFO).
pub const TUI_COMPACT_ACTIVITY_MAX_ENTRIES: usize = 512;
/// Maximum UTF-8 bytes retained for a collapsed paste's expand payload. Larger
/// pastes keep a tail so review/expand stays bounded under paste floods.
pub const TUI_COLLAPSED_PASTE_MAX_BYTES: usize = 256 * 1024;

pub const INLINE_BLOCK_HORIZONTAL: &str = "─";
pub const MODAL_LIST_HIGHLIGHT_SYMBOL: &str = "┃";
pub const MODAL_LIST_HIGHLIGHT_FULL: &str = "┃ ";
/// Prefix for the synthetic `..` row that ascends one directory. Row kind
/// glyphs (`▸` dir, `▧` image, `⚙` executable) come from `FileKind::glyph`.
pub const INLINE_FILE_PICKER_PARENT_PREFIX: &str = "↑ ";
pub const INLINE_LIST_PANEL_MIN_HEIGHT: u16 = 8;
pub const INLINE_LIST_SCROLL_PADDING: u16 = 1;
pub const INLINE_LIST_MAX_ROWS: usize = 10;
pub const INLINE_LIST_MAX_ROWS_MULTILINE: usize = 20;
pub const MODAL_LIST_SUMMARY_SEPARATOR: &str = vtcode_config::constants::ui::META_BULLET_SEPARATOR;
pub const MODAL_LIST_SUMMARY_NO_MATCHES: &str = "No matches";
pub const MODAL_LIST_SUMMARY_RESET_HINT: &str = "Press Esc to reset";
pub const MODAL_LIST_NO_RESULTS_MESSAGE: &str = "No matching options";
/// Opens a user message in the transcript. The no-break space sets this gutter
/// apart from typed text, so copying can drop it without touching a real `> `.
pub const USER_MESSAGE_MARKER: &str = ">\u{a0}";
/// Gutter under [`USER_MESSAGE_MARKER`] for the rest of the message.
pub const USER_MESSAGE_CONTINUATION: &str = "\u{a0}\u{a0}";
/// Longest assistant prose row, in columns; code and tables are exempt.
pub const PROSE_MAX_WIDTH: usize = 120;
/// Between the parts of the one-line header.
pub const HEADER_COMPACT_SEPARATOR: &str = " · ";
pub const HEADER_VERSION_PREFIX: &str = vtcode_config::constants::ui::HEADER_VERSION_PREFIX;
pub const HEADER_VERSION_LEFT_DELIMITER: &str = "(";
pub const HEADER_VERSION_RIGHT_DELIMITER: &str = ")";
pub const HEADER_PRIMARY_SEPARATOR: &str = " | ";
pub const HEADER_SECONDARY_SEPARATOR: &str = " | ";
pub const HEADER_PROVIDER_PREFIX: &str = "Provider: ";
pub const HEADER_MODEL_PREFIX: &str = "Model: ";
pub const HEADER_SERVICE_TIER_PREFIX: &str = vtcode_config::constants::ui::HEADER_SERVICE_TIER_PREFIX;
pub const HEADER_COMPUTER_USE_PREFIX: &str = vtcode_config::constants::ui::HEADER_COMPUTER_USE_PREFIX;
pub const HEADER_REASONING_PREFIX: &str = "";
pub const HEADER_GIT_PREFIX: &str = "git: ";
pub const HEADER_GIT_CLEAN_SUFFIX: &str = "✓";
pub const HEADER_GIT_DIRTY_SUFFIX: &str = "*";
pub const HEADER_UNKNOWN_PLACEHOLDER: &str = vtcode_config::constants::ui::HEADER_UNKNOWN_PLACEHOLDER;
pub const HEADER_META_SEPARATOR: &str = "   ";
pub const PLAN_BLOCK_TITLE: &str = "TODOs";
pub const PLAN_STATUS_EMPTY: &str = "No TODOs";

// TUI tick rates are event-driven with on-demand animation ticks.
// Input, commands (new messages), and crossterm events render immediately
// without waiting for a tick (`render_if_dirty` runs in the same wakeup);
// ticks exist only for animations (spinner 80ms, shimmer 33ms, drag 50ms)
// and transient expiry cleanup (scroll-steady 250ms, copy notification 2s).
/// Tick rate (Hz) while interacting or animating — 60Hz matches display vsync
/// for smooth scrolling and keeps input-to-draw under a single frame.
pub const TUI_ACTIVE_TICK_RATE_HZ: f64 = 60.0;
/// Upkeep rate (Hz) when idle with nothing pending — safety net only for
/// missed expiries or races. A truly idle loop blocks on input/commands and
/// wakes immediately on events or new messages instead of polling.
pub const TUI_IDLE_TICK_RATE_HZ: f64 = 4.0;
/// Duration (ms) to remain at the active rate after last input or animation
/// need. Animations (`needs_animation_tick`) extend active mode independently,
/// so this window only needs to cover scroll momentum and cursor-steady (250ms).
pub const TUI_ACTIVE_TIMEOUT_MS: u64 = 500;
/// Shimmer frame interval in milliseconds
pub const TUI_SHIMMER_FRAME_INTERVAL_MS: u64 = 33;
/// Shimmer sweep duration in milliseconds
pub const TUI_SHIMMER_SWEEP_DURATION_MS: u64 = 2000;
/// Thinking-spinner frame interval in milliseconds: 10 Braille frames at
/// 80ms give an 800ms revolution — brisk but still readable. Each
/// advance requests a redraw through the shared animation tick.
pub const TUI_THINKING_SPINNER_FRAME_INTERVAL_MS: u64 = 80;
// Animation-cadence ratchet: frame intervals must be positive, and the
// shimmer interval must sit below its sweep so the phase step is nonzero
// (a zero step freezes the shimmer; see `ShimmerState`).
const _: () = assert!(TUI_THINKING_SPINNER_FRAME_INTERVAL_MS > 0);
const _: () = assert!(TUI_SHIMMER_FRAME_INTERVAL_MS > 0);
const _: () = assert!(
    TUI_SHIMMER_FRAME_INTERVAL_MS < TUI_SHIMMER_SWEEP_DURATION_MS,
    "shimmer phase step must be a proper fraction of the sweep"
);
/// Keep cursor steady for this duration after scroll events
pub const TUI_SCROLL_CURSOR_STEADY_MS: u64 = 250;

/// Minimum delay between auto-scroll steps while dragging at a transcript edge
pub const DRAG_AUTO_SCROLL_INTERVAL_MS: u64 = 50;
/// Rows revealed per auto-scroll step
pub const DRAG_AUTO_SCROLL_STEP_LINES: usize = 2;

// Viewport size limits to prevent pathological CPU usage with huge terminals
// (e.g., 2000+ columns causes 100% CPU without these guards)
// See: <https://github.com/anthropics/claude-code/issues/21567>
/// Maximum effective viewport width (columns) for rendering
pub const TUI_MAX_VIEWPORT_WIDTH: u16 = 500;
/// Maximum effective viewport height (rows) for rendering
pub const TUI_MAX_VIEWPORT_HEIGHT: u16 = 200;

// Theme and color constants
pub const THEME_MIN_CONTRAST_RATIO: f32 = 4.5;
pub const THEME_INPUT_BACKGROUND_MIX_RATIO: f32 = 0.08;

// UI Color constants
pub const THEME_MIX_RATIO_MIN: f32 = 0.0;
pub const THEME_MIX_RATIO_MAX: f32 = 1.0;
pub const THEME_BLEND_CLAMP_MIN: f32 = 0.0;
pub const THEME_BLEND_CLAMP_MAX: f32 = 255.0;

// WCAG contrast algorithm constants
/// How far muted text recedes from the text color toward the background.
pub const THEME_MUTED_TEXT_RECEDE_RATIO: f32 = 0.4;
/// How far rules and borders recede: past muted text, so content leads.
pub const THEME_RULE_RECEDE_RATIO: f32 = 0.7;
/// Rules carry no information, so they only have to stay visible.
pub const THEME_RULE_MIN_CONTRAST_RATIO: f32 = 1.6;

// === Safe ANSI Color Palette ===
// Based on terminal color portability research: <https://blog.xoria.org/terminal-colors/>
// These 11 colors are safe across Basic (light/dark), Tango, and Solarized themes.
// Colors NOT in this list have visibility issues in common terminal configurations.

// Safe ANSI color indices (standard 0-15 palette)
// These colors are portable across common terminal themes.

pub const SAFE_ANSI_BRIGHT_CYAN: u8 = 14;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_transcript_bottom_padding_clamps_to_viewport() {
        assert_eq!(effective_transcript_bottom_padding(0), 0);
        assert_eq!(effective_transcript_bottom_padding(1), 0);
        assert_eq!(effective_transcript_bottom_padding(2), 1);
        assert_eq!(effective_transcript_bottom_padding(100), usize::from(INLINE_TRANSCRIPT_BOTTOM_PADDING));
    }

    #[test]
    fn transcript_bottom_padding_is_three_rows_and_matches_config_mirror() {
        assert_eq!(INLINE_TRANSCRIPT_BOTTOM_PADDING, 3);
        assert_eq!(
            INLINE_TRANSCRIPT_BOTTOM_PADDING,
            vtcode_config::constants::ui::INLINE_TRANSCRIPT_BOTTOM_PADDING,
            "the vtcode-config mirror must not drift from the live TUI value"
        );
    }

    /// Ratchet for the instant-launch placeholder: the header fallback and the
    /// shell default must match the canonical product name. `vtcode-commons`
    /// cannot depend on `vtcode-config`, so this test (in a crate that sees
    /// both) guards against future divergence.
    #[test]
    fn header_placeholder_app_name_matches_product() {
        let display_name = vtcode_config::constants::app::DISPLAY_NAME;
        assert_eq!(HEADER_VERSION_PREFIX, display_name);
        assert_eq!(HEADER_VERSION_PREFIX, vtcode_config::constants::ui::HEADER_VERSION_PREFIX);
        assert_eq!(crate::tui::core_tui::types::InlineHeaderContext::default().app_name, display_name);
    }
}
