<!-- markdownlint-disable MD013 -->

# vtcode-tui-runtime

[Root AGENTS.md](../../../AGENTS.md) | TUI/ANSI rendering stack extracted from `vtcode-core`: theming, markdown-to-ANSI, transcript presentation, inline-session protocol, and terminal setup.

## Conventions

- This crate is the TUI boundary: it depends on `vtcode-core`, never the reverse. Do not add a dependency from `vtcode-core` to `vtcode-ui` or a `tui` feature back to core.
- `vtcode-core` has no `ui`/`terminal_setup` module and no `tui` feature. Rendering types belong here; the slash catalog lives in `vtcode-skills::command_slash` and dependency-free helpers (fuzzy search, terminal detection) in `vtcode-commons`.
- Always compile with `cargo check --workspace` and `cargo check -p vtcode-core --no-default-features` (headless consumers must stay UI-free).
- Preserve the public paths `vtcode_tui_runtime::ui::*`, `::utils::ansi::*`, and `::terminal_setup::*`.
- Host-driven desktop sessions use `AnsiRenderer::with_inline_ui_silent`; keep lifecycle-event rendering authoritative, preserve interactions/diagnostics, and suppress line/markdown/stdout work. See [message protocol](../../../docs/development/ui-message-protocol.md).
- Compact activity metadata describes what calls did, not hidden output size; full output stays in the review capture and status suffixes remain inline.
- Terminal icon artwork ships in `assets/` and is included directly by `include_bytes!`; no build script or `OUT_DIR` indirection.
