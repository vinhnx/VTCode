# Desktop terminal

Part of the [VT Code Desktop Workspace](desktop-workspace.md).

The side pane's Terminal tab runs one login shell per workspace. It is your shell, not an agent tool: the agent cannot
start it, type into it, or read it, and nothing it prints enters the runloop, the event stream, or `ThreadEvent`.

## Open and close

- `Cmd-J` shows the terminal ready for typing and returns to the composer. The View menu and the side pane's list open
  it too. The binding is configurable.
- The shell starts in the workspace, or in your home folder when no workspace is open.
- Hiding the pane or switching tabs keeps the shell and its running command. Closing the tab, changing workspace, or
  quitting ends the shell and its foreground process group. A background job that the shell disowned can survive.
- A tab restored at launch, or left open across a workspace change, starts nothing by itself. Choose **Start shell** or
  press `Cmd-J`.
- When the shell exits, its last screen stays with an offer to start a new one.

## Keys

While the grid has focus, every key without Command goes to the shell, including Escape, Tab, and Control chords that
the app uses elsewhere. A key the shell has no code for does nothing. Command chords stay with the app, and so do
their shifted variants. The terminal handles these itself:

| Keys | Action |
| --- | --- |
| `Cmd-V` | Paste |
| `Cmd-C` | Copy the selection |
| `Cmd-A` | Select the screen and its history |
| `Shift-PageUp`, `Shift-PageDown` | Scroll one page |
| `Shift-Home`, `Shift-End` | Go to the start or the end of the history |

Modifiers reach the shell: `Shift-Tab` goes back, `Option-Left` and `Option-Right` move by word, and other navigation
keys use the xterm form.

Drag to select, double-click for a word, triple-click for a line, and Shift-click to extend. The wheel scrolls the
history, or sends arrow keys while a full-screen program runs. The block cursor is drawn only while the grid has focus.

Colors follow the theme and text follows the Code font. Every run is placed by its column, and a wide character has
its own run, so columns stay aligned whatever the font draws. Combining marks are drawn with their base character.

An app opened from Finder inherits no locale. The shell then gets `LANG=en_US.UTF-8` (`C.UTF-8` outside macOS), and an
inherited `LC_ALL`, `LC_CTYPE`, or `LANG` is left alone.

Input methods that compose text, such as Vietnamese Telex, are not supported in the terminal.

## Security boundary

Output from the shell is untrusted.

- Clipboard requests from programs (OSC 52) are refused. Copy and paste happen only through your own keys.
- Titles, bells, and graphics are dropped. Replies to device queries go only to the PTY.
- Control characters are removed from pasted text, so a paste cannot end bracketed paste early or send Control-C. Line
  breaks are sent as Return, so a shell without bracketed paste runs each pasted line.
- The event queue, each drain, and the history (10,000 lines) are bounded.
- The shell inherits the desktop app's environment, as in any terminal app, and runs outside the agent sandbox. The app
  adds no service credentials to that environment.

## Files

Paths are relative to `crates/codegen/vtcode-desktop/src/desktop/`.

- `terminal_process.rs`: PTY spawn, reader, writer, exit, and process-group shutdown.
- `terminal_screen.rs`: the grid, selection, scrollback, and paste rules.
- `terminal_tab.rs`: one shell with its screen, and the theme palette.
- `view/terminal_pane_state.rs`, `view/side_pane/terminal.rs`: focus, key handling, the pump, sizing, and rendering.
- `themes/terminal.rs`: the light ANSI table.
