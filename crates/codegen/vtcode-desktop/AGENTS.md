<!-- markdownlint-disable MD013 -->
# vtcode-desktop

[Root AGENTS.md](../../../AGENTS.md) | macOS-only (Apple silicon) GPUI Kit desktop app.

## Rules

- Every theme meets WCAG AA 4.5:1 for foreground and every accent against background (filled labels: softened `#171C26`/`#CCCCCC`; ring token transparent; `every_theme_*` tests + `cargo nextest run -p vtcode-ui -E 'test(theme)'`).
- Use theme tokens by semantic role only — never hex/`rgb()`/`hsla()` outside `themes/`, never meaning by color alone; verify light and dark without assuming polarity.
- All user-facing strings go through `rust_i18n::t!` across all 20 locales; new strings stay English literals unless every locale gets full translations.
- Every action is keyboard-reachable (no focus-ring borders by policy; the caret carries focus visibility); overlays dismiss through `dismiss_overlay`, bind Escape on the topmost surface, and restore focus.
- Destructive actions use a native `Delete "Name"?` confirm enforced server-side; Full-access consent uses the checkbox-gated in-app modal with a one-shot attestation.
- Views stay free of service/runtime logic; thin response routers delegate to `apply_*`/`fail_*` beside each feature's request builders.
- Transcript titles/details/labels delegate to `vtcode-commons::tool_headlines`; categories, collapse, renderers stay local — never mirror.
- `effective_sidebar_width` caps docked navigation at 50% of the viewport; compact hover/focus peeks float at up to 90% without changing the saved preference or conversation width.
- UI geometry follows [Desktop design system](../../../docs/development/desktop-design-system.md): use `themes/layout.rs` tokens, keep one type size per header, and never shrink a row button to shrink an icon.
- A control that leads into the side pane opens a `PaneTarget` through `pane_link`; whether it looks selected is derived, never stored.
- Conversation text is untrusted: code-block Run types into the terminal and never submits; file links resolve inside the workspace on click.
- No I/O or unbounded loops in render; memoize projections per revision, page long lists, run blocking work via `background_spawn`.
- Process launches stay behind a fixed-argv `std::process::Command` boundary (`/usr/bin/open` in `files/launch.rs` and `view/licenses.rs`; backend spawns use fixed args in `transport.rs`), except the user's own login shell, a PTY in `terminal_process.rs`; URL opens use GPUI's `cx.open_url`. The app bundle must never declare `NSIsTouchNative`.
- Browser pages load only behind all guards (`browser/engine.rs`); parse addresses with `PageUrl`. An agent may touch the page only through `web_control`, which checks turn, control id, and origin before every event and waits for the page after it. [Guide](../../../docs/development/desktop-browser.md).
- Each open thread has its own service; `view/thread_lanes.rs` swaps per-thread view state. A new per-thread `DesktopView` field must join `ThreadLane` and `swap_lane`; a window request with a pending flag must join `thread_lanes/owed.rs`. Only closing a running thread uses running-confirm; every `running = false` writer must drain or drop the armed wait. [Notes](../../../docs/development/maintainer-notes/vtcode-desktop.md).
- App quit (menu/Cmd+Q/Dock) and terminating window close route through quit-confirm (`session/quit-assessment`); hide-to-menu-bar close is never a quit, and cached subagent notifications never answer the check.

## Gotchas

- Non-default icons must join `ExtraIcons` in `assets.rs` (blank, no headless failure); a source-scan test rejects unregistered `IconName::`.
- Composer popups mount at the composer panel, never inside a trigger pill subtree (focus traps detach); they anchor to `composer_trigger_pill` bounds via `anchored().attach` (Kit `open` is paint-free).
- Keep the window interactive during startup. The `INITIALIZE` request gates backend actions and drives inline connection status.
- `app_owns_titlebar_drag` disables all native drag (zen needs its own drag strip); headless `start_window_move` is unimplemented (guard `#[cfg(not(test))]`).
- `.test_support()` must precede `.track_focus()` or headless `focused()` panics; `on_next_frame` never runs headless.
- Native frame/input latency uses the default-off `frame-metrics` feature plus `VTCODE_DESKTOP_FRAME_METRICS=1`; GPUI owns the histograms and the desktop workflow logs `desktop frame metrics window` snapshots. Keep the profiler feature out of default builds.
- `process_drained_event` runs `notify_*` hooks before `handle_backend_event`; hooks read state the handler clears, so never reorder them.
- GPUI content can cover a `NativeView`, and the native view is hidden when it is not painted; paint it once per frame. WebKit does not run under `cfg(test)`, so check page work in the real app.
- Never rebuild rio-vt palettes per frame (uncached regex) or rescan installed fonts (each scan enumerates every font descriptor); tables are statics, rows virtualize, custom buttons fix height, and the Appearance font row reads the family `apply_typography` resolved (`appearance_font_row` counts scans).
- Transcript rows share one title spine (`themes/layout.rs` tokens); never retier one row alone. Plan rail, themes, dismiss guards, login, handoff, ceilings: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-desktop.md#gotchas).

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-desktop.md) — read the relevant section (button roles for UI changes)
