# Tool Summary Display

VT Code has two independent tool-display settings:

- `ui.tool_output_mode` controls how command and tool result bodies are truncated or spooled.
- `ui.tool_display_mode` controls the transition summaries shown before those bodies. It defaults to `compact`;
  contiguous successful commands, file reads, and searches share a compact activity row while successful `task_tracker`
  updates show header plus the single current-task row (`» …`, bold theme `primary` accent) in compact transcript mode
  and header plus truncated tree (max 30 rows + `… N more`) in expanded mode (the full tree stays on the TODO panel
  body). Task status surfaces through text styling only: done rows strike through, italicize, and dim; blocked rows use
  the `warning` token. Each visible row is bounded to one short description (`TRACKER_ROW_DESCRIPTION_MAX_BYTES`, `…`
  when longer) so long step bodies do not wrap; the untruncated text stays in the structured checklist payload.

```toml
[ui]
tool_display_mode = "compact"
```

Stored status rows start with a bullet and a space, and spacing, wrapping, review, and exports rely on it. The
transcript paints that marker as two blank columns, so a row reads as plain text. A failure or warning colors the verb
and is also stated in words; success adds no color. Raw Transcript Review, copied transcripts, and non-interactive
output keep the `•`.

A failed command also keeps one row. Its notice is saved before the output is, so the transcript replaces the live row
above that notice when the recorded output belongs to the same command.

Compact mode keeps one concise activity row for each contiguous run of successful commands, file reads, and searches,
for example `Ran a command, read 2 files, searched once`. `vtcode_commons::activity_summary` counts the calls and words
the row for the terminal and the desktop app alike. Each file counts once, and a lone read names its file. The review
capture of a read holds its header and line count; that of a search holds its results. Either names the file that
holds the full result when the output was too large to keep inline. A batch or partial read, a provider (MCP) tool, and
a result with a warning or notice keep their own row. A failed test command ends with `✗ Tests failed (exit N)`, any
other failed command with `✗ exit N`.

A running command shows its text and arguments, for example `Running cargo check --locked · +12 lines`. When it
finishes, the row reads `Ran a command` without an output-size counter, and consecutive calls read `Ran 2 commands`.
Rows carry no review shortcut: the whole row is the click target. Its first word is underlined to show that, the row
highlights on hover, and the shortcut help documents the key.
Repeating a hint on every row was transcript noise. Expanded running PTY blocks show a bounded live
tail that is replaced in place as output arrives. Compact running blocks suppress output rows and show only the
one-line headline (capped to the terminal width), so the block is one row high from birth to completion and never
changes height; completion only swaps the headline for the count row. After completion, successful bodies collapse to
the activity row in both modes. Expanded mode keeps the full shell-wrapped header while running and after. The
spinner/status line is only a secondary signal, never the sole realtime surface. Failures, non-zero exits,
cancellations, warnings, stderr diagnostics, meaningful diffs, and useful artifacts retain bounded inline context. A
pure single `git diff` invocation is the successful-body exception: its bounded diff preview stays inline. The payload
is annotated `git_diff` only when `diff` is the subcommand and the command carries no shell operators, so compound
commands such as `git diff --stat; echo ---; git diff <file> | head` are ordinary commands and collapse and group like
any other. Complete output is available in the session-local Transcript Review opened with the configured review
shortcut, including outside fullscreen, where it is ordered with user messages, assistant responses, reasoning, and
other status entries. Rich review rendering is the default; `r` switches to ANSI-free raw text. Plan updates, other
tools, and explicit result bodies end an activity group. Rows stay clickable when the review action is unbound.
Successful file mutations also end a command group and remain visible as a glanceable `• Edited path (+N -M)` (or
created/deleted) row followed by the numbered diff preview; the complete tool result remains available to the agent
and Transcript Review.

Command preview lines are also byte-bounded, including lines containing many zero-width Unicode characters; the
limit affects the inline preview, not the captured output.

Failure-like results (hard failures, timeouts, and non-zero command exits) also record a bounded diagnosis with
`Observed`, `Likely cause`, and `Next action`. It is derived from the existing bounded preview, while complete raw
output remains available in Transcript Review. Deterministic guidance is used for policy, permission, authentication,
circuit-breaker, sandbox, resource, and preflight failures; provider-native reasoning settings do not expose raw
diagnosis-provider reasoning. Whether the diagnosis earns a transcript row depends on `ui.communication_style`
(`balanced` default, `quiet`, `verbose`): routine agent-internal failures (`tool.execution_failed`)
stay silent under `balanced`/`quiet` while the owning tool row keeps its failed state; empty searches
keep a one-line Info notice under `verbose` only;
user-direct command failures (`tool.command_failed`) stay visible under `balanced` and collapse to one status
line under `quiet`; safeguard blocks (`tool.policy_denied`) stay visible in every style. The agent loop always
receives the complete diagnosis regardless of style.

