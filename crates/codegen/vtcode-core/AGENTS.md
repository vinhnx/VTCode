<!-- markdownlint-disable MD013 -->
# vtcode-core

[Root AGENTS.md](../../../AGENTS.md) | Agent loop, tools, LLM orchestration, safety, prompts, and UI runtime shared by the binary and headless runners.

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

- Output streaming uses proportional-growth throttling plus a 500 ms heartbeat capped at 16 events per turn, not a fixed output event cap; large responses bound backlog rather than wall-clock refresh. Preserve the lossless completion snapshot and the reasoning cap. See [maintainer notes](../../../docs/development/maintainer-notes/vtcode-core.md).
- Rendering and the inline-session runtime live in `vtcode-tui-runtime`; `vtcode-core` is UI-free and has no `tui` feature. keep new UI code out of core and put shared protocol types in `vtcode-commons::ui_protocol`.
- Funnel stages in `execution_facade/`; guards stay in orchestrator.
- Headless fallible work must run inside an awaited async block; an ordinary block does not contain `?` propagation, or errors skip terminal recording.
- There is no per-turn tool-call count budget; explicit `wait` time is excluded from wall-clock accounting instead. Do not reintroduce a call-count ceiling.
- `AgentSessionState.messages` is `Arc<Vec<Message>>`; mutate via `messages_mut()`/`Arc::make_mut` so request and continuation histories stay shared.
- Async setup paths must use Tokio filesystem APIs or `spawn_blocking` for synchronous scans, persistence, or Git work.
- Force-cancel retains a session when direct-child termination is unconfirmed, because direct-child exit does not prove descendant cleanup.
- Quit decisions use fallible `in_progress_exec_sessions_checked`: probe failures are errors, never an empty list masquerading as idle (the plain collector still skips failures for diagnostics).
- Read-only intent skips the approval gate, so an allow-listed program name must never be able to write or execute.
- Broad code-execution allow rules are filtered only inside `evaluate_effective_permissions` for `PermissionDefault::Auto` agents when `permissions.auto.drop_broad_allow_rules` is true; the matcher lives in `permissions/broad_rules.rs` and uses `glob::Pattern` for runtime-equivalent semantics. Do not duplicate the filter in binary/ACP paths, and preserve narrow rules plus non-auto agents such as Plan.
- Classifiers recognize `bun x` (repo) plus `npx`/`npm` (foreign tolerance); never drop foreign forms.
- Blocked-operation steering admission resolves follow-up receipts in memory but defers controls in arrival order; `Accepted` is not a durability acknowledgement, and stop must win over follow-ups in the same drained batch.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-core.md) — read before editing.
