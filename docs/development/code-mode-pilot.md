# Code Mode Pilot (Experimental)

Status: experimental, off by default. Enable via config or env:

```toml
# vtcode.toml
[tools.code_mode]
enabled = true
```

```sh
VTCODE_EXPERIMENTAL_CODE_MODE=1 vtcode
```

Precedence: the env var is the final override — it wins over an explicit
`[tools.code_mode] enabled` value. The effective flag is resolved once per
session in `ToolRegistry::apply_config_policies` (`config OR env`) and
cached on the registry, so the runtime state is auditable and does not
re-read the process environment on the hot path.

## What it is

Code Mode lets the agent write one Python 3 or Node.js snippet that composes
many tool calls (loop, filter, branch, aggregate) inside the sandbox and
returns only the shaped result, instead of paying one model round trip per
tool call. The snippet calls tools as typed local functions over an IPC
channel; intermediate data never enters model context.

## When to use it

Use Code Mode for 3+ dependent tool calls, repeated cross-file edits with one
transform, and parallel independent reads. Prefer direct tools for single
calls (snippet startup costs more) and for destructive or approval-sensitive
ops (each direct call gets its own approval decision).

## How it works in VT Code

- `exec/code_mode.rs`: typed SDK generation, progressive discovery helpers,
  env-flag parsing, `DENIED_INNER_CALLS` fail-closed gate, `CodeAuditRecord`
  JSONL audit.
- `vtcode-config core/tools.rs`: `[tools.code_mode] enabled`
  (`CodeModeConfig`, default off) parsed from `vtcode.toml`; canonical env
  name in `constants::env_vars::VTCODE_EXPERIMENTAL_CODE_MODE`.
- `exec/code_executor.rs`: snippet runner (temp file under
  `.vtcode/code_temp`, IPC dir `.vtcode/ipc`, 30s timeout, 10MB output cap,
  `validate_code_safety` pre-screen).
- `tools/registry/executors/mod.rs::execute_code`: loop entry point; refuses
  unless the registry-cached effective flag is set.
- `tools/registry/policy_facade.rs::apply_config_policies`: resolves the
  effective flag (`config OR env`) once per session and caches it on the
  registry; fresh registries are fail-closed until this runs.
- Audit trail: `<workspace>/.vtcode/logs/code_mode_audit.jsonl` records the
  code hash, language, inner-call names, exit status, and duration per run.

## Snippet authoring

The generated SDK ships typed wrappers (real parameter names from each
tool's JSON schema, for MCP tools and builtins alike) plus progressive
discovery on the `mcp` object, so the model pulls definitions on demand
instead of loading the full catalog. Discovery ranks with the same BM25
engine as the session `search_tools` catalog (snake_case name segments
match natural-language terms), and returned descriptions are bounded the
same way catalog summaries are (512 characters for MCP server text):

```python
candidates = mcp.search("file list")
spec = mcp.describe("unified_file")

# Compose: one snippet, many tool calls, one round trip.
files = unified_file(action="list", path="src")
sizes = {f: unified_file(action="stat", path=f)["size"] for f in files}
result = {"big": [f for f, s in sizes.items() if s > 10_000]}
```

## Approval model

A snippet's inner calls run under the outer `execute_code` approval: the user
approves the plan, not each step. Nested code execution (`execute_code`,
`exec_command`) and session-lifecycle tools (`spawn_agent`,
`spawn_background_subprocess`, `close_agent`, `send_input`, `wait_agent`) are
denied fail-closed inside snippets, including namespaced variants. Direct
agent use of those tools is unaffected. Approval-hook timeouts fail closed:
if the outer approval cannot be obtained, the snippet never runs.

## Limitations

- No resume of an interrupted snippet; the 30s wall clock and 10MB output cap
  apply (long-running work stays on direct tools).
- Python 3 / Node.js interpreters must be present on PATH.
- Transcript shows the plan result plus audit entry, not a per-inner-call
  diff stream (no new ThreadEvent variant in the pilot, deliberately, to
  avoid the multi-crate exhaustive-match blast radius).
- MCP inner calls share the `execute_mcp_tool` path with direct calls;
  per-inner-call approval granularity is a non-goal for the pilot.
- In-snippet calls strip and apply host `output_fields` in dispatch
  (against the raw inner result; a tool declaring its own `output_fields`
  keeps server semantics). Python typed wrappers carry a synthetic
  optional `output_fields` parameter omitted when unset; JS wrappers pass
  it inside the args object. Edge: a server parameter whose sanitized
  Python name collides (`output-fields` -> `output_fields`) suppresses the
  synthetic — use `mcp._call_tool(...)` with an explicit
  `"output_fields"` key for host projection there.

## Eval plan (direct vs Code Mode)

Run each task twice (direct tools vs Code Mode snippet) and compare model
round trips, intermediate input tokens, wall latency, and success:
repeated-edit (same transform across N files), search-filter-read (search,
filter by predicate, read subset), parallel-reads (N independent reads).
Ship criterion: fewer round trips plus less intermediate context at success
parity, with no regression on single-tool tasks.