Failure evidence beyond the owning row — the structured error block (`Error:`/`Type:`/`Details:`), stderr of a
failed result, and its critical note — paints only under `verbose` (or headless output, where the transcript is
the only surface). Interactive styles keep the compact failed shape: the ✗ status line (`✗ failed (exit N)` /
`✗ run error, exit code: N` / the PTY badge) plus the diagnosis headline above. Hidden evidence still reaches
the plain-text trail, the canonical tool-output event, and Transcript Review, and it always reaches the agent;
successful results keep their stderr and warning streams, which are ordinary output rather than failure evidence.

Completion uses the same final shape on the streamed PTY path and the pipe path (including non-streamed
command aliases such as `bash`). The live PTY block is transient: on a terminal failure or warning it is
rewritten in place — `quiet` collapses it to the single suffix row (such as `✗ exit N`), `balanced` adds up to three
extracted error lines (never build-progress lines), and `verbose`/headless keep the frozen block. Degraded
captures and still-running sessions are never finalized, so no evidence is silently dropped; the complete capture
stays in the viewer regardless. A successful result with attention-worthy metadata (distinct stderr, a critical
note, structured artifacts) likewise collapses to its own compact row plus those bounded evidence lines instead
of freezing the whole block. Workspace-absolute paths in displayed PTY output are relativized (the recorded
capture keeps raw paths) so tool output does not wrap mid-path at terminal width.

When the UI collapses or bounds a tool result, every provider/model receives this exact disclosure after the tool-result
user message:

```text
Only you see that command's output — the user's terminal shows at most a few lines of it, and routine tool failures stay hidden entirely. If the user needs to read any of it, put it in your reply; never reference hidden details as if the user saw them.
```

Anthropic wire routes whose selected provider/model capability supports it use the native
`clear_at: "next_user_message"` field and the required `mid-conversation-system-clear-at-2026-08-21` beta.
Anthropic-shaped routes without that capability promote the same text to their top-level system prompt. All remaining
provider routes receive it through their native system, history, instructions, or transcript mapping, without the
Anthropic-only `clear_at` field; those routes receive only the latest copy. VT Code keeps one typed marker per user turn
in canonical session history and never moves or deletes a copy that was already sent, so provider switching and replay
preserve the disclosure and every request stays append-only. This tells the model when it must quote or summarize output
for the user; it does not expose raw provider reasoning or replace the complete output retained by Transcript Review.

Both display modes render a bounded live PTY block that is replaced in place, not appended per chunk. Compact mode
paints only the one-line header while running (output rows suppressed, output still buffered for the status line) and
collapses a successful command to its grouped completion row; warnings and failures collapse to a singleton suffix row
plus the bounded excerpt above, pure diffs stay inline, and artifact successes collapse to a row plus their evidence
lines. The complete capture remains in the viewer and Transcript Review.

Model-facing progress guidance complements these UI summaries: for non-trivial tool work, the model updates only on
findings, direction changes, or blockers, and ends with an outcome-first summary. Structured tool-call events are the
authoritative status signal. The model should summarize material findings instead of rerunning a command whose
successful body is available through Transcript Review.

The runtime mode can be changed for the current session with `Alt+T`; the toggle also updates the
live config slot, so execution-time header derivation follows the toggled mode. This action is rebindable through the existing
keybinding configuration. Use `/config` to cycle `ui.tool_display_mode` and persist the choice to `vtcode.toml`.

Explicit `expanded` mode preserves the existing per-call summary and live-output layout.

## Desktop parity

