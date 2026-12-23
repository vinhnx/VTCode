# VT Code Tool Specifications

This document describes the public tool surface exposed to VT Code models after the Codex-style tool migration.

## Public Profiles

| Profile          | Tools                                                                                           | Use                                                                                                   |
| ---------------- | ----------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| Default          | `exec_command`, `write_stdin`, `apply_patch`, `search_tools`, `record_decision`, `message_user` | Normal repository work, deferred capability discovery, durable decision notes, and user-facing posts. |
| Advanced VT Code | Default tools plus `code_search`, `web_fetch`, `web_search`, workflow/session tools             | Bounded workspace search plus read-only web research and control-plane coordination.                  |

No `unified_*` schema, alias, hidden public tool, or compatibility profile is available after this migration. Those
names are legacy external schema names only and must not be used in new prompts, config examples, evals, or tool calls.

`web_fetch` and `web_search` are eager on the wire (not deferred) and stay visible in the read-only Planning workflow.
They are read-only network inspection already guarded by SSRF checks, HTTPS enforcement, domain restrictions, and
per-call approval. `curl`/`wget` through `exec_command` are hard-blocked by command safety: read URLs with `web_fetch`
instead of trying to route around the block through a shell command or another provider.

## Default Tools

### `exec_command`

Runs a shell command through the active shell profile. Permission-related fields express stable request intent; the
execution gateway resolves runtime enforcement without changing the model-visible schema.

File edits belong in `apply_patch` rather than shell redirection or in-place editors such as `sed -i`. Expanded
`sandbox_permissions` modes trigger an approval check before the command runs; `require_escalated` and `bypass_sandbox`
also need a non-empty `justification`.

