# Interactive Mode Reference

The VT Code terminal UI includes an interactive mode that combines keyboard-first navigation with quick commands for
agent control. This page consolidates the shortcuts, input modes, and background execution behaviors available while you
are connected to a session.

## Response progress

A temporary row shows the current phase and elapsed time (for example `16m 38s`) while your request is being prepared
or answered.
While the row is visible, the footer keeps your configured `ui.status_line`: automatic Git/worktree context,
custom command output, or hidden configured text. Clock, refresh, timeout, and live-reload settings still apply.
The footer shows progress only when
the row cannot fit. Phases include saving a checkpoint, waiting for the model,
processing, receiving a response, retrying, checking permissions, waiting for approval, and running admitted tools.
The row disappears when the operation ends.
Approval waits stay static; reduced-motion and screen-reader settings keep labels visible without shimmer. Progress
does not appear in saved conversation history or exports, and queued messages keep their existing display.

A completed turn carries one wall-clock footer (`· 3:12 PM · 42s` — local time plus the turn's elapsed duration, shown
as `42s`, `13m 24s`, or `1h 5m`) after its final agent message in both the TUI transcript and plain CLI output.
Intermediate responses within the same turn (pre-tool commentary, plan prose) stay unstamped, so the clock marks the
turn's summary point. Replayed history (resume, rewind) keeps its original text without fresh stamps. Disable all
footers with `ui.show_message_timestamps = false`.

For measurements and integration details, see [response progress and latency](../development/response-progress.md).

## Keyboard Shortcuts

> Canonical reference: [Keyboard Shortcuts](./keyboard-shortcuts.md). It is the single source of truth; this page keeps
> only the workflow context. Press `?` on an empty input line while VT Code is running to open the in-app shortcut
> overlay.

### General Controls