The desktop transcript mirrors these summaries in
`crates/codegen/vtcode-desktop/src/desktop/transcript/tool_summary.rs`: expanded tool rows show the headline plus
filtered detail lines and a bounded output tail, never a raw JSON dump of the tool call. Exec-session follow-ups
collapse to the same one-line session row, and full captures stay in the inspector Output tab. The agent core still
receives complete arguments and results through `ThreadEvent`; only the user-visible projection is concise. Diagnostic
notices follow the same `ui.communication_style` rule as the TUI through the `SharedUiPreferences` projection, and
expanded notice evidence renders on the Markdown surface so fenced blocks land on the code surface. Running commands
start compact rather than automatically opening their command and output card. Command rows are group heads from birth
— a lone command already renders its collapsed activity-group header, so a later tool row joining the run only updates
the shared header instead of flipping the first row's presentation and shifting layout. Other tool actions group once
a second consecutive row arrives in the same known turn; expand the group and a command to view its live output. The
desktop has no pure-`git diff` inline exception (the TUI-only shape above): a lone `git diff` command row is a
collapsed group head here like any other command. Different known turns start separate groups; rows without turn
identity retain contiguous grouping without joining conflicting known turns. If a single command was already opened,
it remains visible when the group forms, and streaming updates do not override the reader's disclosure choices. When a
turn finishes, its Activity section stays open if the reader already opened a visible command or activity group;
otherwise it starts collapsed. An explicitly collapsed Activity section stays collapsed on later completion updates.
The turn's own disclosure replaces the generic `Activity` title with what was done, such as `Edited 12 files, ran 10
commands · 4m 12s`, and the shared `+added`/`−deleted` counts; the snapshot is projected onto the group head from the
final assistant row at grouping, completion-time, and archive-restore boundaries, so rendering never rescans the turn.
Partial diffs omit counts and turns without a start stamp omit duration.

## Live activity shimmer

While a turn is running, the CLI footer and the desktop turn shimmer name the current tool call with a
humanized phrase from `vtcode-commons::tool_headlines::tool_activity` — never a raw tool id. Examples:
`Updating task tracker` (create/list actions read `Creating`/`Reading task tracker`),
`Running command: cargo check --locked`, `Reading main.rs`, `Searching code for Widget`,
`Listing files in checkpoints`, and `Fetching https://example.com`. The noun portion also drives the
CLI progress row (`Starting task tracker...`). Unknown tools fall back to `Running <Humanized Name>`;
MCP names are stripped to their bare tool before humanizing.

`ui.verb_callouts = false` keeps the legacy raw labels (`Running tool: task_tracker`) as an explicit
opt-out. The desktop keeps its localized templates for non-tool activity (thinking, command execution,
web search, file changes) and MCP calls; the tool phrases themselves are English, matching the
transcript's completed-row headlines. CLI shimmer detection recognizes these present-continuous
verbs so `Updating task tracker` animates like the old `Running …` labels.

