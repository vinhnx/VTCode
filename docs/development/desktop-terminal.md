<!-- markdownlint-disable MD013 -->

# Desktop Embedded Terminal Guide

The desktop app embeds one login-shell terminal per workspace in a bottom panel. It is a user shell, not an
agent tool: keystrokes go to your `$SHELL -l`, output renders in the panel, and nothing crosses into the agent
runloop, the harness event stream, or `ThreadEvent`.

## Open, close, resize

- Toggle: `Cmd-J` (fixed binding), the View menu, or Terminal in the navigation rail overflow menu.
  Settings → Connections offers a Run button that opens the panel and runs the session fork
  command for the selected thread.
- Dock position: Settings → Appearance → Terminal position docks the panel at the bottom
  (default), left, or right of the content. Side panels span the content height and resize
  by dragging their inner edge; the collapse chevron points outward per side. Grid rows and
  columns always follow the measured panel geometry.
  With no workspace open, the shell starts in your home directory. The panel keeps its session while
  the workspace is open; switching between workspaces closes the old session and its process group,
  while opening the first workspace keeps a home shell running.
- Resize: drag the panel edge (top for bottom, inner for sides), or focus the edge and use the arrow
  keys. Height persists per install (72–600px); side width persists too (240–640px). Grid rows
  recompute from the measured row height and columns from the laid-out panel width, so the shell
  always sees the true viewport size. The panel floats as a card on the window chrome with the
  workspace rhythm (12px gaps, shared spines); zen mode docks it flush.
- The header tab shows the shell's directory (`~` for home) with a close button; the chevron at the
  right collapses the panel. Both hide the panel without killing the session. A Terminal row in the
  Utilities pane opens the panel from the inspector. When a shell program reports
  [program status](https://www.superlogical.com/rex/docs/build/program-status) (OSC 7501),
  the tab also shows the most urgent record as an icon plus one line of its message.
  Finished records stay until new reports replace or clear them.

## Input and paste

- Typing, navigation keys, `F1`–`F12`, and an allowlisted `Ctrl` subset reach the shell. Application-cursor
  mode is honored for arrow keys.
- `Cmd-V` pastes through bracketed paste when the shell supports it. Large pastes are chunked so the PTY
  never drops bytes; normal typing is never paced.
- Mouse wheel scrolls history; inside full-screen apps (vim, less) the wheel becomes arrow keys instead.

## Selection and copy

- `Cmd-A` selects all scrollback plus the visible viewport (in full-screen apps, just the screen);
  `Cmd-C` copies the selection; bare `Escape` clears the selection (the shell still receives the key).
- The read-only command monitor (opened from a running command's terminal action) selects, copies,
  and scrolls exactly the same way. Typing or pasting while it is shown never reaches the shell
  behind it.
- Drag with the left button to select an arbitrary span, in either direction; a plain click clears the
  selection. Releasing outside the panel ends the drag without clearing. Double-click selects the
  word under the cursor (or the bracketed span on a bracket); triple-click selects the whole line.
  Shift-click extends the current selection from its anchor in either direction.
- Typing or pasting snaps a scrolled viewport back to live output.

## Scrollback

- 10,000 lines of history. `Shift-PageUp`/`Shift-PageDown` move a page, `Shift-Home`/`Shift-End` jump to
  top/live. Plain navigation keys always reach the shell.

## Type

- The terminal has dedicated font family and size settings under Settings → Appearance → Terminal.
  With no override it uses the effective Code font; the default size is 16px (the Code font is
  14px). Changes apply live to the grid, cell geometry, and mouse hit-testing without resizing
  transcript or diff text. A saved family that is no longer installed falls back to the Code font.
- Glyphs use GPUI's grayscale antialiasing (the macOS backend hard-disables subpixel rendering).
  The **Smooth text** switch writes the macOS `AppleFontSmoothing` application preference at
  launch (`2` on by default, `0` off); it affects every app surface, not just the terminal, and
  needs a restart because the framework caches the value on first paint. Reset appearance restores
  the on default.

## Colors

- Default foreground/background/caret follow the desktop theme; the 16 ANSI colors default to the
  fixed Ciapre colorscheme (WCAG AA 4.5:1 on the Ciapre ground).
- Settings → Appearance → Terminal colors is a swatch grid (ground plus red/green/blue dots per
  scheme): `Ciapre` (default), `Auto` (follow the desktop mode with Rio's dark table or a
  desktop-owned light table, AA on every built-in light theme), `Dark`, `Light`, or `Latte` (fixed
  Catppuccin Latte colorscheme, AA on the latte ground). The live session re-renders immediately;
  theme and contrast changes re-sync automatically. Ciapre is a dark-ground scheme: on light desktop
  themes the base text stays readable (it tracks the chrome) but SGR-colored output reads dim —
  switch to `Auto`, `Light`, or `Latte` there, as with `Dark`.
- Default-background cells render transparent, so the grid always matches the panel surface no matter
  how stale the palette is; only explicit SGR backgrounds (and inverse/cursor/selection swaps) paint.

## Security model

Child output is untrusted. The panel enforces an output-trust boundary:

- OSC-52 clipboard writes and reads are denied: programs cannot touch your clipboard. Copy/paste only
  happen through your explicit `Cmd-C`/`Cmd-V`.
- Titles, bells, and graphics events have no UI surface and are dropped. The shell-reported working
  directory (OSC 7) shows in the tab label after control characters are stripped, so hostile
  output cannot break the single-line layout.
- Device, size, and color queries are answered back to the PTY only, never to the UI.
- Program status (OSC 7501) is parsed on the interactive shell only. Support
  queries are answered to the PTY; reports fold into a bounded 64-record set
  (least-recently-updated eviction) that prompts, shell exit, and RIS retire
  per the protocol. Record text is untrusted child output: controls and bidi
  overrides are neutralized and length is capped before the header shows it.
  Read-only monitors never parse it.
- Drain batches are bounded (64 PTY events, 256 view events, 10k scrollback) so hostile output (bell
  floods, unbounded lines) degrades to dropped events, not hangs or unbounded memory.
- Closing the panel kills the shell's foreground process group and reaps the shell. Detached background
  groups the shell disowned may survive; this limitation is documented on `close()`.
- The shell inherits the desktop environment, like any terminal emulator, and runs outside the agent
  sandbox: the [command security model](command_security_model.md) gates agent-issued commands, not your
  keystrokes.

## Files

- `crates/codegen/vtcode-desktop/src/desktop/terminal_{process,screen,tab}.rs`: PTY spawn/drain,
  Rio grid wrapper, retained session; `terminal_program_status.rs` keeps the OSC 7501 record set.
- `crates/codegen/vtcode-desktop/src/desktop/view/terminal_panel.rs`: toggle, pump, rows, input,
  selection, wheel, palette sync.
- `crates/codegen/vtcode-desktop/src/desktop/preferences/terminal.rs`: height bounds, ANSI setting.
- `crates/codegen/vtcode-desktop/src/desktop/themes/terminal.rs`: fixed light ANSI table (hex lives
  under `themes/` by the desktop hard rule).
