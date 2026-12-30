# Subagents

VT Code subagents let the main session delegate bounded work into child threads with their own context, tool
restrictions, runtime config overlay, and archived history. They are the closest VT Code feature to Claude Code
subagents and Codex subagent workflows, but VT Code keeps its own CLI and runtime semantics.

Subagents help you:

- preserve main-thread context by moving noisy exploration or verification into child threads
- constrain tools for focused reviewers, planners, or debuggers
- reuse project or user agent definitions across repositories
- preload skills, MCP servers, memory, and hooks for specialized work
- inspect delegated child threads with `/agent`
- switch the main session's active primary agent with `Shift+Tab` (see
  [Keyboard Shortcuts](./keyboard-shortcuts.md#agent-and-mode-switching))

VT Code ships with built-in primary agents and subagents, and can also load custom agents from `.vtcode`, `.claude`,
`.codex`, and enabled plugins.

The same agent specification format can describe delegated child agents and primary agents. A subagent is delegated
child work with its own thread. A primary agent controls the main session and changes the request-time instructions,
tools, permission notes, model, and reasoning effort that VT Code applies for subsequent turns.

For new `.vtcode/agents/*.md` files, use VT Code tool ids in frontmatter. Claude-style names such as `Read`, `Grep`,
`Glob`, `Edit`, `Write`, and `Bash` are compatibility imports for `.claude` files, not the recommended VT Code-native
format.

## Built-in primary agents

| Agent         | Default model | Mutates files?           | Purpose                                                                                     |
| ------------- | ------------- | ------------------------ | ------------------------------------------------------------------------------------------- |
| `build`       | `inherit`     | yes                      | Implementation agent for normal build and repair work                                       |
| `auto`        | `inherit`     | yes, classifier-reviewed | Build-oriented agent that routes configured tools through `permissions.auto`                |
| `coordinator` | `inherit`     | delegated only           | Opt-in deterministic matrix scheduling, decisions, and final verification tracking          |
| `plan`        | `inherit`     | no                       | Discussion-first, read-only planning workflow for repository evidence and proposal drafting |
| `duck`        | `inherit`     | no                       | Discussion-first agent for scope, constraints, and trade-offs                               |

Custom project or user specs with the same name override these built-ins using the normal discovery precedence. Use
`mode: primary` for main-session agents, `mode: subagent` for delegated-only definitions, and `mode: all` for
definitions that should support both.

Primary agents replace old behaviour labels: choose `duck` for discussion, `plan` for planning workflow, `build` for
implementation, and `auto` for classifier-reviewed build work.

## Matrix quick reference

Select `coordinator` for durable, explicit local task matrices. The coordinator defines stable task IDs,
instructions, dependencies, workspace access, checks, named resource needs, and required timeouts. Workers perform
execution and verification under inherited sandbox and approval policies. Build behavior remains unchanged.
Explicit permission denials also apply to scheduler-issued verification, even with full-auto grants.

| `matrix` action | Purpose |
| --- | --- |
| `create` with `spec` | Persist explicit tasks and positive resource capacities without launching |
| `start` with `matrix_id` | Freeze the specification and dispatch ready tasks |
| `status` | Inspect queued tasks, resource waits, active attempts, failures, and final verification |
| `pause` / `resume` | Stop dispatch / reconcile durable state before continuing |
| `retry` with `task_id` | Request a coordinator-approved new attempt |
| `cancel` | Stop work terminally; a new matrix is required to execute again |
| `report` | Worker-only outcome/evidence submission; runtime owns task and attempt identity |

Writers exclude all other matrix tasks; readers may overlap. Named pools serialize shared targets or devices.
Active workers are capped at `min(subagents.max_concurrent, 5)`, with the existing default of three. Matrix workers
cannot nest delegation. Discovery delegation is available to the coordinator only while the matrix is idle.

Final success needs every declared check against the fingerprinted final workspace generation. Any source change
reruns complete final verification. Summaries alone do not prove success. Automatic retry is limited to one
interrupted/timeout retry, explicitly `replay_safe` tasks, and confirmed cleanup. Other failures require decisions.
Explicit session resume replays canonical state and reconciles ownership; uncertain surviving processes block reuse.
Replay restores delegation admission during session startup. Internal driver errors allow explicit continuation
after their cause and cleanup are reconciled; user cancellation stays terminal. Submodule commits and tracked
changes participate in verification generations. Completion is delivered while idle without waiting for user input.
See [matrix orchestration](../development/matrix-orchestration.md) for definitions, evidence, and recovery details.

## Built-in subagents

| Agent      | Default model | Mutates files? | Purpose                                                                                                          |
| ---------- | ------------- | -------------- | ---------------------------------------------------------------------------------------------------------------- |
| `default`  | `inherit`     | yes            | General delegated work with inherited tools and config                                                           |
| `explorer` | `small`       | no             | Read-only code search, file discovery, and repository understanding                                              |
| `plan`     | `inherit`     | no             | Read-only planning research and constraint gathering; it emits a proposal for runtime validation and persistence |
| `worker`   | `inherit`     | yes            | Bounded implementation and multi-step execution                                                                  |

Notes:

- `explorer` also matches `explore`
- `worker` also matches `general` and `general-purpose`
- child threads spawn more subagents only when `subagents.max_depth` allows another nesting level (read-only children
  and background subprocesses stay excluded)

Completed child threads are expected to return a fixed Markdown handoff that VT Code can merge back into the parent
session memory:

```markdown
## Summary
- ...

## Facts
- ...

## Touched Files
- ...

## Verification
- ...

## Open Questions
- ...
```

Use `- None` for empty sections. If a child reply does not follow this contract, VT Code preserves the raw summary as
delegation notes but skips structured merge.

## Quickstart

1. Run `/agent`.
2. Choose `Create project agent` or `Create user agent`.
3. VT Code writes a scaffold to `.vtcode/agents/<name>.md` or the canonical user config directory's `agents/<name>.md`.
4. Edit the scaffold. A minimal read-only reviewer looks like this:

```markdown
---
name: code-reviewer
description: Read-only reviewer for correctness, regressions, and test gaps. Use proactively after code changes.
tools: [exec_command, code_search]
permissions:
  default: deny
  allow: [exec_command, code_search]
  ask: []
  auto: []
  deny: [write_stdin, apply_patch]
model: inherit
color: blue
reasoning_effort: medium
maxTurns: 6
memory: project
---

Review recent code changes. Focus on correctness, risky assumptions, missing tests,
and behavior regressions. Return findings in priority order with file references.
```

1. Invoke it with natural language or an explicit mention:

```text
Use the code-reviewer agent on the auth changes
@agent-code-reviewer inspect the auth changes
Spawn a code-reviewer subagent and summarize only the important findings
```

1. Use `/agent threads` to inspect delegated child runs and open completed transcripts. Use `Tab` on an empty idle
   composer when you want to switch the main session to another primary agent.

## Discovery And Precedence

VT Code loads subagents from highest to lowest precedence:

| Priority | Location                                      | Format                | Scope                       |
| -------- | --------------------------------------------- | --------------------- | --------------------------- |
| 1        | `.vtcode/agents/*.md`                         | VT Code markdown      | current project             |
| 2        | `.claude/agents/*.md`                         | Claude-style markdown | current project             |
| 3        | `.codex/agents/*.toml`                        | Codex TOML            | current project             |
| 4        | canonical user config directory/`agents/*.md` | VT Code markdown      | all projects                |
| 5        | `~/.claude/agents/*.md`                       | Claude-style markdown | all projects                |
| 6        | `~/.codex/agents/*.toml`                      | Codex TOML            | all projects                |
| 7        | plugin agents                                 | plugin-provided       | where the plugin is enabled |
| 8        | built-ins                                     | internal              | always available            |

If two definitions share the same `name`, the higher-priority source wins. At the same priority, VT Code-native
`.vtcode` definitions win over imported `.claude` or `.codex` definitions.

## File Formats

### Markdown Agents

Use Markdown with YAML frontmatter in `.vtcode/agents/` or `.claude/agents/`:

```markdown
---
name: debugger
description: Debugging specialist for failing tests, crashes, and broken behavior. Use proactively when something fails.
model: inherit
color: "#4f8fd8"
maxTurns: 8
tools:
  - exec_command
  - write_stdin
  - code_search
  - apply_patch
---

Identify the smallest reproducible failure, fix the root cause, verify the result,
and return a concise summary with any remaining risks.
```

### Codex TOML Agents

VT Code also loads Codex-style TOML agents from `.codex/agents/`:

```toml
name = "reviewer"
description = "Read-only code reviewer for recent changes."
developer_instructions = """
Review modified code for correctness, maintainability, and missing tests.
Return findings in priority order with file references.
"""
model = "gpt-5.6-luna"
model_reasoning_effort = "low"
maxTurns = 6
permissions = { default = "deny", allow = ["exec_command", "code_search"], ask = [], auto = [], deny = ["write_stdin", "apply_patch"] }
```

VT Code reads `developer_instructions` and also accepts `instructions` for compatibility.

Imported Claude-style agent files may still use aliases such as `Read`, `Write`, `Edit`, `Grep`, `Glob`, and `Bash`. VT
Code normalizes those aliases to VT Code tool names when it loads the file. For new VT Code-native agent files, write
the VT Code tool names directly.

### VT Code Tool Names

For `.vtcode/agents/*.md`, prefer the exact VT Code tool ids returned by `vtcode schema tools`.

```bash
vtcode schema tools
vtcode schema tools --name exec_command --name write_stdin --name apply_patch --name code_search
```

Common starting points:

| Use case                    | Recommended VT Code tool ids                                         |
| --------------------------- | -------------------------------------------------------------------- |
| Read-only review            | `exec_command`, advanced `code_search`                               |
| Read plus shell execution   | `exec_command`, `write_stdin`, advanced `code_search`                |
| Write-capable editor        | `exec_command`, `write_stdin`, `apply_patch`, advanced `code_search` |
| File inspection             | shell commands through `exec_command.cmd`                            |
| Explicit user clarification | `request_user_input`                                                 |

Compatibility alias mapping for imported `.claude` agents:

| Claude-style name         | VT Code tool id                      |
| ------------------------- | ------------------------------------ |
| `Read`                    | `exec_command` shell file inspection |
| `Grep`                    | `exec_command` shell `rg` search     |
| `Glob`                    | `exec_command` shell file listing    |
| `Bash`                    | `exec_command`                       |
| `Edit`                    | `apply_patch`                        |
| `Write`                   | `apply_patch`                        |
| `Agent` or `Task`         | `spawn_agent`                        |
| Managed background helper | `spawn_background_subprocess`        |

## Supported Fields

Only `name` and `description` are required.

| Field                                  | Purpose                                                               | Notes                                                                                                                                                                                                            |
| -------------------------------------- | --------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `name`                                 | unique agent identifier                                               | use lowercase letters, digits, and hyphens                                                                                                                                                                       |
| `description`                          | delegation hint for VT Code and the model                             | include phrases like "use proactively" when you want read-only delegation to be attractive                                                                                                                       |
| `mode`                                 | agent availability                                                    | `primary`, `subagent`, or `all`; omitted mode defaults to `subagent`                                                                                                                                             |
| `tools`                                | allowlist of tool names                                               | use VT Code tool ids from `vtcode schema tools`, such as `exec_command`, `write_stdin`, `apply_patch`, or advanced `code_search`; `task_tracker` stays available regardless so agents can always report progress |
| `disallowedTools` / `disallowed_tools` | denylist removed from inherited or allowed tools                      | use the same VT Code tool ids as `tools`; applied before runtime filtering                                                                                                                                       |
| `model`                                | model override                                                        | defaults to `inherit`; also accepts `small`, `haiku`, `sonnet`, `opus`, or a full model id                                                                                                                       |
| `color`                                | TUI color metadata                                                    | optional; accepts simple color names such as `blue`, hex like `#4f8fd8`, or Git-style fg/bg strings such as `white #4f8fd8`                                                                                      |
| `aliases`                              | alternate names for lookup                                            | exact `name` matches still win over aliases                                                                                                                                                                      |
| `reasoning_effort`                     | per-agent reasoning override                                          | `effort` and `model_reasoning_effort` are also accepted                                                                                                                                                          |
| `permissions`                          | granular permission policy                                            | required; set `default` plus optional `allow`, `ask`, `auto`, and `deny` tool lists                                                                                                                              |
| `skills`                               | skills to preload                                                     | primary agents replace the active skill set while selected; subagents preload skills into the child context                                                                                                      |
| `mcpServers` / `mcp_servers`           | MCP servers                                                           | primary agents can add inline providers while active; subagents can use named or inline providers in the child config overlay                                                                                    |
| `hooks`                                | lifecycle hooks                                                       | primary agents support main-session events; subagents support child-thread events                                                                                                                                |
| `memory`                               | persistent memory scope                                               | `user`, `project`, or `local`                                                                                                                                                                                    |
| `background`                           | marks an agent as eligible for the managed background subprocess flow | launch these agents with `spawn_background_subprocess`; `spawn_agent` runs them in-process                                                                                                                       |
| `maxTurns`                             | per-agent turn ceiling                                                | can also be overridden per call                                                                                                                                                                                  |
| `nickname_candidates`                  | preferred thread labels                                               | shown in the `/agent` thread list                                                                                                                                                                                |
| `initialPrompt`                        | default task prompt when the spawn request omits one                  | useful for compatibility imports                                                                                                                                                                                 |
| `isolation`                            | workspace isolation for child agents                                  | `worktree` creates a git worktree under `.vtcode/worktrees/` so the child runs in its own working tree                                                                                                           |

### Field Availability

| Field                                  | Primary agents | Subagents |
| -------------------------------------- | -------------- | --------- |
| `name`                                 | yes            | yes       |
| `description`                          | yes            | yes       |
| Markdown body / instructions           | yes            | yes       |
| `mode`                                 | yes            | yes       |
| `tools`                                | yes            | yes       |
| `disallowedTools` / `disallowed_tools` | yes            | yes       |
| `permissions`                          | yes            | yes       |
| `model`                                | yes            | yes       |
| `reasoning_effort`                     | yes            | yes       |
| `color`                                | yes            | yes       |
| `aliases`                              | yes            | yes       |
| `skills`                               | yes            | yes       |
| `mcpServers` / `mcp_servers`           | yes            | yes       |
| `hooks`                                | yes            | yes       |
| `memory`                               | yes            | yes       |
| `background`                           | no             | yes       |
| `maxTurns`                             | no             | yes       |
| `nickname_candidates`                  | no             | yes       |
| `initialPrompt`                        | no             | yes       |
| `isolation`                            | no             | yes       |

Subagent-only fields describe child-thread launch behaviour. `background` selects the managed background subprocess
flow, `maxTurns` limits a delegated run, `nickname_candidates` label child threads, `initialPrompt` fills in a missing
delegated task, and `isolation` controls workspace isolation (set to `"worktree"` to run the child in a git worktree
under `.vtcode/worktrees/`; `"full"` is reserved and currently rejected). Primary agents run in the main session, so
they do not need child launch defaults, child labels, or a separate background or isolation boundary.

## Model Resolution

VT Code resolves a subagent model in this order:

1. `spawn_agent.model` from the current delegated call
2. the agent file's `model`
3. the parent session model

Special model values:

- omitted `spawn_agent.model` falls back to the agent file's `model`, then the parent model
- `inherit` keeps the parent model even when the agent file sets a different model
- `small` uses the configured small-model tier or a lightweight sibling of the parent model
- `haiku`, `sonnet`, and `opus` map to provider-appropriate siblings of the active provider
- VT Code only honors `spawn_agent.model` when the current user turn explicitly asks for that model; opportunistic
  overrides from the model are ignored
- if `spawn_agent.model` cannot be resolved, VT Code warns, ignores that override, and falls back to the agent file's
  `model` or the parent session model

## Active Subagent Badges

When one or more child threads are active, VT Code shows each active agent name in the TUI header as a full-background
badge.

- Set `color` in the agent definition to control that badge color.
- If the color string includes only one color, VT Code uses it as the badge background and chooses a readable foreground
  automatically.
- If the color string includes both foreground and background, VT Code uses both directly.
- If `color` is omitted, VT Code falls back to a default badge color.

## Control Capabilities

### Tool Allowlists And Denylists

- Use `tools` for an allowlist and `disallowedTools` or `disallowed_tools` for a denylist.
- Prefer the exact VT Code tool ids returned by `vtcode schema tools`.
- For new VT Code-native agent files, do not use Claude-style tool names such as `Read`, `Grep`, `Glob`, `Write`,
  `Edit`, or `Bash`.
- Use the narrowest VT Code tool set that fits the job instead of granting broad umbrella access by default.
- Delegation tools (`spawn_agent`, `send_input`, `wait_agent`, `resume_agent`, `close_agent`) are available to a child
  only while `subagents.max_depth` permits deeper nesting; read-only children never receive them.
  `spawn_background_subprocess` stays unavailable to children at any depth.
- If the agent is effectively read-only, VT Code strips mutating tools at runtime even if they are listed.

### Permissions

Agents use explicit granular permissions. Set `permissions.default` to the baseline decision and use `allow`, `ask`,
`auto`, and `deny` lists for tool-specific policy.

Subagents inherit the parent approval context and cannot broaden it. Primary agents apply their granular policy while
active without changing the saved startup posture.

### MCP Servers

Use `mcpServers` to attach MCP providers to an agent. Subagents can use named providers from the active configuration or
inline providers scoped to the child config overlay. Primary agents can add inline providers while they are active:

```yaml
---
name: browser-reviewer
description: Browser-based primary agent for UI verification.
mode: primary
mcpServers:
  - playwright:
      type: stdio
      command: bunx
      args: ["@playwright/mcp@latest"]
---
```

Plugin-provided agents are safer by default: VT Code ignores `hooks`, `mcpServers`, and permission policy fields when
those fields come from a plugin agent file.

### Persistent Memory

When `memory` is enabled, VT Code uses the same directory scheme for primary agents and subagents:

| Scope     | Directory                                         |
| --------- | ------------------------------------------------- |
| `project` | `.vtcode/agent-memory/<agent-name>/`              |
| `local`   | `.vtcode/agent-memory-local/<agent-name>/`        |
| `user`    | user state directory/`agent-memory/<agent-name>/` |

The directory key is the canonical `name`, not an alias.

For subagents, VT Code creates the memory directory when needed and injects a compact appendix for `MEMORY.md`. Memory
does not automatically add file-write tools, so if the subagent should update memory files you must let it inherit
write-capable file tools or explicitly allow them.

For primary agents, memory is read-only. VT Code looks for the existing `MEMORY.md`, does not create the directory or
file, and appends memory context only when that file is present. Primary-agent memory does not grant extra tools or
permissions.

### Hooks

Agent files can include lifecycle hooks.

Primary agents support these main-session events while selected:

- `UserPromptSubmit`
- `PreToolUse`
- `PostToolUse`
- `PermissionRequest`
- `PreCompact`
- `Stop`
- `Notification`

Primary-agent hooks do not run lifecycle events that belong to the whole session or subagent controller: `SessionStart`,
`SessionEnd`, `SubagentStart`, `SubagentStop`, `task_completion`, and `task_completed`. Put those hooks in
`vtcode.toml`.

Subagent files are best for child-local hooks such as:

- `PreToolUse`
- `PostToolUse`
- `Stop`

Parent-session subagent lifecycle hooks belong in `vtcode.toml`:

```toml
[hooks.lifecycle]
subagent_start = [
  { matcher = "db-agent", hooks = [{ command = "./scripts/setup-db.sh" }] }
]
subagent_stop = [
  { hooks = [{ command = "./scripts/cleanup-db.sh" }] }
]
```

`SubagentStart` and `SubagentStop` match against the agent name and receive payload fields such as `parent_session_id`,
`child_thread_id`, `agent_name`, `display_label`, `background`, `status`, `cwd`, and `transcript_path`.

## Runtime Controls

Subagent runtime behavior lives under `[subagents]` in `vtcode.toml`:

```toml
[subagents]
enabled = true
max_concurrent = 4
max_depth = 1
default_timeout_seconds = 300
auto_delegate_read_only = true
```

Key behaviors:

- `max_depth = 1` keeps nested delegation off by default; set `max_depth = 2` or higher to allow delegated child agents
  to spawn their own children
- `max_concurrent` limits simultaneous child threads at each nesting level
- `auto_delegate_read_only` controls whether VT Code may proactively launch read-only agents without an explicit user
  delegation request

The root session's system prompt carries a `## Subagents` section built from these same values. It lists the
delegable agents (each marked read-only or write-capable), says when to delegate through the `agent` tool, and gives
the effective limits: concurrent children (`min(max_concurrent, 5)`) and whether children may nest. Its spawn policy
follows `auto_delegate_read_only`, so the prompt never invites a spawn the controller would refuse. Up to 8 agents
are listed with descriptions; larger rosters list names only, within the prompt budget. The section is omitted when
the root cannot delegate (`enabled = false`, `max_concurrent = 0`, or `max_depth = 0`). While the coordinator primary
agent is active, each turn swaps the section for a coordinator variant that matches what coordinator discovery accepts:
read-only agents only, and only `spawn`, `wait`, and `close` while the matrix is idle. Switching back restores the
ordinary section.

Tool availability follows the same switch in every entry point: the `agent` tool is present on the root thread of
interactive, `exec`, and `--auto` runs whenever `[subagents] enabled` is true. It is a control-plane tool, so it
bypasses both the `[automation.full_auto].allowed_tools` allow-list and the baseline `vt_code` tool profile, and its
schema is never deferred behind tool search; adding `agent` to `allowed_tools` is harmless but not required. Under a
full-auto allow-list it also needs no approval (headless runs have no one to ask), unless `tool-policy.json` sets it to
`deny`; interactive sessions without full-auto keep the spawn prompt. A finished child hands its own closing answer to
`wait`, not the run report. If the
controller cannot start (for example a malformed custom agent file), the run continues without delegation and logs a
warning. Review runs keep the tool excluded, as they exclude other mutating-capable surfaces.

Delegation never widens the allow-list. While a full-auto allow-list restricts the parent (the `auto` primary agent,
`--full-auto`, `exec`, or `--auto`), every delegated child's tools are capped to that list: a parent allowed only
`exec_command` and `code_search` cannot gain `apply_patch` through a `worker` child. Workflow-coordination tools stay
available to children as they do to the parent. Matrix workers are capped the same way, including the verification
phase: a check needs `exec_command` on the parent's list, or it reports `permission_denied`. Managed background
subprocesses cannot inherit the cap, so `spawn_subprocess` is refused while an allow-list is active; use `spawn`
instead. Background subagents you enabled yourself (the toggle, `auto_restore`, and its crash restart) are
user-initiated and are not refused. A `*` wildcard allow-list imposes no cap.

A running child's transcript is checkpointed to its session archive about every 2 seconds whenever its history
changed. The runner publishes history at each turn boundary and before each tool call, so commentary and earlier
results show even while a long tool call runs. The desktop Subagents tab checks the selected child every 2 seconds and
re-reads the newest page only when the child's row changed (plus once more for the trailing checkpoint), including the
change to a stopped state. Its details show the live activity from the child's thread events, which includes a tool call
or command still in progress. Loading earlier messages pauses following; Refresh resumes it.

### Nested Delegation

`max_depth` controls how deep the delegation tree may grow. A value of `1` (the default) means the root agent may
delegate to children, but children cannot spawn their own subagents. Set it to `2` for one level of nesting (root →
child → grandchild), `3` for two levels, and so on. A value of `0` disables delegation entirely (equivalent to
`subagents.enabled = false`).

Nested delegation is governed by the same depth check that limits the root session: a child agent may call `agent action=spawn`
(and the other `agent` lifecycle actions) only while `depth + 1 <= max_depth` still holds. When the limit is reached the
child's toolset omits the delegation tools entirely, so the depth gate is enforced both at tool exposure and at spawn
time.

Background subprocesses (`spawn_background_subprocess`) stay unavailable to delegated children at any depth. Read-only
agents never receive delegation tools, so a read-only child cannot widen its own permissions by spawning a write-capable
grandchild. Nested worktree isolation is not supported: an `isolation = worktree` subagent at depth > 0 is rejected at
spawn time, since a child-scoped controller already runs inside the parent's worktree. Isolation never fails open:
`isolation = full` is parsed but not implemented yet, so any spawn, background launch, or matrix worker that resolves
such a spec is rejected, and a `background: true` subprocess with `isolation = worktree` is rejected because background
subprocesses run in the parent's workspace.

## Work With Subagents

### Automatic Delegation

VT Code keeps delegation rules simple and deterministic:

- read-only agents may be launched proactively only when `subagents.auto_delegate_read_only = true`
- write-capable agents require an explicit signal in the current user turn

Explicit delegation signals include:

- an `@agent-...` mention
- "use the X agent"
- "spawn"
- "delegate"
- "run in parallel"
- "background subagent" or "background agent"

### Invoke Subagents Explicitly

Natural language usually works:

```text
Use the explorer agent to map the auth module
Delegate this test triage to the debugger agent
Run parallel subagents for API, database, and auth
```

An explicit mention guarantees the selection for that turn:

```text
@agent-explorer inspect the auth module
@agent-github:reviewer check the PR changes
```

VT Code treats a single explicit mention as the selected agent for the turn. If the model later tries to spawn a
different agent, the call is rejected instead of silently switching.

`/agent` can inspect agent definitions and delegated child runs. `@agent-name` is only for subagent-capable definitions;
primary-only agents cannot be invoked with `@`.

### Use A Primary Agent

Press `Tab` on an empty idle composer to cycle the active primary agent. The cycle includes discovered agent specs
marked with `mode: primary` or `mode: all`. Project definitions still take precedence over user definitions, imported
definitions, plugin definitions, and built-ins according to the discovery order above.

When you select a primary agent, VT Code keeps you in the main session rather than spawning a child thread. The active
primary agent is shown in the header.

Primary agents use the same agent definition format:

```markdown
---
name: reviewer
description: Main-session code reviewer for correctness, regressions, and test gaps.
mode: primary
aliases: [review, critic]
color: cyan
tools: [exec_command, code_search]
disallowedTools: [write_stdin, apply_patch]
permissions:
  default: deny
  allow: [exec_command, code_search]
  ask: []
  auto: []
  deny: [write_stdin, apply_patch]
model: inherit
reasoning_effort: medium
skills: [code-review]
memory: project
mcpServers:
  - docs-search:
      type: stdio
      command: vtcode-docs-mcp
hooks:
  lifecycle:
    user_prompt_submit:
      - hooks:
          - command: "$VT_PROJECT_DIR/.vtcode/hooks/review-prompt.sh"
---

Review code in the main session. Focus on correctness, risky assumptions,
missing tests, and project conventions. Do not edit files directly.
```

Use `mode: primary` for agents that should control the main session, `mode: subagent` for delegated child agents, and
`mode: all` for agents that should be available in both places.

Cycling past the last available primary agent wraps back to the first agent.

`@agent-name` remains delegated-child syntax. It does not select a primary agent.

### Create A Custom Primary Agent

To create a custom primary agent:

1. Create a markdown file in `.vtcode/agents/` (project scope) or the canonical user config directory's `agents/` path
   (user scope):

```markdown
---
name: reviewer
description: Code review agent that enforces project conventions.
mode: primary
aliases: [review, critic]
color: cyan
tools: [exec_command, code_search]
permissions:
  default: deny
  allow: [exec_command, code_search]
  ask: []
  auto: []
  deny: [write_stdin, apply_patch]
model: inherit
reasoning_effort: medium
skills: [code-review]
memory: project
hooks:
  lifecycle:
    pre_tool_use:
      - matcher: code_search
        hooks:
          - command: "$VT_PROJECT_DIR/.vtcode/hooks/log-review-search.sh"
---

You are a code review specialist.
Focus on correctness, readability, and adherence to project conventions.
Do not edit files directly; provide actionable feedback instead.
```

1. Set `mode: primary` to make it available as a primary agent (or `mode: all` for both primary and subagent use).
2. Use `tools` to restrict which tools the agent can access.
3. Use `permissions.default` and optional tool lists to define the agent's granular permission policy.
4. Press `Tab` on an empty idle composer to cycle to the new agent.

The agent definition body (below the frontmatter) becomes the agent's runtime instructions when selected.

### Inspect Active Agents In Place

- `/agent` opens the agent manager and the active-agent inspector for delegated child runs in the current session
- `/agent threads` and `/agent active` are aliases for the same in-place inspector flow
- selecting an active child opens a read-only inspector modal; `Esc` closes it and returns to the main VT Code session
  immediately
- `Ctrl+R` reloads the selected inspector, `Ctrl+K` cancels the selected agent, and completed transcripts can still be
  opened in your editor

Approval prompts raised by child runs still include `Source: <label>`. Use `/agent` to inspect that delegated run
without switching the session itself.

### Watching Subagents

Both surfaces show delegated children as soon as the `agent` tool spawns one:

- **CLI**: the `Background` panel opens on its own below the transcript. It lists tasks in two groups, `Subagents` and
  `Commands`, each with its own counts, such as `Subagents · 1 running · 1 failed`. If a picker or prompt is open, the
  panel opens once it closes. It closes as soon as no delegated child is still running, even if the parent turn runs
  on; a new spawn reopens it. A panel you opened yourself, or one whose live view is open, stays up.
  Press `Enter` on a row to replace the main transcript with that task's live view, even while the parent turn is still
  running. The panel stays below it. A subagent shows its task, messages, reasoning, and tool calls with their output,
  including the call that is running now, and a failed one ends with its full error. A command shows its command line,
  directory, process id, and output as it arrives. The view is read-only and follows new rows until you scroll up.
  `Up`/`Down` switch to another task, `PgUp`/`PgDn`, `Home`/`End`, `k`/`j`, and the wheel scroll, and `Esc` or `q`
  returns to the main transcript. Long histories show the newest 400 messages, and long command output shows its first
  and last 8 KiB.
- **Desktop**: the inspector opens on Utilities, then Subagents, unless you are reading another inspector tab or are in
  Zen mode. Each child gets a tab with the agent's color dot and its state; running states shimmer, as in the CLI.
  A new child takes the selected tab unless you are reading one that is still running. The selected tab shows a
  details block (summary and live activity) above the child's read-only transcript, where tool calls appear as one-line
  headlines (`Read Cargo.toml`) between its messages. Collapse the details with the chevron to give the transcript the
  whole pane; the choice holds across tabs. Every `agent` row in the main transcript, spawn included, has a `View`
  link that opens Utilities, then Subagents, on that child's tab.

### Background Subagents And Subprocesses

VT Code can also run a background subagent as a managed child `vtcode` subprocess. This path is separate from foreground
child threads and is now explicitly opt-in:

- background subprocesses are disabled by default
- no default background agent is preconfigured
- `Ctrl+B` first hands an active foreground PTY or pipe command to the unified background-session manager; when no
  foreground command is active, it starts or stops a background subagent only after you enable background mode and set
  `default_agent`
- if background mode is disabled or unconfigured, `Ctrl+B` opens the `Background` panel and
  shows the setup guidance
  instead of launching anything
- `/subprocesses` opens the `Background` panel
- `/config jobs` opens that same unified view (`/jobs` still works as a hidden alias), including raw background
  `exec`/PTY sessions.
- `Alt+S` focuses the same panel quickly from the main session
- while agents or background commands run, an `Agents` row above the composer lists each one with its status, also
  during a turn. A click on the row opens the panel. Finished work stays in the row until the next turn begins
- when background tasks exist, the footer shows a compact badge that names the shortcut for the panel
- in wide layouts, the sidebar shows a single `Background` section instead of separate live-agent and subprocess
  sections
- with an empty composer, `Down` opens the panel; otherwise `Down` keeps its normal history behavior
- the view is compact by default and keeps the transcript visible above; `Ctrl+E` or a title click expands it to ~75%
  of the available height, `Ctrl+E` again collapses it
- pressing the open shortcut again (`Ctrl+B` by default, honoring rebinding) temporarily closes the view without
  discarding entries, selection, or expanded state; a live foreground command keeps priority and is backgrounded
  instead
- inside the panel, `Enter` opens the live view of the selected task, `Alt+O` opens its transcript file, and `Ctrl+X`
  stops it. If a command is still running after that, `Ctrl+X` again forces it to stop. On a finished subagent or
  command, `Ctrl+X` removes the row
- while the composer holds a draft, `Enter` and the `Ctrl` and `Alt` shortcuts belong to the draft until `Up` or `Down`
  selects a row
- on a running command, `Ctrl+R` sends what you type to its stdin; finished commands stay listed until you remove them

Background subprocess state is persisted under `.vtcode/state/background_subagents.json`. On restart, VT Code only
respawns enabled background agents when both `subagents.background.enabled = true` and
`subagents.background.auto_restore = true`.

Terminal completion is event-driven: after a managed record reaches `Stopped` or `Error`, or a user-launched background
exec session is confirmed exited, the parent session receives the terminal status and exit code plus available task
references. VT Code makes a bounded final-output drain before notification and immediately synchronizes the retained
preview and terminal status into the `Background` panel. The panel does not require `/subprocesses refresh` or a manual
`write_stdin` poll to learn the state. A user-requested stop is reported as `Stopped` even when process termination uses
a non-zero signal exit; unexpected non-zero exits remain `Error`. If the parent interaction loop is idle, it adds one
bounded completion note and queues one follow-up reasoning turn. Active model/tool work and queued user input always
win; a completion is deferred to the next boundary, and a direct user command does not create an unrelated automatic
turn.

Add background runtime controls under `[subagents.background]`:

```toml
[subagents.background]
enabled = true
default_agent = "rust-engineer"
refresh_interval_ms = 2000
auto_restore = false
toggle_shortcut = "ctrl+b"
```

Equivalent examples:

```yaml
subagents:
  background:
    enabled: true
    default_agent: rust-engineer
    refresh_interval_ms: 2000
    auto_restore: false
    toggle_shortcut: ctrl+b
```

```json
{
  "subagents": {
    "background": {
      "enabled": true,
      "default_agent": "rust-engineer",
      "refresh_interval_ms": 2000,
      "auto_restore": false,
      "toggle_shortcut": "ctrl+b"
    }
  }
}
```

If you omit `default_agent`, VT Code keeps background mode disabled for launch purposes and treats `Ctrl+B` and
`/subprocesses toggle` as setup entrypoints only.

For a minimal demo pair, see [background-subagent-demo.md](../examples/background-subagent-demo.md) and
[demo-background-subagent.sh](../../scripts/demo-background-subagent.sh).

### Continue Existing Child Work

Delegated child threads keep their own history. VT Code can continue them with follow-up input instead of starting from
scratch. The runtime exposes `send_input`, `resume_agent`, `wait_agent`, and `close_agent` to the model for this
purpose.

Close waits for the owned launch to stop before its concurrency slot is reused. A launch rejected at the concurrency
cap remains failed and can be resumed after a slot becomes available; retry preserves the queued input without
duplicating it.

#### Messaging children with `send_input`

`agent action=send_input` addresses one child (`id`) or broadcasts to up to 16 (`ids`). Each target is handled
independently and reports how its message was accepted; acceptance is not a read receipt:

| Delivery | Meaning |
| --- | --- |
| `live` | The child is running; the message is steered in at its next turn or tool boundary. |
| `queued` | The child is between runs or not started; the message runs next, in order. |
| `started` | The child had finished (or its launch had died); it is relaunched with the message. |
| `interrupted` | `interrupt=true`: the child stops gracefully, then runs the message ahead of earlier queued input. |

Delivery is exactly once. A steer that races the end of a run, or that the runtime admitted but never applied, is
requeued at the front of the child's queue. If a run fails or is aborted, everything steered into it is redelivered,
because that run's history is discarded. A graceful interrupt keeps the partial history. A child that ignores the
stop for 10 seconds is aborted and relaunched with its queued input.

Ordering follows arrival. Interrupt messages run in the order they were sent, after input redelivered from the stopped
run and ahead of plain queued input. Once a stop is requested, plain messages are queued behind the interrupt instead
of being steered into the stopping run.

Unknown or closed targets fail per entry without blocking the others; the call fails only when every target fails.
Bounds are explicit errors, never silent drops: 16 targets, 32 KiB per message, and 32 undelivered inputs per child.
A payload that names `id` or `ids` is never inferred as `spawn`.

#### How the main agent learns results

`spawn` always returns at once with the child's id, whatever `background` is set to. The main agent then gets each
result once, in one of two ways:

- **It waits.** `agent action=wait` blocks the turn until one of the listed targets has a result that the main agent has
  not read, or the timeout expires. A result it already read never hides the others, so repeating the same call
  collects a whole group one by one. `pending_ids` names the targets still to come. An unknown id is returned in
  `unknown_ids` together with the real ones in `known_ids`. When every target was already read, the first result is
  returned again at once.
- **It ends its turn.** Unread results are delivered between turns and start a follow-up turn. The delivery holds a
  short form of each result; `wait` with that id returns all of it at once.

If you stop a running agent, the main agent is told with its next turn, but no turn starts because of it. A `close` that
the main agent makes itself is not reported back. `close` accepts managed subprocess ids too: it waits until the process
has ended, keeps the outcome of a run that had already ended, and refuses a process that another session started, unless
that process is gone. While other agents still work, the note with a finished result says how many.

A headless run (`vtcode exec`) cannot go idle. When the model answers while agents it started still run, VT Code waits
for them, up to `subagents.default_timeout_seconds` for each wait, and gives the model their results for its final
answer. If that time passes, the run finishes with a warning that says how many agents were left. Background commands
are not waited for, because they may be servers that never end.

Commands that a subagent starts belong to its run: they end when the subagent finishes, fails, or is stopped. To keep a
server running, start it from the main agent.

`wait_agent` accepts delegated child thread
ids and managed background subprocess ids (`background-<name>`) in `ids`, or a single one in `id`: launch long-lived
helpers with `spawn_background_subprocess`, then await their `Stopped`/`Error` completion with `wait_agent` when the
main orchestrator needs a synchronous result. Waiting is optional for learning that a managed subprocess finished: the
parent also receives the persisted terminal completion event. `Ctrl+B`, `/subprocesses`, the sidebar, and `Alt+S` remain
the human inspection and termination surface.

## Choose Between Main Thread And Subagents

Prefer the main thread when:

- the task needs frequent back-and-forth
- several phases share heavy context
- the change is quick and local

Prefer subagents when:

- the work is self-contained
- the task produces noisy logs or exploratory output
- you want a tighter tool or permission boundary
- you want to inspect delegated runs or keep a long-lived helper available without leaving the main session

Nested delegation is controlled by `subagents.max_depth`. The default `max_depth = 1` keeps child depth at one level;
raise it when you need deeper delegation. For long-lived parallel teams that outlive a single task, managed background
subprocesses (via `spawn_background_subprocess`) remain the dedicated primitive, and nested delegation within child
agents is scoped by the same depth limit as the root session.

## Related Guides

- [Interactive Mode Reference](./interactive-mode.md)
- [Configuration Guide](../config/config.md)
- [Lifecycle Hooks](../guides/lifecycle-hooks.md)
- [Command Reference](./commands.md)
