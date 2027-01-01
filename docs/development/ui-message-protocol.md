# Inline message and control commands

`vtcode-ui/src/tui/core_tui/types/protocol.rs` defines one `InlineCommand`, one
`InlineEvent`, one `InlineHandle`, and one `InlineSession`. `AppSession` handles
the variants that need app state (captured tool output, transient surfaces, slash
commands) and passes the rest to the `Session` it owns.

| Variant | Payload | Handle method |
| --- | --- | --- |
| `Diagnostic` | Boxed canonical diagnostic with incident identity | `diagnostic` |
| `AppendLine` | Message kind and ordered styled segments | `append_line` |
| `AppendLines` | Ordered transcript lines (kind plus segments each) | `append_lines` |
| `AppendPastedMessage` | Kind, literal text, supplied line count | `append_pasted_message` |
| `Inline` | Kind and one styled segment | `inline` |
| `ReplaceLast` | Replacement count, kind, nested segment rows, optional link rows | `replace_last`, `replace_last_with_links` |

Segment, link, and message-kind data types are owned by
`vtcode-commons::ui_protocol`. Handle methods forward arguments unchanged: pasted
line counts are not recomputed, replacement row order and empty rows are retained,
`None` links stay distinct from `Some(empty)`, and segment styles retain their `Arc`.

`AppendLines` is the batched transcript append path. `AnsiRenderer` buffers lines
with `begin_transcript_batch`/`end_transcript_batch` (or `transcript_batch`, which
flushes even on error) and delivers them as one command. The session appends
every line under the same follow-scroll rule as `AppendLine` (a pinned view stays
at the bottom; a scrolled-up view keeps its position), so resume and rewind — which
start from the bottom — paint the final transcript in a single frame. The runner
also folds adjacent queued `AppendLine`s into one `AppendLines` command, bounded by
a raw-command budget, so a streamed burst paints in one frame without starving input.

Host-driven desktop sessions use `AnsiRenderer::with_inline_ui_silent`: lifecycle
events own the visible transcript, so the renderer keeps interaction commands and
diagnostic persistence but suppresses line/markdown commands and direct stdout
writes. `capture_transcript` additionally suppresses the process-wide transcript
log while capturing rows for the Background live view, preventing child history from
leaking into the parent archive or `/export` output.

## Control commands

`UpdateProgress(ProgressUpdate)` is sent with `update_progress`. The payload's canonical owner is
`vtcode-commons::ui_protocol`. The handle owns scoped progress guards and operation transfer across
interaction/turn boundaries. The session rejects stale operation updates
and renders one transient row outside transcript storage and hit-testing. See [response progress](response-progress.md).

`SetConfiguredInputStatus { left, right }` and `set_configured_input_status` carry the result of status-line
configuration. They update the ordinary status fields and retained footer context atomically.
`SetInputStatus` remains the existing transient runtime status API; it does not replace the retained configured text.
An explicit configured `None` or empty left value clears that text, including when a live reload selects hidden mode.

| Group | Forwarding responsibilities |
| --- | --- |
| Lifecycle | Suspend/resume, clear queue, stop/start stream, clear screen, redraw, shutdown |
| Prompt/status | Prompt, placeholder, boxed header, runtime/configured left/right status, activity, reasoning stage, typed progress |
| Appearance | Theme, automatic color scheme, appearance config, fullscreen settings |
| Input | Cursor/input toggles, literal text, draft restoration, suggestions |
| Agent/queue | Queued inputs, subprocess entries, subagent preview, primary agent identity/color |
| Confirmation display | Existing skip-confirmations command forwarding |

App message labels also update the cached Unicode display width, so they are not
plain forwarding methods.

The control tests check explicit expectations for lifecycle order, both boolean
values, asymmetric optional statuses and queues, and restored attachment/batching
metadata. A separate regression verifies that Unicode label width and its reset
still update alongside the sent command.

## Verification

```bash
cargo nextest run --locked -p vtcode-ui
```

Focused tests check the text variants and both replacement methods using different
kinds, segment texts, replacement counts, pasted-line metadata, styles, and link
rows. Protocol tests cover transient input, deferred queue overflow, wake-ups,
and evidence navigation. The broader UI suite covers render/layout and interaction
regressions. These automated tests do not replace a live terminal visual check.

## Interactive protocol fixture

Run the protocol in an isolated terminal, without provider credentials or command execution:

```bash
cargo run --locked -p vtcode-ui --example inline_protocol_smoke
```

The fixture starts on the alternate screen with 24 distinct Unicode rows and a
link. Submit `stream`, `paste`, `replace`, or `overlay` to exercise streamed
segments, literal multiline content, ordered replacement rows, and modal input.
Press Esc to dismiss the modal; submit `quit` to shut down and restore the terminal.
Link activation records its event in the transcript without opening a browser.
Resize to wide and narrow dimensions and check wrapping, scrolling, text selection,
link activation, input restoration, and terminal teardown.

Stopping the event stream also pauses the event loop. Resume the loop before
starting its stream again; `start_event_stream` alone does not clear the pause.
The fixture follows the existing external-editor lifecycle sequence.

Modal painting must check `has_active_overlay()` before clearing its rectangle.
Without an overlay, clear stale modal hit areas while preserving the base frame.
Full-frame regressions cover transcript, input, and status at 120×40 and
44×18, including restoration after Escape. PTY output and buffered render tests
establish these contracts; rendered host acceptance still requires a live visual
walkthrough.

## Operational diagnostics

`Diagnostic` carries the canonical exec-event payload.
The session replaces an incident by `correlation_id`, retains its complete payload,
and renders its summary for every severity. Click or F8 toggles details locally;
an informational incident keeps a machine-readable payload out of the transcript;
Transcript Review retains the complete details. The existing Markdown renderer
owns wrapping and plan-wrapper removal. See [diagnostics](diagnostics.md) for
redaction, canonical persistence, headless behavior, and the producer audit.