Composer submit/queue, line editing (`Cmd+A`/`Cmd+Backspace` clear line, `Cmd+Left/Right` line jumps, double-`Esc`
clears the line/all with content or opens the rewind picker on empty input, `Tab` enqueue like `Ctrl+Enter`, `Shift+Tab`
switch agents), readline, history, and review keys are documented in
[Keyboard Shortcuts](./keyboard-shortcuts.md#composer-submit-and-queue). That guide also notes the unified
cross-terminal mapping: terminals without the Kitty keyboard protocol send `Cmd+Left/Right/Backspace` as
`Ctrl+A`/`Ctrl+E`/`Ctrl+U`, which VT Code routes to the same line-wise operations.

### Multiline Input

Multiline methods (`Shift+Enter`, `Option+Enter`, `\`+`Enter`, `Ctrl+J`, paste) are tabulated in
[Keyboard Shortcuts](./keyboard-shortcuts.md#multiline-input-methods).

> Tip: `Shift+Enter` works natively in `Ghostty`, `Kitty`, `WezTerm`, `iTerm2`, and `Warp`. Run `/terminal-setup` in
> supported terminals such as `VS Code`, `Alacritty`, or `Zed` when you want VT Code's guided setup flow.

With the composer focused, Shift/Alt+Enter inserts a newline even for `/stop`, `/plan`, and `/help` drafts during a running
turn. These shortcuts preserve a literal trailing backslash; plain backslash+Enter removes it and inserts a newline.
Ctrl+Enter retains submission/queueing behavior. Palettes and other overlays retain their own bindings.

### Clipboard Paste

- `Shift+Ctrl+V` (or `Shift+Alt+V`) pastes clipboard text verbatim into the draft — full raw content with no collapse
  marker, even for large pastes.
- Text paste also flows through the terminal bracketed paste path. In many terminals this is `Ctrl+Shift+V`; use the
  paste shortcut configured by your terminal.
- Multi-line text pastes collapse to a one-line `[Pasted Content … N lines]` summary so the composer stays compact;
  the full text is preserved for submission. Click the summary or paste again to expand it for editing. `Shift+Ctrl+V`
  (or `Shift+Alt+V`) skips the summary and inserts the raw text.
- Attached images must be JPEG, PNG, GIF, or WebP — the set every supported vision API accepts. SVG files are read as
  text (they are XML, not raster images), while BMP and TIFF are rejected with a warning instead of being attached.
  `@file` references are recognized as images only for `.png`, `.jpg`, `.jpeg`, `.gif`, and `.webp`.
- Clipboard images cannot be pasted; reference the file with `@` instead. If the selected model does not support image
  input, VT Code rejects the submission and shows a warning.
- Video files (`.mp4`, `.mov`, `.webm`, `.mkv`, `.m4v`) are not attached directly. When the model reads one with
  `read_file`, VT Code first returns metadata (duration, dimensions, frame rate, whether audio exists); a follow-up
  read with `start_seconds`/`end_seconds`/`fps`/`max_frames`/`width` samples frames from that segment as images. This
  needs `ffmpeg` and `ffprobe` on `PATH`; frames are extracted locally and the video is never uploaded. Audio is not
  extracted yet, and the native OpenAI video tool (GPT-6.3 Astra only) is not used. Any vision-capable model can
  inspect the sampled frames.
- On WSL, `Shift+Ctrl+V` falls back to reading Windows clipboard text through PowerShell.

### Quick Commands

Composer triggers (`#`, `/`, `!`, `@`, `@agent-<name>`, `Alt+P`) are tabulated in
[Keyboard Shortcuts](./keyboard-shortcuts.md#quick-commands).

## Execution Explanations

Enter `/explain` in the chat input to review the latest task without another model call. The five sections show its
goal and outcome, successful recorded changes, public decisions, verification, and what to review first.

Use `/explain --details` to open full public facts in Transcript Review. With mouse capture enabled, Alt+click a fact
to inspect its canonical evidence; ordinary click and drag retain text selection. `/explain diagram` shows recorded
execution relationships. Add `--scope session` to include earlier retained tasks.

`/explain --web` opens the paired browser view, or creates and opens an offline HTML report when no live bridge is
active. `/explain --export html` saves a report and prints its path without opening the browser. See
[explanation usage](./commands.md#execution-explanations) for examples, attribution rules, and missing-evidence states.

## Terminal Title

While the TUI runs, VT Code manages the terminal window and tab title. Configure the ordered items interactively with
`/title`, or set `ui.terminal_title.items` in `vtcode.toml`. The default is `["spinner", "project"]`; an empty list
disables VT Code-managed titles and clears any title VT Code previously set.

- `spinner` follows the shared global loading animation and is suppressed when `ui.terminal_title.global_indicator` is
  `false`.
- `status` maps activity to `Ready`, `Thinking`, `Working`, `Waiting`, `Undoing`, or `Action Required`. Branch names,
  commands, and file names never change it.
- `app-name`, `project`, `thread`, `git-branch`, `model`, and `task-progress` render their configured values when
  available; unavailable items and duplicates are omitted.

Reduced motion and screen-reader mode replace the Braille spinner with static labels such as `Thinking` or `Working`.
The title uses explicit `OSC 1` icon-name and `OSC 2` window-title sequences, and teardown clears both. VT Code leaves
the title alone while an external editor owns the terminal, and writes its own again when the editor closes.

## Reduced Motion

Set `ui.reduce_motion_mode = true` to keep progress labels visible while stopping shimmer and spinner animation. You can
also enable it for a run with `VTCODE_REDUCE_MOTION=1 vtcode` when `ui.reduce_motion_mode` is omitted from the
configuration. If the variable is unset, VT Code uses the operating system's accessibility preference when supported:
Windows and macOS system settings, plus best-effort GNOME, KDE Plasma, and XFCE settings on Linux. An explicit `true` or
`false` setting takes precedence over both. Unknown or unavailable system settings default to `false`. Background-task
and local-agent status labels remain visible as static text, and transcript file-operation markers remain static.

To keep progress animation while reduced motion is enabled, set `ui.reduce_motion_keep_progress_animation = true`.
Screen reader mode always keeps progress animation disabled. Suppressed thinking indicators use text such as `Thinking`
in the footer and composer status, without a Braille spinner. Configured status text remains visible.

`ui.high_contrast_mode = true` (or `VTCODE_HIGH_CONTRAST=1`) raises the effective contrast floor to WCAG AAA 7.0:1
without changing a saved `minimum_contrast`. Screen-reader mode also forces the inline surface, keeping output in
terminal scrollback even when `agent.ui_surface = "alternate"` or a Codex `tui.alternate_screen` override is present.

Enable `ui.screen_reader_mode = true` or run with `VTCODE_SCREEN_READER=1`. Transcript Review opens in raw mode;
enabling the setting during an open review also switches it to raw. You can still toggle rich/raw manually. Disabling
screen-reader mode leaves the current review mode unchanged.

The fullscreen TUI still uses an alternate screen and redraws content. Raw review and ANSI-free copy/export can help,
but compatibility depends on your terminal and assistive technology. A line-oriented interactive mode is not provided.

## Fullscreen Rendering

When VT Code is running in alternate-screen mode, the transcript and composer use a fixed fullscreen layout similar to
terminal applications such as `vim` or `less`. The input stays pinned at the bottom, mouse handling is internal to VT
Code, and the tool-output viewer/search happens inside the app instead of your terminal scrollback.

### Fullscreen Navigation

| Shortcut            | Description                                                                                          |
| :------------------ | :--------------------------------------------------------------------------------------------------- |
| `PgUp` / `PgDn`     | Scroll the live transcript by half a page.                                                           |
| `Ctrl+Home`         | Jump to the oldest transcript content.                                                               |
| `Enter`             | Return to the live bottom without clearing the draft; press again to submit.                         |
| `Ctrl+End`          | Jump to the last transcript change and resume auto-follow.                                           |
| Mouse wheel         | Scroll the live transcript when mouse capture is enabled.                                            |
| Click sticky prompt | Jump to the original user message; auto-follow stays paused unless the destination is at the bottom. |

When a turn’s user message has scrolled above the visible transcript, a one-line prompt preview stays at the top,
including during live output. It uses retained live history and hides when the original first row is visible or fewer
than four transcript rows are available. The composer stays pinned.

### Diff Preview Navigation

File-edit approval, conflict, and read-only review overlays use the unified layout by default. The configuration value
remains `ui.diff_preview_mode = "inline"` for compatibility; set it to `"side-by-side"` for paired panes, which fall
back to unified on narrow terminals. Preview controls do not change approval semantics:

| Shortcut            | Description                                                                |
| :------------------ | :------------------------------------------------------------------------- |
| `Up` / `Down`       | Scroll the preview one rendered row.                                       |
| `PgUp` / `PgDn`     | Scroll the preview by a page-sized step.                                   |
| `Tab` / `Shift+Tab` | Jump to the next or previous hunk.                                         |
| `Enter` / `Esc`     | Keep the overlay's documented approve/proceed/back or reject/abort action. |

Long previews retain a bounded head/tail excerpt with an explicit omission marker instead of collapsing to a suppression
reason.

### Transcript Review

Press the configured review binding (default `Ctrl+T`) to open or close Transcript Review. The review composes the
ordered user messages, assistant responses, reasoning, summaries, warnings, errors, and complete command captures. The
normal transcript remains compact and bounded while the review retains full PTY captures and distinct pipe stdout/stderr
streams.

The review opens at the newest content right away, however long the session is. While older history is still being
measured, the title shows a growing line total with a `+`, such as `line 40/900+`. Jumping to the top, or starting a
search, finishes that first. The oldest captures can be dropped while the review is open once a session exceeds its
retained output limit; captures on screen stay.

Successful command rows are grouped only when they are contiguous in rendered order. With mouse
capture enabled, click anywhere on a tool row to open its details; a grouped row focuses the first command in that
group. The row highlights under the pointer. Links inside a row still open the link, and dragging still selects text.
Rows show no shortcut of their own: press `?` for the full list. Successful file writes and edits end the
command group and show a separate glance row with the affected path, `(+N -M)` counts, and numbered diff lines; the
complete result remains available in the review and agent history.

Rich rendering is the default unless screen-reader mode is enabled, and reuses the transcript's colors, links, and
width-aware wrapping. Press the configured render-mode binding (default `R`) to switch to ANSI-free raw rendering
for copying or export. Copying with `Ctrl+O`, opening the editor with `v`, or handing the review to native
scrollback with `[` always uses the complete ANSI-free conversation text.

| Shortcut                                     | Description                                                                                |
| :------------------------------------------- | :----------------------------------------------------------------------------------------- |
| `r`                                          | Toggle rich and raw rendering.                                                             |
| `/`                                          | Start a case-insensitive conversation search.                                              |
| `Enter`                                      | Commit the current search and jump to the first match.                                     |
| `Esc`                                        | Cancel the active search, or close the viewer when search is idle.                         |
| `n` / `N`                                    | Jump to the next or previous search match.                                                 |
| `j` / `k` or `Up` / `Down`                   | Scroll one line.                                                                           |
| `Ctrl+U` / `Ctrl+D` or `PgUp` / `PgDn`       | Scroll half a page.                                                                        |
| `Ctrl+B` / `b`                               | Scroll a full page up.                                                                     |
| `Ctrl+F` / `f` / `Space`                     | Scroll a full page down.                                                                   |
| `g` / `Home`                                 | Jump to the top.                                                                           |
| `G` / `End`                                  | Jump to the bottom.                                                                        |
| `[`                                          | Hand the complete conversation to the terminal's native scrollback until you return.       |
| `v`                                          | Write the complete conversation to a temporary file and open it in your configured editor. |
| `q`, `Esc`, or the configured review binding | Close Transcript Review.                                                                   |

### Clickable Shortcut Hints

With mouse capture enabled, a hint such as `Ctrl+B background` or `Esc close` is also a button. The first word of
everything you can click this way is underlined, as links are. Under the pointer the whole target turns bold,
underlined, and accent-colored, and a click does the same as its key.

- Hints work in the status line, header, the rows of the [composer stack](#composer-stack) and their panels, Transcript
  Review, diff preview, palettes, dialogs, and the shortcut help.
- The goal row above the composer has two separate targets. Clicking the row opens or closes the goal panel, which looks
  like the task panel and shows the token usage, automatic turns, pause note, and full objective. The word at the end of
  the row runs the next step for the goal: `pause`, `resume`, or `clear`. Both work while a turn runs and keep your draft.
- In the `Background` panel, click a subagent or background command to select it, which shows its actions. Click the
  selected row again to open it.
- `Ctrl+B background` moves a running foreground command to the background. With no running command, it toggles the
  `Background` panel.
- Clicking the scroll indicator returns to the newest content and keeps your draft.
- Tool rows, the goal's `pause`, `resume`, and `clear`, and hints that approve, reject, submit, stop, or close something
  act when you release the button. Move the pointer away before you release to cancel.
- A click that would stop or close work that is still running asks once in the same line: `Ctrl+X stop it` or
  `Esc keep it`. Finished work closes at once, and so does everything when you press the key.
- A prompt ignores clicks on its answers for the first 0.4 seconds, so a click meant for something else cannot approve a
  command. Its keys, links, and text work immediately.
- Hints that name no single action, such as `↑↓ Navigate`, are plain text.
- Clicks and their keys also work while a turn runs. Opening details, links, files, or your editor, and inspecting, stopping,
  or closing background work, all happen at once and leave the turn running. An action that has to wait for the turn, such
  as switching the main agent, says so right away.

### Composer stack

Up to four rows sit between the transcript and the input. Each appears only while it has something to show, and a click
on its text opens or closes its panel below the composer.

| Row | Shows | Panel | At the right edge |
| --- | --- | --- | --- |
| `Goal` | Status, elapsed time, and objective | `/goal` | `pause`, `resume`, or `clear` |
| `Tasks` | Checklist progress and the current step | `Alt+G` | The panel key |
| `Agents` | Every running subagent and background command with its status | `Alt+S` | The panel key |
| `Queue` | How many prompts wait, and the next one | `Alt+Q` | `clear`, the edit key, and the panel key |

- The `Queue` panel lists every queued prompt and pending steer. While the composer is empty, `Up` and `Down` select,
  `Enter` takes the prompt back into the composer, `Ctrl+X` or `Delete` deletes it, and `Ctrl+U` clears the whole queue.
  Each row also has `edit` and `delete` buttons. While the composer holds a draft, these keys edit the draft. `Esc` hides
  the panel, and it closes by itself when the queue is empty. All of this works while a turn runs. Editing a prompt
  replaces the text in the composer; `Up` brings the replaced text back.
- The `Agents` row is live during the turn. Its panel is the `Background` panel, where you open the live view of a task
  or stop it. Finished work stays in the row until the next turn begins; the panel keeps its record.
- An achieved goal leaves the stack by itself. Paused, blocked, and budget-limited goals stay.
- A terminal shorter than 12 rows shows no rows. One with fewer than 24 rows leaves out `Agents` first, then `Tasks`, then
  `Goal`. Words such as `clear`, which name no key, appear only while mouse capture is enabled.

### Mouse Capture, Copy, and tmux

- `ui.fullscreen.mouse_capture = false` keeps fullscreen rendering but returns click-and-drag selection to the terminal.
  This also disables in-app wheel scrolling, click-to-expand, click-to-position, link activation,
  and clickable shortcut hints.
- `ui.fullscreen.copy_on_select = false` (or `/config` → **Interface & Terminal** → Copy On Select) disables automatic
  clipboard copy when an in-app text selection ends. Manual copy still works: `Ctrl+C` copies a transcript or composer
  selection, and `Ctrl+O` copies the last agent response.
- Live-transcript copies (copy-on-select, `Ctrl+C` selections) strip decorative chrome: leading block-framing
  prefixes (a two-space-indented `│` bar, or `└`/`├` followed by a space) and pure rule rows disappear, while
  program output (indented four spaces) and `tree` glyphs (`├── src`) keep their form. Review and export copies
  (`Ctrl+O`, `v`, `[`) stay verbatim.
- A selection is dismissed by clicking any UI target — a file link, an overlay control, or the bottom panel — and by
  pressing `Esc` while no turn is running. Dismissing through `Esc` does not arm the rewind double-press, and `Esc`
  still interrupts a running turn first, so a selection never shadows turn control.
- Copying prefers native clipboard helpers (`pbcopy` on macOS, `xclip`/`xsel`/`wl-copy` on Linux, `clip.exe` on Windows)
  and falls back to the OSC 52 escape sequence. When no strategy succeeds, the input status row shows a `Copy failed`
  notice instead of a false success.
- Dragging a selection to the top or bottom edge of the transcript auto-scrolls it, extending the selection onto newly
  revealed lines.
- `ui.fullscreen.scroll_speed` multiplies mouse-wheel scrolling without affecting `PgUp`/`PgDn`.
- Inside tmux, enable mouse support with `set -g mouse on` if you want wheel scrolling and other mouse actions to reach
  VT Code.

The compact presentation and review affordances are configurable with `ui.tool_display_mode`,
`ui.transcript_review.show_hints`, `ui.transcript_review.show_shortcut_guide`, `ui.transcript_review.show_close_button`,
and the existing `ui.keybindings.open_transcript_review` and `ui.keybindings.toggle_transcript_render_mode` entries. All
review controls are enabled and compact display is the default. While a command runs in compact mode, its latest output
line streams into the input status line so long-running commands stay visibly live; the full output remains available in
Transcript Review.

- Avoid fullscreen rendering in `tmux -CC` sessions. iTerm2's control-mode integration does not handle alternate-screen
  mouse capture reliably.

### Session Context Commands

- `/resume` opens the archived-session picker. Equivalent to `vtcode --resume` from the CLI; `vtcode --continue` resumes
  the most recent session non-interactively.
- When a turn is blocked (repeated tool denials hit the fuse), the TUI shows a `Blocked` header badge,
  `Blocked • continue to retry • /resume • details: .vtcode/tasks/current_blocked.md` footer hint, and a two-line
  transcript banner (short stop marker + one action). Recoverable blocked ends (budgets, safety caps, the fuse,
  tool-free recovery) auto-continue a bounded follow-up turn first — in every mode, even with an empty task tracker — so
  you only need to act once that budget (`agent.harness.continuation.cross_turn_turns`) is exhausted or the block is not
  recoverable. Then type `continue` with new guidance, describe alternative instructions, or run
  `vtcode --resume <session>` from a terminal. Full reason, archive path, and last-turn forensics stay in
  `.vtcode/tasks/current_blocked.md`. One attempt before the fuse trips, the runtime warns with the remaining attempts
  and a per-tool remedy hint.
- `/compact` compacts the current session history immediately when you want to shed context manually. The status line
  shows `Compacting context...` with live elapsed time while the engine summarizes, then the transcript records
  `Context compacted · {duration} ({orig} -> {compacted} messages, {mode} compaction)`. Automatic and recovery
  compaction use the same indicator; the turn then continues from the compacted handoff (summary + memory envelope +
  continuity tail) without stalling.
- `/compact edit-prompt` and `/compact reset-prompt` manage the saved default prompt for manual compaction requests.
- For providers with native Responses compaction, VT Code uses the provider-owned compacted state.
- For local fallback compaction, VT Code rebuilds history around one structured summary plus retained recent user
  messages, then injects the session memory envelope.
- Automatic compaction also keeps the newest complete protocol groups verbatim in a continuity tail of approximately
  20,000 estimated tokens. An interrupted trailing tool call is omitted rather than replayed.
- Switching the main session model or provider mid-conversation (via `/model`) automatically compacts the existing
  history before the next turn, so the newly selected model starts from a summary instead of the outgoing model's raw
  trace. The previous-response chain is cleared so the new model is not chained to the old Responses/cache identity.
  Reselecting the same model leaves history untouched.
- `context.dynamic.retained_user_messages` controls that retained-user-message budget; the default is `4`.
- On the local fallback path, VT Code also deduplicates older repeated single-file reads before summarization so the
  newest read stays available without repeatedly bloating the prompt.
- `/fork` opens the archived-session picker. After selecting a session, VT Code now asks whether the new session should
  start from the full copied transcript or from a summarized fork.
- A summarized fork starts from the same compacted handoff shape VT Code uses for local compaction: structured summary,
  retained user prompts, and the memory envelope.
- If a session stopped because it hit the local `max_budget_usd` limit, resuming it offers three choices: continue from
  the saved summary, continue with the full transcript after an explicit higher-cost warning, or start fresh.
- `/agent` opens the subagent manager for creating, inspecting, editing, deleting, and browsing active delegated agents,
  and opens the active-agent inspector. New scaffolds use VT Code tool ids in frontmatter. Selecting a child agent opens
  a modal over the current session instead of switching threads.
- On an empty idle composer, `Shift+Tab` cycles primary agents and wraps back to the first agent.
- The active primary agent is displayed in the session header badge and influences the session's instructions, model,
  granular permission policy, and tool access.
- Mode switches are locked while a turn is actively processing. Pressing `Shift+Tab`/`BackTab` (or running
  `/mode`/`/plan`) during a turn is dropped with a notice and applies only once the turn finishes. This keeps the
  agent's mode and tool-access state consistent for the duration of a turn; the in-turn automatic planning intent
  detection is unaffected.
- `/config subprocess` opens the `Background` panel for delegated agents and managed background subprocesses.
- `/feedback` opens a new GitHub issue form in your browser so you can report a bug or request a feature.

## Scheduled Prompts And Reminders

- VT Code also recognizes narrow reminder phrases in chat such as `remind me at 3pm to ...`, `in 45 minutes, ...`,
  `what scheduled tasks do I have?`, and `cancel <job id|name>`.
- Session-scoped scheduled prompts fire only at idle boundaries so they do not interrupt an in-flight turn.
- For full behavior, limits, and CLI examples, see [Scheduled Tasks](./scheduled-tasks.md).

## Prompt Suggestions, Tasks, and Jobs

- `Alt+P` requests one inline ghost-text suggestion for the current draft. If a ghost suggestion is visible, `Tab`
  accepts it; otherwise `Tab` keeps its normal queue behavior.
- VT Code routes prompt suggestion generation through `agent.prompt_suggestions` and falls back to deterministic local
  suggestions when the provider, model, or endpoint cannot service the request.
- LLM-backed prompt suggestions can consume tokens. When `agent.prompt_suggestions.show_cost_notice = true`, VT Code
  shows a one-time reminder in the session before the first LLM-backed inline suggestion.
- Picking a suggestion inserts it into the composer. Empty drafts are replaced; non-empty drafts keep their content and
  append the suggestion after a blank line.
- `/config tasks` toggles the dedicated TODO panel. It is fed directly from `task_tracker` output. Display mode controls
  the transcript: compact shows header such as `• Release 3/8` plus the single current-task row (`» …`, bold theme
  `primary` accent), expanded shows header plus truncated tree (max 30 rows + `… N more`) so each task item is visible
  inline, while the panel body keeps the full tree when opened with per-row status styling (done rows struck-through,
  italic, dimmed; current row bold accent; blocked rows warning). Every visible row is bounded to one short description
  (about 96 bytes, `…` when longer) so a step carrying a long `Action -> files: [...] -> verify: [...]` body cannot wrap
  across lines; the full step text stays in the structured tracker payload. The TODO panel header uses a descriptive
  title derived from the plan summary instead of the generated plan codename. Panel rows render inline markdown (code
  spans, emphasis, file paths) instead of raw source; inline `-> files:` / `-> verify:` suffixes are stripped into
  structured tracker metadata; generated plan IDs (`1789108823046-kind-lagoon`) display humanized (`Kind Lagoon`) in the
  progress line and panel header. Identical transcript repeats collapse to one progress line. Tool blocks render
  borderless without leading/trailing pipe framing. The panel header carries the checklist title and `completed/total`
  progress while step metadata remains available in structured tracker data (not shown in the transcript). `Alt+G`
  toggles the panel from anywhere, and `ui.show_task_panel` controls whether it auto-shows when a plan is approved.
- While Planning workflow is active, user-facing status stays compact: production currently emits
  `• Plan — research/synthesis` when a planning turn ends without an approval-ready plan (helper also supports
  `open decisions: N` and `ready for approval (M steps)` when those counts are available). Incomplete planning
  auto-continues only on recoverable **blocked** ends (budget/safety-cap/tool-free recovery, including blocked-tool fuse
  trips and turns ending without a harness-visible final assistant response) when no validated plan is ready; completed
  planning turns wait for the user. Approval remains a user gate.
- `/config jobs` toggles the `Background` panel for delegated agents, managed background subagents, and
  retained background `exec-session` rows.
- In the panel, `Enter` opens the live view of the selected task and `Ctrl+X` stops it; press `Ctrl+X` again to force a
  command that is still running, or on a finished row to remove it. `Ctrl+R` sends typed input to a running command.
- With the mouse, click `■` at the end of a running row to stop that task alone. It asks once before it stops.
- Pressing `Enter` on an empty draft first returns to the live bottom when scrolled. At the bottom, it opens
  `/config jobs` when active jobs exist; otherwise VT Code keeps the normal empty-enter behavior.

## Running Commands and Agents

- A running command shows its output size as it grows: `Running cargo check · +128 lines`. When it finishes, the compact
  row collapses to `Ran a command` without an output-size counter. The row of a command that keeps running after its call
  returned ends with `· in background`, and its live count stops at that moment.
- Successful commands, file reads, and searches in a row share one line, such as
  `Ran 2 commands, read 3 files, searched once`. Open Transcript Review to see each call. Edits keep their own row and
  diff.
- When a turn ends while delegated agents still work, the status reads `Waiting on N agents...` and the completion
  notification is held. The composer stays usable. VT Code resumes the main agent when an agent finishes, unless you
  stopped that agent or its result was already read.
- The `Background` panel opens by itself for a new agent and leaves the composer in charge: a typed message goes to the
  main agent. Arrow keys move the focus into the panel, where `Enter` opens the live view of the selected task; typing
  returns it.

## Input During an Active Turn

When a task is already running, VT Code keeps the active turn alive:

- `Enter` steers the live turn: plain text reaches the agent at the next model or tool boundary, including the
  final-response boundary, which schedules one more request. The composer shows how many messages are steering and how
  many are queued. Each steer gets one accepted-or-rejected answer from the runtime, even while a tool or the model
  request is blocked. A steer that the turn can no longer take becomes an ordinary queued message, so it is neither lost
  nor delivered twice. A steer accepted by a turn that then ends blocked opens the next turn.
- `Tab` or `Ctrl+Enter` queues the draft to run after the turn instead. Slash commands and attachments always queue.
- Set `ui.busy_enter_behavior = "queue"` (via `/config` or `vtcode.toml`) to make plain `Enter` queue too. The default
  is `"steer"`.
- A queued message counts in the `Queue` row above the input until it dispatches. Every queued message runs
  as its own turn in FIFO order and is never merged; attachments stay with their message. Text queued before a question
  picker opens does not answer the picker: the picker shows it in its instruction lines (`↳ queued: …`), typing in the
  picker answers immediately, and the queued message still runs after this turn.
- Harness-generated continuations (tracker/plan auto-continue, recoverable blocked-end resume, background
  completion, verification recovery) stay quiet and never echo their full internal prompt.
- `exit`, `quit`, `/exit`, and `/quit` ask to quit at once. **Stay** leaves the running turn untouched.
- `Ctrl+Enter` queues the current draft for its own turn, the same FIFO drain as `Enter` and `Tab`. Every queued
  message — plain text, slash command, or attachment-bearing — dispatches alone on its own turn; queued messages are
  never merged. Slash commands other than `/stop`, `/pause`, `/resume`, and `/model` are queued so their intent is
  preserved; `/stop`, `/pause`, and `/resume` take effect immediately instead of being queued.
- `/model` (including the `Alt+M` model picker and `Tab`/`Ctrl+Enter` drafts) is accepted while a turn is running, with
  reasoning-effort selection built into the picker. The selection is shown immediately as pending the next request, and
  it applies at the next model-request boundary: the in-flight request finishes with its original provider, model, and
  effort, and the following request uses the new settings (the same turn when it makes another request, otherwise the
  next turn). A failed selection leaves the effective settings unchanged and shows the error. For a model switch, the
  existing switch compaction runs against the active turn's history at that boundary. Persisted model defaults are
  managed through `/config model`.
- The `Queue` row above the composer shows how many prompts wait and which one runs next. `Shift+Left` (tmux) or
  `Alt+Up` takes the newest one back into the composer. `Alt+Q` or a click on the row opens the full list, in the order
  in which the prompts run; see [Composer stack](#composer-stack).
  Interrupts preserve queued inputs and report the preserved count instead of clearing the queue, but the
preserved queue pauses: it stays visible and does not auto-dispatch until you submit a new plain-text
message (which queues behind it, in FIFO order) or press `Ctrl+Enter` on an empty composer to run the newest entry.
Slash commands still execute immediately without resuming it. The queue is
  capped at 256 entries: when a burst overflows it, the oldest entries drop and VT Code surfaces one coalesced warning
  naming the counts (`Queue full (cap 256): dropped N older queued input(s); kept the newest M.`) rather than discarding
  silently. Queue updates are batched so rapid submissions never flicker or disappear mid-drain.
- `/pause` pauses the active run at the next model/tool/approval boundary.
- `/resume` resumes a paused run while it is active. When idle, `/resume` still opens archived sessions.
- `/stop` still cancels the active run immediately.
- `/compact` still works only while the session is idle; it rewrites the stored conversation context for the next turn
  instead of interrupting the active run.
- Follow-up steering is assigned an internal intent ID and is checkpointed with the session. Consumed instructions are
  marked applied only after their tagged user message is written, so a restart does not replay an already durable
  instruction; identical text with a different intent remains distinct.
- `/fork` is available while idle and creates a new archived session, leaving the current session unchanged.
- `Ctrl+B` has foreground-command priority: while a foreground PTY or pipe command is running, it hands that session to
  the retained background-session manager without killing it. The command keeps its stable `session_id` and can later be
  waited, polled, written to, inspected, terminated, or closed. If no foreground command is active, `Ctrl+B` keeps its
  background-subagent behavior and opens the `Background` setup when that feature is not configured.
- `Alt+S` opens or focuses the `Background` panel.
- `/config jobs` opens the same view (`/jobs` still works as a hidden alias). It combines delegated agents, managed
  background subagents, and promoted or explicitly background raw exec sessions; foreground sessions stay hidden until
  Ctrl+B promotes them.
- When the composer is empty and background tasks exist, `Down` opens the `Background` panel. `Up` and `Down` keep normal
  history navigation once history traversal is active, as long as the recalled entry fits on a single row; multi-row
  entries keep the arrow keys inside the draft (use `Ctrl+P`/`Ctrl+N` to keep traversing).
- For commands, `Enter` shows the live output in place of the main transcript, `Ctrl+R` toggles stdin focus, and
  `Ctrl+X` stops an active command, forces it on a second press, or removes a finished one.
- In the active-agent and subprocess inspectors, `Esc` closes the overlay, `Ctrl+R` reloads it, `Ctrl+K` requests a
  graceful stop, and `Ctrl+X` force-cancels the selected subprocess.
- Foreground `!` commands keep their status in the input/status area, and `Esc` collapses verbose output without killing
  the job.

## PR Review Status

- On GitHub-backed repositories, the header can show a PR review badge such as `PR: ready`, `PR: reviewed`, or
  `PR: outdated`.
- VT Code uses read-only `gh` inspection for this status. If `gh` is missing or unauthenticated, the header shows the
  appropriate CTA instead of failing the session.
- The badge refreshes as branch and HEAD state change, and warnings appear when your review is outdated or you do not
  have write access.

## Planning Workflow Notes

- The built-in `plan` primary agent is read-oriented and intended for repository exploration, trade-off discussion, and
  proposal drafting.
- `/plan` starts or continues the planning workflow command; it is not a session state selector.
- The agent emits planning output in `<proposed_plan>...</proposed_plan>` blocks.
- `task_tracker` mirrors checklist state with plan sidecars where planning artefacts are enabled.
- When you are ready to implement, switch to a build-oriented primary agent such as `build` or `auto`.
- During the planning workflow the footer shows a `Planning...` stage status once the first planning turn starts
  (entering Plan mode alone stays idle until you send a request), and while an approved plan executes it shows
  `Building...`. These stage states keep the composer usable so you can queue or steer input between turns; the animated
  spinner continues while tools execute underneath. During plan synthesis the transcript also shows live progress rows —
  `❋ Drafting plan — researching codebase...`, `❋ Validating plan...`, `❋ Persisting plan...` — with a whole-line
  shimmer across the active row (suppressed by Reduced Motion), while the input status line mirrors the current phase
  (`Drafting plan...`, `Validating plan...`, `Persisting plan...`, `Preparing approval...`).
- Plan approval offers three choices: implement in the current context, clear transient context and implement with a
  fresh thread, or stay in Plan mode. Both implementation choices preserve the session's existing confirmation policy.
  The fresh path preserves the plan and task tracker while resetting the transcript and turn budgets.

## Command History

VT Code keeps a command history scoped to the working directory. The history resets when you clear it manually or start
a new directory session.

- Cleared with the `/clear` command.
- Use the arrow keys to navigate between entries when the composer fits on a single row. When the draft wraps or spans
  multiple rows, `Up`/`Down` move within the draft instead (`Ctrl+P`/`Ctrl+N` still traverse history).
- History expansion via `!` is disabled by default to prevent accidental execution.

### Reverse Search with `Ctrl+R`

1. Press `Ctrl+R` to start the reverse history search. If the composer already holds text, the picker opens
   pre-filtered to that text so you can jump straight to a matching entry.
2. Type a query to highlight matching entries. `Backspace` deletes query characters.
3. Press `Ctrl+R` or `Tab` to cycle through older matches; `Shift+Tab` cycles backward.
4. Accept the current match with `Enter`. It fills the composer for editing; it does not submit automatically.
5. Cancel with `Esc`, `Ctrl+C`, or `Ctrl+G` and the original draft is restored unchanged.

The picker lists only prompts you actually typed. It also surfaces prompts from recent sessions, but
harness-generated `User`-role turns (exec/review task frames, recovery nudges, tracker and planning
continuations, approved-plan handoffs) and stored enrichment wrappers are filtered out, so submitting a
result replays your original text rather than harness phrasing.

## Background Bash Commands

The Bash integration can run long commands asynchronously while you continue working with the agent.

### Running in the Background

- Ask VT Code to run a command with `background: true`, or
- Press `Ctrl+B` while a foreground command runs to move that process to the background (press twice if your terminal
  uses tmux with the same prefix).

Background launches return a stable `session_id`, lifecycle state, PID when available, bounded initial output, and
reusable wait arguments. A runtime retains at most three live background processes; it never evicts an older session to
make room for a fourth. Use the existing `write_stdin`/`unified_exec` session actions to wait, poll, write, inspect,
terminate, or close a session. Sessions live until they exit, are explicitly closed, or the VT Code runtime shuts down.

While any background task (managed subagent, background subprocess, or retained exec session) is running, the input
status line shows a shimmering `Running N background task(s)...` indicator, so live background work stays visible even
with the `Background` panel closed. Click the indicator to toggle the panel.
It stays compact by default; `Ctrl+E` or a title click expands it to ~75%
of the available height. Background work still never locks mode switches, blocks slash commands, or converts your
submissions into queued/steered input.

Managed background subprocesses and user-launched background exec sessions report `Stopped` or `Error` automatically
after confirmed process exit. The `Background` panel and transcript update without requiring `/subprocesses refresh` or
an explicit `write_stdin` poll. If the main loop is idle, VT Code delivers a bounded completion note and performs one
follow-up reasoning turn; completions that arrive during an active turn wait for its next boundary, and queued or new
user input takes precedence. Direct commands remain non-autonomous. Use the explicit `wait` action when a caller needs
to observe a result synchronously.

Common backgrounded commands include:

- Build systems (e.g., webpack, vite, make)
- Package managers (bun, yarn, pnpm)
- Test runners (jest, pytest)
- Development servers and other long-running processes

### Waiting for long-running command sessions

For an agent-managed `write_stdin` or `unified_exec` session, use the explicit `action = "wait"` operation instead of
repeatedly polling every few seconds:

```json
{"action":"wait","session_id":"build-1","wait_timeout_seconds":300}
```

The wait deadline is only an observation deadline. If the process is still running, VT Code returns an in-progress
result with the same reusable session ID; a later explicit wait can continue it. The configured
`timeouts.long_running_command_ceiling_seconds` remains the hard upper bound, and cancellation still terminates the
process. Model-visible output is bounded to a preview and includes the total byte count, truncation state, exit status,
and `spool_path` when the spool file is open and healthy. An active session may set `spool_complete` to `false`; that
path is a readable partial snapshot. If the process has exited before draining finishes, VT Code withholds the path,
retains the session, and a later wait can return the completed reference. For spooled command results, the response
contains one preview capped at the smaller of the requested output budget and 6 KiB. Inspection commands retain head and
tail context; verification and mutation commands retain the tail. The complete spool file and failure or recovery
metadata remain available by reference without being reread while the response is built.

### Bash Mode with `!`

Prefix input with `!` to run commands directly without agent interpretation:

```bash
! bun test
! git status
! ls -la
```

Bash mode streams the command and its output into the chat. A foreground Bash command can be handed off with `Ctrl+B`,
while `background: true` is the agent-facing form for starting a retained session directly.

## Additional Resources

- [Keyboard Shortcuts](./keyboard-shortcuts.md)
- [User guide overview](../README.md)
- [Getting started walkthrough](../user-guide/getting-started.md)