A command that yields while still running (for example one blocked on another process's Cargo lock)
is observed without a user-initiated poll: coalesced live progress and one terminal notice land on
the original command card. This applies to every yielded command, not just verification commands;
a separate bounded index keeps that mapping off the verification-only result fan-out so ordinary
commands do not gain duplicate result rows. An awaited `write_stdin` result also closes the original
command card through that detached index when no verifier mapping exists: the watcher's terminal notice
is deliberately suppressed as an already-observed duplicate, so relying on it alone would leave an
ordinary command's card stuck at "running" after the process exited.

## Exec-session calls (`write_stdin` and the session readers)

Exec-session calls repeat on every poll or wait of a long command, so their transcript rows stay minimal: the session
identity plus an explicit wait deadline is the only parameter row shown
(`└ Session run-2d5752f2 · wait up to 600s`), and the
generic stream label is dropped next to it so the header reads `• Wait for command session`, `• Read command session`, or
`• Send command input` (action-aware: pure waits no longer misrender as sends) instead of appending
`Use write_stdin output`. On the desktop transcript, consecutive waits or polls for the same session collapse
further into a single row whose title gains a repeat count (`Wait for command session ×7`) and whose detail
line tracks the latest wait deadline. A different session, action, turn, or intervening row starts a fresh run.
The surviving row displays the latest nonblank capture. If an earlier call's capture arrives late, it gets its own row.
The CLI coalesces the same runs through the shared `vtcode-commons::tool_headlines::session_poll_key` predicate:
only the first header prints and each follow-up prints a compact progress tick (`└ ×3 · waited 12s`, same shared
format as the desktop `×N` suffix). When inline PTY streaming is active, wait/poll calls instead replace one shared
trailing live block as chunks arrive, so no per-wait header, tick, or duplicate body is appended; the launch header above
identifies the session. Headless/non-streamed paths keep the header and body rendering. Failures and diagnostic stream
labels always keep their header and break the run. The first header keeps the first wait's deadline rather than the latest.
Output-token caps, yield windows, and the raw stdin payload are not rendered; the model still
receives the full arguments and result. A still-running session ends with a human hint
(`Still running — check again for more output.` / `More output available — read the next chunk.`) instead of the
model-facing `Reuse next_continue_args` jargon.

The captured stdin/stdout body is capped at 10 visible rows, taken from the tail (streaming polls keep the newest
output — head+tail excerpts are reserved for finished command previews). Overflow shows a trailing
`… +N lines · click to expand` notice instead of the command-preview share hint. The action phrase is underlined and
the whole row is a click target: activating it opens the Tool Output Viewer on that call's recorded complete capture.
A session body is terminal text, so it renders plain in the theme's PTY body color plus `DIMMED`, matching the
design-system dim tier used by reasoning: git-diff detection and `LS_COLORS` per-line styling are skipped, because
both misfire on build logs (`PASS … .rs` picked up file-type colors). Stdin echo rows (`$ …`) sit on the same dim
tier. Headers (`• Wait for command session`, `• Read command session`, `• Send command input`, `└ Session …`) keep
normal tool brightness so the call stays identifiable. The spooled branch already bounds to six rows (three head,
three tail). Complete output stays in the tool-output viewer, Transcript Review, and the spool file referenced in the
spool message; only the rendered preview is bounded.

The redundant stream label is only dropped for the generic capture label (`output`), which repeats the body already
shown below the row. Diagnostic labels (`error`, `stderr`, `stdout`, `stdio`) survive so a failed session read does not
lose its failure signal on the header.

`Running` and `Ran` headers show the executed command with its arguments via the shared `command_headline_with_args`
formatter. CLI expanded headers wrap at shell-aware continuation points with no length cap; single-line desktop
titles, compact activity rows, and compact running PTY headers use `command_headline_single_line`, which keeps both
ends of an overly long command. The complete command stays in the tool-output viewer header and Transcript Review.

Command launches (`exec_command`, `unified_exec` action `run`, `run_pty_cmd`) are unaffected: they keep the `Running
…` then `Ran …` header and the three-line head plus three-line tail command preview.

## Model-visible tool output budget

Tool-result previews copied into provider-facing history share an aggregate budget per turn (64 KiB execution, 96 KiB
planning). The existing per-result spool limit still applies; when the aggregate budget is exhausted, later results
expose only bounded metadata such as the tool name, spool path, byte count, completion state, and a short note. Complete
output remains in the internal spool and current-session tool-output viewer, so this budget affects recovery diagnostics
rather than Transcript Review.

Static, bounded reads of `.vtcode/context/tool_outputs/` using `cat`, `sed`, `tail`, or bounded `rg` pipelines are
marked `no_spool` before generic output processing. Dynamic paths, redirects, writes, in-place edits, and malformed
commands remain fail-closed; they cannot opt out of normal spooling.

## Guardrails quick reference

| Signal                          | Expected behavior                                                                                                                                                             | Where it is defined                                                                                    |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `spool_line_count`              | Completed spool's exact physical line count, including an unterminated last line; read missing ranges within this extent and stop at EOF. Pending spools have no final count. | `tools/output_spooler.rs`, shared pipe/PTY integrity metadata                                          |
| Encoded task updates in `items` | Reject without changing progress; update a step directly or send a complete checklist with descriptions and statuses.                                                         | Shared `handlers/task_tracking.rs` validation                                                          |
| `preview_budget_exhausted`      | Trust preserved metadata, run one `&&` verifier, then synthesize; never repeat an equivalent call                                                                             | `RUNTIME_GUIDANCE_SECTION` in `crates/codegen/vtcode-core/src/prompts/runtime_guidance.rs`             |
| `turn.blocked`                  | Resumable stop with streak and counter metadata; one tool-free synthesis, then checkpoint resume                                                                              | `ThreadEvent::TurnBlocked` in `crates/common/vtcode-exec-events`, `docs/guides/agent-loop-contract.md` |
| Mid-execution replan            | Keep scopes, add falsifiers, continue the run on existing `plan.delta` events                                                                                                 | `docs/guides/planning-workflow.md`                                                                     |

The combined developer narrative lives in
[Preview Budget, Blocked Turns, and Replans](./preview-budget-blocked-replan.md). The executable regression for all
three rows is `crates/codegen/vtcode-eval/evals/preview-budget-blocked-replan.json`.
