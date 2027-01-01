# Agent Platform 2027: Gap Analysis and Roadmap

This document compares VT Code (snapshot: `main` at `3d04668e2`, 2026-12-05) against the six pillars of the external
"Agent platform 2027" blueprint (a third-party essay; local notes in `Coding Agent Blueprints.md`). It answers three
questions per pillar: what exists, how close it is, and what to build next. It is a planning document, not a commitment;
items move into implementation plans one at a time.

Fit scale: **Strong** (target mostly met), **Partial** (foundations exist, key piece missing), **Weak** (little or
nothing), **Out of scope** (conflicts with VT Code's local-first design today).

## Summary

| #   | Pillar                                   | Fit      | Highest-leverage next step                                       |
| --- | ---------------------------------------- | -------- | ---------------------------------------------------------------- |
| 1   | Session vs conversation                  | Partial  | Typed user-message item + tool; conversation projection          |
| 2   | Agents as isolated actors                | Weak     | Enforce `IsolationMode::Full`; sandbox agent-authored extensions |
| 3   | N agents to M computers                  | Weak     | Make `SandboxPolicy::ExternalSandbox` executable (Docker first)  |
| 4   | RBAC filesystem + VCS                    | Partial  | Per-agent sandbox writable roots; principal-aware rules          |
| 5   | Code-defined swarms, definition/instance | Strong   | Declarative swarm files on top of the matrix runtime             |
| 6   | Inbox of approvals and questions         | Partial  | Cross-session inbox in desktop backed by `InteractionRegistry`   |

Recommended order: **P0** security hole in pillar 2/4, then pillar 6 inbox and pillar 1 conversation layer (they share
the same protocol work), then pillar 5 swarm files, then pillar 3 environments.

## 1. Separation of session and conversation

**Target.** The user reads a conversation (Slack-thread level). Content meant for the user is posted through a dedicated
tool call. The raw session (tool calls, traces) is an inspector, like reading source code.

**What exists.**

- One flat event contract: `ThreadEvent` (`crates/common/vtcode-exec-events/src/lib.rs`) with `ThreadItemDetails`
  variants `AgentMessage`, `Reasoning`, `Decision`, `CommandExecution`, `ToolInvocation`, `FileChange`, and others
  (`items.rs`). User text is plain `AgentMessageItem { text }`.
- `AssistantPhase::{Commentary, FinalAnswer}` (`crates/codegen/vtcode-llm/src/provider/message/mod.rs`) is recorded
  per response (`src/agent/runloop/unified/turn/context/response_handling.rs`).
- Desktop already folds each turn into an activity group, keeps the `final_answer` row visible, and shows
  `TurnWorkSummary` (work done, time, line deltas) on the collapsed header (`vtcode-desktop/src/desktop/transcript/turn.rs`).
  The `InspectorTab` set (Changes, Files, Activity, Tasks, Output, Plan) is a partial session inspector.
- `record_decision` emits a structured `DecisionItem`; it is the nearest "structured post", but it carries rationale,
  not user content.

**Gaps.**

- No tool for the agent to post user-facing content; no `ThreadItemDetails` variant for it.
- Separation depends on the provider emitting a phase. Without one, rows are marked ambiguous and nothing collapses.
- `SessionSnapshot` (`vtcode-core/src/utils/session_archive/snapshot.rs`) stores trace and user view in one record;
  there is no persisted conversation projection.
- The TUI has no per-turn disclosure or inspector; only thinking runs collapse.

**Roadmap.**

1. Add `ThreadItemDetails::UserMessage` (summary, body, attachments such as changed-file refs) and a `message_user`
   tool registered in `vtcode-commons/src/tool_types.rs`, with prompt guidance and a schema in
   `vtcode-utility-tool-specs`. Keep it in the always-on core tool set, which is small today (5 tools).
2. Define the conversation as a pure projection over `ThreadEvent`: `UserMessage` items, user turns, and resolved
   interactions. Free assistant text becomes commentary when a turn has a `UserMessage`; fall back to `FinalAnswer`
   phase, then to the last assistant message, so providers without phases still work.
3. Persist the projection beside the archive (`.vtcode/sessions/<id>/conversation.jsonl`) so lists, search, and remote
   surfaces read it without loading the trace.
4. TUI: reuse the projection to render a conversation view, with the raw trace behind a toggle.

Constraint: do not create a parallel event type. The new item extends `ThreadEvent`, and the projection is derived.

## 2. Agents as actors

**Target.** Each harness runs as an isolated actor (own mailbox, state, lifecycle), so different loop implementations
and agent-written hooks or extensions can run side by side safely.

**What exists.**

- `SessionRuntime` trait with `UnifiedSessionRuntime` and `CodexSessionRuntime` implementations; one is chosen per
  session.
- `AgentRuntime` has an inbound steering channel (`RuntimeControl::{Continue, Resumed, StopRequested}`), the only
  mailbox-like input.
- `SubagentController`: semaphore admission, depth limits, cancellation. Foreground children are `tokio::spawn` tasks
  with a `queued_prompts` queue; background children are subprocesses of the same binary with state in
  `.vtcode/state/background_subagents.json` and one restart.
- `vtcode-memory`: append-only `events.jsonl` per session plus a cross-process file mailbox with at-least-once
  delivery (`mailbox.rs`).
- Scheduler (`vtcode-core/src/scheduler/`): cron, interval, one-shot; durable store; launchd/systemd service. Actions are
  only `Prompt` or `Reminder`.
- Hooks: 12 lifecycle events, `Command` kind only, run as `sh -c` with timeout and process group; workspace hooks need
  digest approval.

**Gaps.**

- No actor abstraction: no typed mailbox, no supervision tree, children share parent memory.
- `IsolationMode::Full` parses (`vtcode-config/src/subagents/parse.rs:372`) but the runtime only honors `Worktree`
  (`controller_spawn_run/mod.rs:782`). A spec that asks for full isolation silently gets none.
- Subagents always use `AgentRunner`; a spec cannot choose a `SessionRuntime`.
- Hooks and skills run with full user privileges, outside the OS sandbox.
- **Security gap (P0).** `is_protected_write_path` (`vtcode-core/src/permissions/mod.rs:684`) exempts
  `.vtcode/agents/`, `.vtcode/skills/`, `.vtcode/commands/`, and `.agents/skills/` from the protected-path prompt. An
  agent can write a new agent definition (with its own `tools`, `permissions`, `hooks`) or skill, and it takes effect at
  the next discovery with no review. This is a privilege-escalation path for self-extending agents.
- Triggers are time-based only: no file, webhook, or git-event listeners feed agent runs.

**Roadmap.**

1. P0: gate agent-authored definitions. Either remove the exemption or keep it but mark new or changed definitions
   "pending" until the user approves a digest, reusing the hook digest-approval flow. Add adversarial tests: an agent
   writes a definition that widens `permissions` or adds `hooks`.
2. Fail closed on `IsolationMode::Full`: reject the spawn with a clear error until it is implemented, then implement it
   as the existing background-subprocess path plus an OS sandbox profile.
3. Promote the background child into a minimal actor: typed message enum over the existing `vtcode-memory` mailbox,
   explicit lifecycle states, supervisor restart policy in config. No new top-level harness subsystem: config lives under
   `agent.harness`.
4. Run hooks through the sandbox-aware launch path with a read-only default policy.
5. Listeners: add `ScheduleAction`-style trigger sources (file watch, inbound webhook via the A2A server) that enqueue a
   `Prompt`. Reuse the scheduler store and caps.

## 3. Environments and computers (N agents to M computers)

**Target.** Agents use the local machine plus cloned, checkpointed cloud sandboxes, and provision them themselves.

**What exists.**

- Local OS sandbox: Seatbelt, Landlock, Windows restricted token, seccomp, network allowlist proxy.
- `ExternalSandboxConfig` (Docker, MicroVM) exists in config, but execution rejects it: "Sandbox policy 'external' is
  not supported by local command-session execution" (`tools/registry/executors/sandbox_runtime.rs:645`).
- Git worktrees per subagent (`.vtcode/worktrees/<name>`, branch `loop/<name>`) with a diff, verify, and merge
  reconciler.
- Per-turn checkpoints via `filesnap` with `RevertScope::{Conversation, Code, Both}`.

**Gaps.**

- No remote or container execution target for agents, no environment registry, no clone or fork of an environment, no
  agent-driven provisioning. Checkpoints cannot leave the machine.
- Sandbox policy is global, not part of `SubagentSpec`.

**Roadmap.**

1. Implement `ExternalSandbox` for Docker: exec via the existing command-session path inside a container mounted on
   the subagent's worktree. Treat it as an adversarial boundary (mount escape, env leakage, fail closed when Docker is
   missing).
