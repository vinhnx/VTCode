<!-- markdownlint-disable MD013 -->
# vtcode-core

[Root AGENTS.md](../../../AGENTS.md) | Agent loop, tools, LLM orchestration, safety, prompts, and UI runtime shared by the binary and headless runners.

## Modules

Paths are under `src/`. `core/agent/` runtime, event recording, runner, request envelopes, completion assessment | `tools/` handlers, registry, policy, execution
`tools/registry/` admission, dispatch, results, history | `tools/exec_session/` PTY/pipe registry, background slots | `tools/output_spooler/` bounded previews | `tools/source_inspection/` source ledger
`llm/` facade over `vtcode-llm` | `exec/events.rs` re-exports `ThreadEvent` | `prompts/` static + compiled guidance | `compaction/` history/memory | `subagents/matrix/` scheduler workers | `mcp/`, `skills/` plugin policy/loading | `exec_policy/`, `command_safety/` policy layers | `notifications/` OS alerts

## Rules

- Route every tool through `tools/registry`; `shell` and command aliases resolve to `unified_exec`, so never add a parallel dispatch path that bypasses the registry.
- Re-export public APIs from `lib.rs`, keep constants in `config::constants`, providers in `vtcode-llm`, WebMCP in `vtcode-webmcp`.
- Tool names come from `config::constants::tools` (re-export of `vtcode-commons::tool_types::tool_names`); wire `type` values from `vtcode-exec-events::wire_type`/`ThreadEvent::wire_name()`. No raw identity literals.
- Session event sinks are authoritative: preserve ordering, fail closed on saturation, and write recovery/final messages through the canonical `ThreadEvent` path rather than history-only writes.
- Pipe/PTY/Code Mode/MCP children filter credential env vars; overrides cannot re-add them.
- MCP auto-connects only user plugins; workspace plugins need trusted config. `history.persistence = "none"` uses ephemeral events and disables trajectory/ATIF/Open Responses.
- Workspace-controlled lifecycle hooks gate the whole engine until the exact command-set digest is approved; build with `new_with_session_gated` and never add a bypass.
- `apply_patch` validates the turn cwd and every target against the session workspace with symlink-aware containment before mutation, and plugin MCP `command`/`cwd` are never re-resolved at spawn time.
- Request-time history normalization and tool-result clearing are request-only: never mutate durable session history or `ThreadEvent`s, and keep native provider replay windows unpruned.
- Completion requires terminal exit zero after the latest code mutation, required checks bypass result reuse and caches, and edits stay available while verification is pending.
- Treat learned `shell-pattern:` approval keys as opaque so a scoped approval never widens.
- Build and Auto are authority-parity destinations that share the same guards, safety checks, verification gate, budgets, and recovery limits.
- Prompt rules have one home; schemas own mechanics; append+guard share the fresh suffix boundary.

## Gotchas

- Rendering and the inline-session runtime live in `vtcode-tui-runtime`; `vtcode-core` is UI-free and has no `tui` feature. Headless consumers (e.g. `vtcode-acp`) depend on core directly; keep new UI code out of core and put shared protocol types in `vtcode-commons::ui_protocol`.
- Headless fallible work must run inside an awaited async block; an ordinary block does not contain `?` propagation, so errors would skip terminal recording and persistence close.
- There is no per-turn tool-call count budget; explicit `wait` time is excluded from wall-clock accounting instead. Do not reintroduce a call-count ceiling.
- `AgentSessionState.messages` is `Arc<Vec<Message>>`; mutate via `messages_mut()`/`Arc::make_mut` so request and continuation histories stay shared.
- Async setup paths must use Tokio filesystem APIs or `spawn_blocking` for synchronous scans, persistence, or Git work.
- Force-cancel retains a session when direct-child termination is unconfirmed, because direct-child exit does not prove descendant cleanup.
- Read-only intent skips the approval gate, so an allow-listed program name must never be able to write or execute.
- Classifiers recognize `bun x` (repo) plus `npx`/`npm` (foreign tolerance); never drop foreign forms.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-core.md) — read before editing.
