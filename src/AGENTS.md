<!-- markdownlint-disable MD013 -->
# vtcode (binary)

[Root AGENTS.md](../AGENTS.md) | CLI entrypoint, session bootstrap, and agent runloop wiring.

## Rules

- Keep the binary thin; runtime logic, spool previews, and shell classification belong in `vtcode-core`; binary serializes typed references. Rendering: `vtcode-tui-runtime`.
- Compare identity strings via canonical consts: `ThreadEvent::wire_name()`/`wire_type` for wire types, `config::constants::tools` for tool names, `vtcode_commons::provider` for providers. No raw identity literals.
- Use the shared `ThreadEvent` contract for telemetry; unexpected exits must emit terminal lifecycle events before draining, and `take_active_turn` is the single take point for terminal emission.
- Build `LifecycleHookEngine` with `new_with_session_gated` so workspace-controlled hooks stay gated behind the approval overlay.
- Verification gates completion only, never editing; verifier responses require a terminal exit code before clearing the gate, and verification credit is never derived from request-only projections.
- Request context is persisted once per user turn and never rewritten; the tool-free recovery directive never touches the system prompt (persisted `clear_at` on turn-scoped routes).
- Exit latch is session-terminal, but ordinary interactive quit starts as a reversible gate intent (`quit_guard`): confirm against live owned work before committing; check stop state before recovery, tool admission, and autonomous follow-ups.
- Updater asset URLs stay on HTTPS GitHub release paths, downloads never use API credentials, and missing or invalid checksums abort installation.
- Companion setup preserves operator CLI/config policy, never grants trust or inherits proxy credentials, and keeps raw stderr private.
- Internal harness follow-ups use `try_queue_synthetic_follow_up_input` and preserve recovery budgets; never classify them as fresh user requests.
- Terminal-title config sync belongs in the interaction status refresh, and `SessionOptions` seeds the same items before the first title write; empty `ui.terminal_title.items` disables management, and teardown clears explicit `OSC 1`/`OSC 2` state.

## Gotchas

- Session load probes the exclusive event-log lock first and fails fast when another process holds the session.
- Settings → Secrets owns pending credential ops; raw inputs stay in the wizard and shared stores.
- `history.persistence = "none"` is ephemeral; trajectory/ATIF/Open Responses off; workspace MCP needs trusted config.
- The idle escape hatch stops foreground exec sessions only; background sessions belong to the user.
- Async checkpointing acknowledges consumed steering intents only after a `Persisted` history result, never after a throttled checkpoint.
- Blocked-wait steering pumps belong after forward-progress branches in biased selects; deferred pause/resume/stop controls must replay before early text-response exits as well as normal completion.
- Prompts that block on their own answer read `next_live_event`, never `next_event`: the UI closes a surface before emitting its answer, so `next_event` would serve deferred input first (hung approvals, prompts stored as secrets). An open model picker owns the next submission the same way: hold queued, deferred, and WebMCP input until it closes.
- A hard budget stop (wall-clock, USD; legacy loop-budget vocabulary) is a handoff, never an auto-continue trigger: tracker and planning continuation gates stay shut and only explicit user input resumes the work.
- A plan the user dismissed (`plan_left_for_user`) closes the same gates for that turn. Automatic plan revisions during approved execution are capped (`MAX_AUTOMATIC_PLAN_REVISIONS`); past the cap no policy may approve.

Details: [maintainer notes](../docs/development/maintainer-notes/vtcode-binary.md) — read the section for the subsystem you change before editing it.