2. Add `environment` to `SubagentSpec` (`local`, `worktree`, `container:<profile>`), resolved by one
   `EnvironmentProvider` trait. Remote providers (SSH host, cloud sandbox) come later behind the same trait.
3. Export a checkpoint as worktree branch plus snapshot bundle so an environment can be cloned from it.

This pillar is the largest and least aligned with VT Code's local-first design. Do it after pillars 1, 5, and 6.

## 4. RBAC-ed filesystem and VCS

**Target.** Access control attached to paths, with principals (agent, human, turn initiator); directories versioned
with git or jj.

**What exists.**

- `AgentPermissionsConfig { default, allow, ask, auto, deny }` with path specifiers like `read(/src/**/*.rs)`; global
  deny is a hard ceiling over agent rules (`vtcode-core/src/permissions/mod.rs`).
- Protected dot-directories, dotfile guardian with audit log, per-tool policy file, out-of-band approval files.
- Per-agent memory directories (`.vtcode/agent-memory/<agent>`).
- jj appears only as a `jj(change_id)` variant in the trace VCS enum (`vtcode-exec-events/src/trace.rs`).

**Gaps.**

- Rules attach to agent configs, not directories. No principal model: a turn started by a scheduler, a peer session,
  or a human gets the same rights.
- Rules are checked at tool-call level only. The OS sandbox uses one writable root (the workspace) for every agent
  (`sandbox_runtime.rs:187`), so a shell command can write outside the agent's rule scope.
