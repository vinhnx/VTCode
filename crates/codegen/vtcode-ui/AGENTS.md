<!-- markdownlint-disable MD013 -->
# vtcode-ui

[Root AGENTS.md](../../../AGENTS.md) | Unified UI crate (design system, theme registry, TUI framework), consolidated from `vtcode-design` and `vtcode-theme`.

## Rules

- Built-in themes must meet WCAG AA 4.5:1 for foreground and every accent against background; validate with `cargo nextest run -p vtcode-ui -E 'test(theme)'`.
- Style bridging lives only in `design/color.rs` and `design/style.rs`, and downstream code uses the `tui/core_tui/style.rs` wrappers, so never fork new converters.
- Border chrome comes from `vtcode_commons::terminal_capabilities`; never hard-code a `BorderType`.
- Fuzzy matching primitives belong to `vtcode-commons::search` and are only re-exported here, so never fork the matcher.
- Values `vtcode-config` reads live there and are re-exported, while TUI-only knobs stay in `tui/config/constants/`; never redeclare a config-owned name locally or leave a shadowed config copy.
- `UpdateProgress` is presentation-only: runtime guards own accepted operations, the progress row stays out of history/exports/selection, and keyboard/paste handlers must not invent unowned progress.
- `ActivityState` is the authoritative busy/idle signal, and background activity may drive the shimmer but must never set `is_running_activity`.
- Panic reports: redact before `0600` writes under `<state>/crash-reports`; 7d retention; never persist raw reports.
- Every transcript append path captures `current_max_scroll_offset` then calls `adjust_scroll_after_change`, and batching stays in `append_inline` because per-chunk reflow dominates runtime.
- `transcript_area` is the source of truth for scroll metrics and hit-testing, and modal list hit-testing must use `modal::visible_index_at_row` with the same inputs render used.
- Clickable hints go through the per-frame registry in `session/cta/`: register only painted cells, call `occlude` for anything drawn on top, and run clicks through the same dispatch as the key. Hover paints over the finished frame, never into a cache.
- Terminal restore is tracked only after a successful mutation, and render/finalize writes share the terminal-operation lock so no frame reaches main scrollback after restoration.

## Gotchas

- `crossterm` is a maintained fork at `patches/crossterm` that adds `Event::ColorSchemeReport`, `Event::VisibilityReport`, and `Event::Clipboard5522Response` (framing only; `Clipboard5522Response` events are dropped by the session, while the shared packet parsing lives in `vtcode-commons::clipboard_5522`); re-apply the patch when upgrading and treat it as workspace code under `-D warnings`.
- Terminal visibility is fail-visible: while a `CSI ? 999 ; 2 n` report says hidden, the drive loop skips draws (dirty flag preserved) and animation ticks; hidden-to-visible transitions force a repaint.
- Modal painting must check `has_active_overlay()` before clearing the frame, otherwise only stale modal hit areas are cleared.
- `Blocked` is quiescent despite its status text, so it must not start spinners or block slash commands.
- Floating overlays own mouse input only inside `modal_list_area`; wheel events outside must pass through so long transcripts stay scrollable.
- Masked wizard steps hide previews and keep pasted whitespace for validation.
- `AppSession` is the only event router; its key and submit paths are `app/session/events/{key_actions,submit}.rs`.
- Second Ctrl+C emits `InlineEvent::Exit` without `request_exit()`: the runloop quit guard owns the decision (Stay keeps the UI alive); only host Shutdown/disconnect/restore-claimed paths latch UI exit.
- `take_submitted_input` re-follows the tail even when it returns `None`, so never rely on scroll surviving a take.
- Plain Enter reconciles a scrolled viewport before submit/PTY jobs routing; the bottom jump hint names `Enter`, while `Ctrl+End` remains the rebindable explicit jump action.
- Terminal-title config arrives through `SessionOptions` at startup and `SetTerminalTitle*` later; status words match only the start of a live status; title updates emit explicit `OSC 1` + `OSC 2`, and canonical teardown must clear both.
- New `InlineCommand` variants need an arm in `AppSession::handle_command`, or in the core `Session::handle_command` (which lists app-only variants in one returning arm), plus both test-helper name matches; the desktop pump ignores unknown variants.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-ui.md) — read the section for the subsystem you change before editing it.
