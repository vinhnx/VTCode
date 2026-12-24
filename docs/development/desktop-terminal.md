# Desktop terminal

Part of the [VT Code Desktop Workspace](desktop-workspace.md).

The side pane's Terminal tab runs one login shell per workspace. It is your shell, not an agent tool: the agent cannot
start it, type into it, or read it, and nothing it prints enters the runloop, the event stream, or `ThreadEvent`. Text
crosses between the conversation and the terminal only when you ask for it.

## Open and close

- `Cmd-J` shows the terminal ready for typing and returns to the composer. The View menu and the side pane's list open
  it too. The binding is configurable.
- The shell starts in the workspace, or in your home folder when no workspace is open.
- Hiding the pane or switching tabs keeps the shell and its running command. Closing the tab, changing workspace, or
  quitting ends the shell and its foreground process group. A background job that the shell disowned can survive.
- A tab restored at launch, or left open across a workspace change, starts nothing by itself. Choose **Start shell** or
  press `Cmd-J`.
- When the shell exits, its last screen stays with an offer to start a new one.

## Which shell

The terminal runs `pty.preferred_shell` when it names an installed program, else `$SHELL`, else `/bin/sh`.

- Only the system, user, and runtime configuration layers count. A workspace or project value is ignored, because opening
  a terminal must not run a program that a repository chose. A repository value that overrides yours also gives `$SHELL`.
- Give an absolute path or a bare name. A name is looked up in the absolute entries of `PATH`, then in the folder of
  `$SHELL` and the usual install folders, because an app opened from Finder inherits only the system folders.
- A shell that started before the settings loaded keeps running. The setting applies to the next one.

`pty.enabled` and `pty.scrollback_lines` govern the commands that the agent runs, not this terminal.

## Commands from the conversation and Settings

- **Type in terminal**, on a command in the transcript or in the Activity tab, puts the command at the prompt. You press
  Return.
- **Run** in Settings, for credential setup and for continuing in the terminal, clears the prompt's line and presses
  Return. It does so only for `vtcode`, `vtcode auth`, `vtcode login NAME`, `vtcode secret add NAME`, and
  `vtcode --fork-session ID`, where the last word is a single name. Anything else is only typed.

The command waits for the prompt. A shell that supports bracketed paste announces it; any other counts as ready after
1.5 seconds. A new shell that is busy with its profile gets 10 seconds. After that, the terminal says why it typed
nothing: a program is running, or the command has line breaks or tabs that this shell would act on. Typing or pasting
first cancels the waiting command.

## Terminal text in a message

`Cmd-Shift-L`, or **Add selection to message** in the terminal's right-click menu, adds the selection to the draft as a
code block. Nothing is sent. Known secret formats are replaced, control characters are shown, and only the last 16 KiB
are kept. Read the draft before you send it: a secret in an unknown format is not detected.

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

The right-click menu offers Add selection to message, Copy, Paste, and Select All. Select All ends at the
last row with text.

Drag to select, double-click for a word, triple-click for a line, and Shift-click to extend. The wheel scrolls the
history, or sends arrow keys while a full-screen program runs. The block cursor is drawn only while the grid has focus.

Colors follow the theme: red, green, and yellow are the app's danger, success, and warning colors. Text follows the Code
font. Every run is placed by its column, and a wide character has its own run, so columns stay aligned whatever the font
draws. Combining marks are drawn with their base character. Rows are as tall as the font's glyphs, so box-drawing lines
join from row to row. Selected cells get the theme's selection color; text that would be unreadable on it uses the
default text color. Bold, italic, faint, underline, and strikethrough are drawn, every underline shape as one plain
line. Concealed text stays blank until it is selected, so a selection shows everything it copies or adds to a message.
Blinking text is still. A program that sets only a background gets whichever default text color reads on it.

An app opened from Finder inherits no locale. The shell then gets `LANG=en_US.UTF-8` (`C.UTF-8` outside macOS), and an
inherited `LC_ALL`, `LC_CTYPE`, or `LANG` is left alone.

Input methods that compose text, such as Vietnamese Telex, are not supported in the terminal.

## Security boundary

Output from the shell is untrusted.

- Clipboard requests from programs (OSC 52) are refused. Copy and paste happen only through your own keys and menu.
- Commands that the app types have control and hidden characters made visible first, and the app presses Return only on
  its own setup commands. A provider name from a repository's settings cannot add options or shell syntax to them.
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
- `terminal_shell.rs`: which shell runs, and which commands the app may run.
- `view/side_pane/terminal/handoff.rs`: commands from the conversation and Settings, and selections for the draft.
- `view/terminal_pane_state.rs`, `view/side_pane/terminal.rs`: focus, key handling, the pump, sizing, and rendering.
- `themes/terminal.rs`: the ANSI colors, derived from the theme, and the selection fill.