- No jj operations.

**Roadmap.**

1. Compile each agent's `write`/`edit` allow rules into sandbox `writable_roots`, so the OS enforces what the rules
   say. Intersect with the parent, never widen.
2. Add a `TurnOrigin` (user, scheduler, peer session, subagent parent) to turn context and allow rules to match on it.
   Default: non-human origins cannot auto-approve `ask` rules.
3. Optional directory policy file (`.vtcode/access.toml`) layered under global deny. Defer until 1 and 2 show demand.
4. jj: add a VCS backend trait for worktree create, diff, and merge; git stays the default. Low priority.

## 5. Code-defined swarms; definition separate from instance

**Target.** Bespoke agents restricted to minimal tools, defined in code or files, separate from running instances.

**What exists (strongest pillar).**

- `SubagentSpec` is the definition: tools allow-list, `disallowed_tools`, model, permissions, skills, MCP servers,
  hooks, isolation, memory, `max_turns`. Loaded from `.vtcode/agents`, `.claude/agents`, `.codex/agents` (project and
  user), plugins, and CLI.
- Instances are separate: `ChildRecord`, `BackgroundRecord`, `SubagentStatus`, driven by `spawn_agent`, `send_input`,
  `wait_agent`, `resume_agent`, `close_agent`.
- Child tools = parent tools intersected with the spec allow-list, minus denials.
- The default interactive agent exposes 5 core tools (`apply_patch`, `exec_command`, `record_decision`, `search_tools`,
  `write_stdin`) with progressive disclosure, pinned by a census test.