Keep commands static: backticks, `$(...)`, and variable/brace expansion are rejected by command safety. Backticks
inside double quotes still substitute, so use single quotes for literal patterns (for example
`grep -n '```mermaid'`). Quote `=`-leading arguments such as `'==='`: the login shell may be zsh, which expands an
unquoted `=cmd` word to a command path and fails the run.

Required:

- `cmd`: command text.

Common optional fields:

- `workdir`: working directory.
- `tty`: allocate a PTY when the command needs an interactive terminal.
- `yield_time_ms`: how long to wait before returning output.
- `max_output_tokens`: output budget for the response.
- `monitor_filter`: optional case-sensitive substring for pipe runs (rejected for `tty` runs). Matching lines collect
  into a bounded `monitor_digest` on run/wait/poll responses and peek without consuming on `inspect`, so long quiet
  commands cost no full-output polls. At most 256 characters; the digest holds 50 lines / 4 KiB per window with
  drop counts and redacts secrets. Idle sessions surface pending digests as a continuation note through the existing
  background-continuation budgets (at most 8 sessions per tick, round-robin).

Every function tool accepts `output_fields`: an array of up to 32 dotted result paths to keep (for example
`"items.id"`). Paths resolve through nested objects and arrays; other fields are dropped from the returned preview.
Paths name fields, not array indices, and array elements matching no named field are dropped. Spool provenance keys
(`spool_path` and friends), outcome facts (`success`, `error`, `exit_code`), and PTY continuation handles
(`session_id`, `next_wait_args`, …) always survive so trimming can never mask a failure or orphan a running session,
and the result gains an `output_fields_applied` marker. Paths that resolve nowhere are echoed as
`output_fields_missing`, and when nothing resolved the top-level keys ride along as `available_fields` so the next
call can name real fields instead of guessing blind. (Hints ride on object results; normalized direct-call results
are always objects, while raw in-snippet array results project per element without hints.) The field is advertised
in MCP/dynamic tool schemas and
named in runtime guidance; always-eager builtin schemas omit the advertisement to keep the first-request envelope
lean, but the host parses it on every tool.
Projection runs after spooling, so the full oversized output is still on disk — trimming is recoverable. Invalid
shapes (non-array, empty segments, more than 32 paths) are rejected at preflight like a bad `max_output_tokens`. A
tool whose own schema declares `output_fields` keeps host-owned projection off for that call.

Every function tool accepts `max_output_tokens`. It defaults to 10,000 and must be between 1 and 50,000. VT Code spools
the complete output and limits only the model-visible preview. Completed output spools include `spool_line_count` so
targeted shell reads can stay within the available lines without probing beyond EOF. The count includes an unterminated
final line and is omitted while a live spool is pending.

The limit is validated during preflight before dispatch. Omit it to use the 10,000-token default or provide an integer
override in that range; strings, fractions, zero, and values above 50,000 are rejected. Execution-only approval inputs
such as `sandbox_permissions` and `justification` remain explicit `exec_command` arguments and are not injected into
tool descriptions or hidden approval metadata.

Unix-like example:

```json
{"cmd":"rg -n \"ToolProfile\" vtcode-core","workdir":"/repo"}
```

PowerShell example:

```json
{"cmd":"Select-String -Path vtcode-core/**/*.rs -Pattern ToolProfile","workdir":"C:\\repo"}
```

### `write_stdin`

Sends input to a live session created by `exec_command`.

Required:

- `session_id`: identifier returned by a still-running command.
- `chars`: bytes or text to send.

Example:

```json
{"session_id":42,"chars":"q"}
```

### `apply_patch`

Applies a freeform patch through VT Code's workspace-boundary and edit-safety checks. Use it for file edits, additions,
moves, and deletions when the model has the patch tool. Successful responses include a bounded `diff` array with one
entry per planned file (`path`, `operation`, bounded unified `content`, and available `additions`/`deletions`); no-op
entries are marked `is_empty`. The legacy single-file `diff_preview` response is normalized to this same shape by the
terminal and session renderers.

Every `apply_patch` path, including move sources and destinations, must be workspace-relative. Absolute paths, `..`, and
traversal-like path forms are rejected; resolution also rejects an in-workspace symlink that leads outside the workspace
before any patch mutation begins.

After several effective mutations, anti-blind-editing temporarily allows reads, inspection, task tracking, and
verification while blocking further workspace mutations until a verification command completes.

The checkpoint is cleared only by a successful verification command. Inspection, link checks, and `git diff --check` are
useful diagnostics but do not prove that the requested build or tests pass. Failed mutations do not count as effective
mutations, and a blocked turn remains blocked even when its recovery response is published successfully. The recovery
response identifies the reason: pending verification includes `cargo check --locked` and the relevant
`cargo nextest run` guidance; context-capacity recovery says that completed outputs were retained and suggests resuming
after reducing context or switching models; other blocked turns receive a generic retry handoff.

Example:

```diff
*** Begin Patch
*** Update File: README.md
@@
-old text
+new text
*** End Patch
```

### `search_tools`

Searches the session tool catalog by name and description, so the model can find tools whose definitions are deferred
(for example `code_search`, `web_fetch`, `web_search`, `cron`, and MCP server tools). `query` is required; `limit` is
optional (1–25, default 5), and `detail_level` accepts `name`, `name_description` (default), or `full`. Deferred matches
are listed in `expanded_for_next_segment` and become callable on the next request segment. The `mcp` tool's
`action=search_tools` is narrower: it searches only tools exposed by configured MCP servers, honors `limit` up to
25, and bounds server descriptions to the same 512-character cap as the session catalog so discovery cannot leak the
token tax deferred loading removed.

```json
{"query":"GitHub pull request review","limit":5,"detail_level":"name_description"}
```

### `message_user`

Posts Markdown to the user's conversation as an explicit post. Plain assistant text is the visible reply channel —
progress, findings, and answers belong there; `message_user` is optional, and `final: true` marks the closing
answer. `text` is required (1 to 8,000 characters); `final` is optional and defaults to `false`.

- A non-final post renders as an agent message and records a `user_message` thread item; the turn keeps running.
- `final: true` is the closing answer. The interactive loop ends the turn after the post, and
  `TurnCompleted.final_response_item_id` points at the `user_message` item. Headless runs (`vtcode exec`) treat the post
  as a completion candidate, so tracker and verification gates still apply before the task completes.
- Restored desktop sessions show each post in place of its tool result, and a final post closes its archived turn.

The tool is auto-allowed, never parallel, and not available while the Planning workflow is active or to subagents,
whose output goes to their parent instead.

```json
{"text":"Fixed the flaky test: the fixture now waits for the port.","final":true}
```

## Web Research

`web_fetch` takes a required `url` and optional `prompt`, `max_bytes`, and `timeout_secs`. It fetches a remote HTTP(S)
URL and returns a bounded preview plus a temp file for the full content. `web_search` takes a required `query` and
optional `max_results`; it uses keyless DuckDuckGo HTML search and returns ranked results. Both carry an approval
requirement and separate domain controls (`tools.web_fetch.mode` defaults to `Restricted`, which blocks private hosts
and sensitive domains). A denied URL is a terminal result: report it and ask the user to review the approval and
domain settings rather than retrying through another route.

## Advanced Code Search

`code_search` is available only when the advanced VT Code profile is enabled. It accepts exactly five inputs:

- `query` is required and searched literally. A wholly lower-case query is case-insensitive; a query containing an
  upper-case character is case-sensitive.
- `path` optionally limits the search to one workspace file or directory.
- `file_types` optionally limits results by language name or common extension.
- `result_types` optionally selects `definition`, `usage`, `text`, or `path`.
- `max_results` optionally sets the returned limit from 1 to 100. It defaults to 20.

Definitions are recognised declarations with an exact matching name. Usages are exact syntactic identifiers outside
recognised declaration names. They are not resolved references, so an unrelated identifier with the same spelling may
appear. Text results cover comments, strings, prose, configuration, and other unclassified content. Path results match
existing filenames or paths.

Omit `result_types` to search all four categories. Results are ordered by category, then source location.
`truncated: true` means the bounded search may have more candidates; it does not report an exact repository-wide total.
Narrow `path`, `file_types`, or `result_types` in another call.

Example:

```json
{"query":"ToolProfile","path":"vtcode-core","file_types":["rust"],"result_types":["definition","usage"],"max_results":20}
```

Use `code_search` for symbol definitions and usages, and `exec_command` with `rg` for arbitrary text patterns.

## File Inspection

The default profile has no public `read_file` or `write_file` tools. This matches the Codex core finding: file
inspection uses shell commands, internal filesystem affordances, or MCP tools when present, and edits use `apply_patch`.

Read-only delegated children, such as `explorer`, are the one exception. They have no `exec_command`, so they receive
`read_file` and `list_files` next to `code_search`. No other session can see or call these two tools.

Examples:

```json
{"cmd":"sed -n '1,120p' docs/tools/tool_specs.md"}
```

```json
{"cmd":"rg --files docs | sort"}
```

Separately named non-default file tools may be added later only if a concrete use case justifies them. They must not
reuse a legacy `unified_*` name.

## Platform Profiles

VT Code selects the model-facing shell guidance from `agent.shell_prompt_profile`.

| Platform       | Default profile | Guidance                                              |
| -------------- | --------------- | ----------------------------------------------------- |
| Linux          | `unix_like`     | Use Unix-like shell commands in `exec_command.cmd`.   |
| macOS          | `unix_like`     | Use BSD-compatible flags where BSD tools differ.      |
| WSL            | `unix_like`     | Recommended route for Unix-like workflows on Windows. |
| Native Windows | `powershell`    | Use native PowerShell syntax.                         |

The setting accepts `auto`, `unix_like`, or `powershell`. It controls prompt examples and expected command syntax only.
VT Code does not translate GNU flags for macOS BSD tools, and it does not translate Unix commands to PowerShell.

## Migration From Removed Schemas

External users of the removed legacy schemas must update their calls directly:

| Removed legacy schema                           | Replacement                                                                                                 |
| ----------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `unified_exec` run                              | `exec_command`                                                                                              |
| `unified_exec` session input                    | `write_stdin`                                                                                               |
| `unified_file` patch or edit                    | `apply_patch`                                                                                               |
| `unified_file` read or write                    | Shell commands through `exec_command.cmd` by default, or separately named non-default tools if added later. |
| `unified_search` text search                    | `rg` or `grep` through `exec_command.cmd`                                                                   |
| `unified_search` search                         | `code_search` in the advanced profile, using its five query-led inputs                                      |
| `unified_search` web, skills, errors, discovery | Separate tools only where those affordances are retained.                                                   |

Short replacements:

```json
{"cmd":"rg -n \"struct ToolRegistration\" vtcode-core"}
```

```json
{"query":"ToolRegistration","path":"crates/codegen/vtcode-core/src/tools","file_types":["rust"],"result_types":["definition"]}
```

## Related Docs

- [Tool Registry Guide](../guides/tool_registry.md)
- [Execution Policy](../development/execution_policy.md)
- [Grep Tool Guide](../development/grep-tool-guide.md)
- [AI Tool Surface Migration](../development/ai-tool-surface-migration.md)