- Matrix runtime: `MatrixSpec` fan-out with persisted snapshots; `coordinator` agent restricted to orchestration tools.

**Gaps.**

- Swarm topology is built by the LLM through the `matrix` tool at runtime; there is no file that declares agents, edges,
  and handoff rules.
- Instances are scoped to the parent session; they cannot be addressed by name across sessions.

**Roadmap.**

1. Swarm definition files (`.vtcode/swarms/<name>.toml`): reference agent definitions, declare tasks and dependencies,
   compile to `MatrixSpec`. Run via `vtcode swarm run <name>` and from the scheduler.
2. Stable instance addressing (`agent://<session>/<name>`) over the `vtcode-memory` mailbox, which already fails closed
   for dead sessions.

## 6. Inbox of approvals and questions

**Target.** Users act from a focused inbox of approvals and questions across all work, with tenant-specific review
apps, instead of reading threads.

**What exists.**

- `InteractionRequest` (Approval, PlanApproval, Question, Choice) keyed by session and turn
  (`vtcode-desktop-protocol/src/interaction.rs`), and `InteractionRegistry` already tracks pending interactions across
  sessions.
- Events: `PermissionRequested`/`Resolved`, `PlanApprovalRequested`/`Resolved`; `request_user_input` tool.
- Desktop notifications with deep links for permission and question events.
- MCP Apps `ui://` resources render as static previews; the interactive tier has no engine yet
  (`vtcode-desktop/src/desktop/view/mcp_app.rs`).

**Gaps.**

- `InteractionPanelState` holds one interaction, for the selected session only. `notify_agent_activity` returns early
  for non-selected sessions (`vtcode-desktop/src/desktop/view/backend_events.rs:191`, `:223`), so background sessions
  that block on a question do not surface.
- `SessionSummary` has no pending-interaction count, so the sidebar cannot badge sessions that need attention.
- No remote answer surface (web, mobile, chat).
- No interactive app runtime for custom review UIs.

**Roadmap.**

1. Add `pending_interactions` to `SessionSummary` and badge sidebar sessions.
2. Desktop Inbox view: list every pending `InteractionRequest` from `InteractionRegistry`, answer inline, deep-link to the
   session. Remove the selected-session filter for interaction notifications.
3. Pair the inbox with pillar 1: each inbox item shows the latest `UserMessage` for context instead of the raw trace.
4. Later: expose the inbox over A2A or WebMCP for remote answering; interactive MCP Apps as review apps.

**Status (2026-12).** Step 1 shipped as `SessionSummary.needsAttention` with sidebar badges. Step 2 is deferred: each
desktop window's server runs one session at a time and blocks session switching during a turn, so every pending
interaction belongs to the visible session and an inbox would always be empty. Build it together with concurrent
sessions in one desktop server.

## Cross-cutting rules for every item

- Extend `ThreadEvent`; do not add parallel event types.
- Harness config stays in `agent.harness`, `automation.full_auto`, `context.dynamic`.
- Every boundary change (definitions, hooks, sandbox, environments) ships adversarial regression tests and fails closed.
- Each shipped feature updates user docs, prompt guidance, and tool schemas.

## Proposed sequence

| Phase | Items                                                                   | Size |
| ----- | ----------------------------------------------------------------------- | ---- |
| P0    | Gate agent-authored definitions and skills; fail closed on `Full`       | S    |
| P1    | Inbox (pending counts, inbox view, notification fix)                    | M    |
| P1    | `UserMessage` item + `message_user` tool + conversation projection      | M    |
| P2    | Per-agent sandbox writable roots; `TurnOrigin`                          | M    |
| P2    | Swarm definition files compiled to `MatrixSpec`                         | M    |
| P3    | Background child as actor; sandboxed hooks; event-trigger listeners     | L    |
| P3    | Docker `ExternalSandbox`; `environment` in `SubagentSpec`               | L    |
| Later | Remote providers, checkpoint export, jj backend, interactive review UIs | XL   |
