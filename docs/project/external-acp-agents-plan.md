# External ACP Agents: Gemini CLI and Antigravity

Status: implemented 2026-12-09; §16 follow-ups closed 2026-12-10
Owner: TBD
Created: 2026-12-07
Related: [ACP integration](../acp/acp_integration.md), [Codex app-server](../config/models.md),
[Zed ACP guide](../guides/zed-acp.md), [OAuth authentication](../guides/oauth-authentication.md)

## 1. Decision

Build **one** generic ACP client runtime in the VT Code binary and register two presets:

| Provider id | Preset | Child command | Loop owner |
| --- | --- | --- | --- |
| `gemini-cli` | Gemini CLI | `gemini --acp` | Gemini CLI |
| `antigravity` | Antigravity CLI | `agy acp` | Antigravity CLI |

VT Code acts as the ACP **client**: it spawns the unmodified vendor binary, forwards prompts,
renders session updates, and answers permission requests. The agent keeps its own authentication,
model selection, tools, sandbox, and quota accounting.

**2026-12-10 amendment:** the `gemini-cli` preset was removed by user decision (no smoke-test path;
the Google focus is `antigravity` only). Its Gemini-only filesystem proxy went with it. `copilot-cli`
remains supported. The `codex-acp` adapter was installed and probed on 2026-12-10: the old
`@zed-industries/codex-acp` 0.16.0 fails before the first turn completes (rpc -32603). Later the
same day a re-audit enabled the preset on the new `@agentclientprotocol/codex-acp` adapter, which
passes a real turn through VT Code (§2.7). The `claude-code` preset was removed the same day on legal grounds (§2.7). `pi` stays
deferred below its 0.99 floor; the `pi` preset was removed the same day by scope decision: only AI
providers' own harnesses are wrapped (§2.7).

This mirrors the existing Codex sidecar (`src/codex_app_server/`) and reuses
`vtcode_acp::StdioTransport`, which is already protocol-agnostic.

## 2. Legal constraints (hard requirements)

These are product requirements, not advisory notes. Any implementation that violates them must be
rejected in review.

### 2.1 Permitted

Google Antigravity Additional Terms, clause 6, fetched 2026-12-07 from
<https://antigravity.google/terms/>:

> However, running the unmodified Antigravity harness through its supported interfaces—such as
> wrapping it with a third-party user interface (e.g., via agent client protocol), calling it as a
> tool or subagent from another harness, using the Antigravity CLI in headless mode, or configuring
> it through supported customization and extension mechanisms (such as custom agents, MCP servers,
> skills, rules, hooks, plugins, or supported prompt extensions)—is permitted.

The Antigravity FAQ repeats this and adds the sanctioned alternative for direct model access:
<https://antigravity.google/docs/faq/>

> To connect a third-party coding agent directly to Gemini models outside Antigravity, use a Gemini
> API key from Google AI Studio or Gemini Enterprise Agent Platform.

Gemini CLI documents ACP mode as a supported integration surface in the official repository
(`docs/cli/acp-mode.md`): "ACP … mode is a special operational mode of Gemini CLI designed for
programmatic control, primarily for IDE and other developer tool integrations." Gemini CLI is
listed in the ACP Agent Registry.

### 2.2 Prohibited

| Prohibited behavior | Source |
| --- | --- |
| Reading Antigravity OAuth tokens / entitlements and calling Google APIs from VT Code | Antigravity Terms §6(a) |
| Repurposing the Antigravity harness as a raw model proxy for VT Code's own agent loop | Antigravity Terms §6(b) |
| Spoofing `clientInfo` to unlock Antigravity's third-party model allowlist | Antigravity Terms §6(b) |
| Harvesting Gemini CLI OAuth to access backend services from VT Code | Gemini CLI FAQ (`docs/resources/faq.md`) |
| Sharing or pooling a single entitlement across users | Antigravity Terms §6(c) |

Gemini CLI FAQ, verbatim:

> Using third-party software, tools, or services to harvest or piggyback on Gemini CLI's OAuth
> authentication to access our backend services is a direct violation of our applicable terms and
> policies. Doing so bypasses our intended authentication and security structures, and such actions
> may be grounds for immediate suspension or termination of your account.

### 2.3 The dividing line

The line is **who owns the agent loop**, not which transport is used.

| Design | Verdict |
| --- | --- |
| VT Code spawns `gemini --acp` / `agy acp`, forwards prompts, renders events | Allowed |
| VT Code invokes `agy -p` / `gemini -p` per subtask as a delegated subagent | Allowed |
| VT Code reads `~/.gemini/oauth_creds.json` or an `agy` token store | Prohibited |
| VT Code shells the CLI per LLM turn and treats stdout as a completion in its own loop | Prohibited |

### 2.4 Do not port the OpenAI OAuth pattern

VT Code used to talk to `https://chatgpt.com/backend-api/codex` with an in-process PKCE flow that
reused Codex's public client ID. Its own docs labeled that an "unofficial compatibility mechanism"
and warned that a public client ID "is not authorization to reuse another tool's OAuth
registration". The path was removed on 2026-12-07.

Checked against OpenAI's Terms of Use (effective 2026-01-01) and Service Terms (updated
2026-11-13) on 2026-12-07. No clause names third-party reuse of an OAuth client identity or the
Codex backend endpoint. The terms do prohibit circumventing "rate limits or restrictions" and
"protective measures", and OpenAI runs a separate, official "Sign in with ChatGPT" program for
third-party apps that this path bypasses. The pattern is therefore **unsupported and
unauthorized**, even if not expressly banned.

**Re-audit 2026-12-10** (native provider path, same legal rule): the current shape keeps the
subscription path compliant and needs no further removal. `vtcode login openai` delegates to the
official `codex app-server` (`src/cli/auth/openai_route.rs`); Codex owns login and tokens. No code
under `src/` or `crates/` calls `chatgpt.com/backend-api/codex`, reuses Codex's OAuth client identity,
or reads Codex `auth.json` (status comes from the sidecar's `account_read`). A session stored by an
older release is only detected and deleted on `vtcode logout openai`, never used
(`crates/codegen/vtcode-auth/src/openai_legacy_session.rs`). Basis: the Codex app-server docs permit
local/open-source app-server integrations and never permit commercial or hosted ones; VT Code is a
local open-source client. Invariant recorded in `docs/harness/architectural_invariants.md`.

The asymmetry is the point: OpenAI wrote no prohibition; Google wrote one, published an FAQ naming
this exact pattern, and attached a suspension remedy. The OpenAI-style direct-token provider **must
not** be replicated for Gemini or Antigravity. There is no `vtcode login gemini` and no
`--from-gemini-cli` fallback.

### 2.5 Subscription OAuth posture

Codebase rule:

> Never reuse another tool's OAuth client or call an undocumented subscription endpoint.
> Subscription plans run through the vendor's official runtime as a sidecar.

Applied here:

| Provider | Default | Fallback | Forbidden |
| --- | --- | --- | --- |
| OpenAI | `codex app-server` sidecar | none; `OPENAI_API_KEY` is the supported alternative | OAuth reuse (removed 2026-12-07) |
| Gemini | `gemini --acp` | none; `GEMINI_API_KEY` is the supported alternative | OAuth reuse |
| Antigravity | `agy acp` | none; `GEMINI_API_KEY` inside agy is the supported alternative | OAuth reuse |

The OpenAI path was first demoted (sidecar-first login) and then removed: `vtcode login openai` is
sidecar-only, and stored sessions get a migration error. See invariant 28 in
[architectural invariants](../harness/architectural_invariants.md).

### 2.6 Re-verification (2026-12-10): official ACP docs and the AI Ultra pilot

Sources fetched 2026-12-10:

- Antigravity CLI ACP docs ([cli/acp](https://antigravity.google/docs/cli/acp/)) and IDE extensions ACP page
  ([ide/extensions/acp](https://antigravity.google/docs/ide/extensions/acp/)): `agy acp` is the documented ACP
  stdio server; the editor launches it as a subprocess and the agent owns its tools, sign-in and settings.
  Verified against the local `agy` 1.5.25 (`agy acp --help` lists the ACP stdio server). The
  [FAQ](https://antigravity.google/docs/faq/) repeats the §2.1 permission and §2.2 prohibitions verbatim
  (checked 2026-12-10) and states the remedy scope: violations may suspend Antigravity access, with an appeal
  path, and do not affect the broader Google account.
- Google AI Ultra eligible-agents announcement
  ([blog](https://blog.google/innovation-and-ai/technology/developers-tools/google-ai-ultra-eligible-coding-agents/))
  and AI Studio docs ([eligible coding agents](https://aistudio.google.com/docs/google-ai-plan-in-other-apps#eligible-coding-agents)):
  a fixed 30-day pilot (through 2027-01-09) lets personal Ultra subscribers use Gemini 4 inside listed
  third-party agents (Amp, fx, Hermes Agent, omp, OpenClaw, OpenCode, Pi). VT Code is not listed, and Google
  warns that using the plan in unlisted apps or proxies may permanently lose access. The pilot is direct model
  connection, not runtime wrapping: the same AI Studio page notes T3 Code runs the official Antigravity runtime
  over ACP without the pilot.

Consequence for VT Code: unchanged. We wrap the official `agy` runtime over its documented ACP interface and
never connect an Ultra plan or reuse its tokens directly. Do not add a direct Ultra-plan provider unless VT Code
is officially listed. Pilot requests follow Gemini API unpaid-services terms (logged prompts and code context);
Antigravity runtime usage follows Antigravity terms — users choose which surface handles their code. Pi's pilot
eligibility covers Pi itself connecting Ultra; it does not by itself clear VT Code wrapping Pi through `pi-acp`,
so the Pi preset gates in §14.3 were unchanged at that date (preset later removed by scope, §2.7).

### 2.7 Per-preset legal audit (2026-12-10)

Rule: no ACP preset ships or enables without a primary-source legal check. A preset that does not comply is
removed, not deferred.

| Preset | Verdict | Basis |
| --- | --- | --- |
| `antigravity` | Keep, supported | Terms §6 and FAQ: wrapping the unmodified harness through ACP is permitted. VT Code stays an interactive thin client: the human prompts verbatim, VT Code injects no system prompt, and MCP servers come only from user config as the protocol intends. |
| `copilot-cli` | Keep, supported | GitHub documents Copilot CLI over ACP for use in any third-party tool. |
| `claude-code` | Removed 2026-12-10 | Anthropic bars using Free/Pro/Max subscription OAuth in any other product or tool, including the Agent SDK, and bars third-party apps from offering Claude.ai login or routing through plan credentials. The adapter drives the Agent SDK, so subscription use does not comply. An API-key-only variant would need a fresh legal design; it is not shipped. |
| `pi` | Removed 2026-12-10 (scope) | Legally fine (Pi is MIT-licensed), but Pi is a third-party harness, not an AI provider's own harness. Scope decision: only providers' harnesses are wrapped. |
| `codex-acp` | Keep, supported (enabled 2026-12-10) | Re-audit 2026-12-10 on primaries: the Codex app-server docs state "If you've built a local or open-source application using Codex app-server authentication, you can continue using it" and "App-server authentication has never been permitted for commercial or hosted services." VT Code is local and open-source; the adapter wraps the official `codex app-server` and Codex keeps ownership of sign-in and tokens (no token handling by VT Code or the adapter, no pooling). Sign in with ChatGPT is OpenAI's recommended migration for new integrations; adopting its own-registration login would be a new design and is not done. Adapter: `@agentclientprotocol/codex-acp` (Apache-2.0; takes a real turn through VT Code with the model set via `session/set_config_option`). The older `@zed-industries/codex-acp` 0.16.0 fails `session/prompt` rpc -32603 and is unsupported. Conditions stand: local use only, never a hosted or commercial offering. |

Sources: [Antigravity CLI ACP](https://antigravity.google/docs/cli/acp/),
[Antigravity FAQ](https://antigravity.google/docs/faq/),
[Copilot CLI docs](https://docs.github.com/en/copilot/concepts/copilot-surfaces/copilot-cli),
[Claude Code legal and compliance](https://code.claude.com/docs/en/legal-and-compliance),
[Codex app-server docs](https://learn.chatgpt.com/docs/app-server),
[Pi LICENSE](https://raw.githubusercontent.com/earendil-works/pi/main/LICENSE).

## 3. Architecture

### 3.1 Runtime selection

`src/agent/agents.rs` currently chooses between `UnifiedSessionRuntime` and
`CodexSessionRuntime`. Add a third variant:

```rust
enum EitherRuntime {
    Unified(crate::agent::runloop::unified::UnifiedSessionRuntime),
    Codex(crate::codex_app_server::CodexSessionRuntime),
    ExternalAcp(crate::external_acp::ExternalAcpSessionRuntime),
}
```

Selection resolves the provider string through `ExternalAcpPreset::from_provider_id`, which is the
single owning table for provider ids, default commands, default args, and client capabilities.

### 3.2 Module layout

```text
src/external_acp/
  mod.rs            // exports, provider id table
  preset.rs         // ExternalAcpPreset: ids, defaults, capability flags
  connection.rs     // AcpConnection trait + StdioTransport adapter
  client.rs         // handshake, session lifecycle, request routing
  events.rs         // ACP SessionUpdate -> VT Code output
  permissions.rs    // session/request_permission -> approval flow
  fs_proxy.rs       // fs/read_text_file, fs/write_text_file (Gemini only)
  runtime/
    mod.rs          // SessionRuntime impl: REPL, archive, resume
    tests.rs
  tests.rs
```

Configuration lives in
`crates/codegen/vtcode-config/src/core/agent/external_acp.rs`, re-exported through `AgentConfig`.

### 3.3 Data flow

```text
 user input
    |
    v
ExternalAcpSessionRuntime  --session/prompt-->  agent process (gemini|agy)
    |                                                |
    |<--session/update (notifications)---------------|
    |<--session/request_permission-------------------|
    |----outcome------------------------------------>|
    |<--fs/read_text_file / fs/write_text_file-------|   (Gemini only)
    |----content / result--------------------------->|
    |<--response (stopReason)------------------------|
    v
 renderer (Phase 2: styled terminal, Phase 4: ThreadEvent + TUI)
```

### 3.4 ACP method coverage

| Method | Antigravity | Gemini CLI | VT Code behavior |
| --- | --- | --- | --- |
| `initialize` | yes | yes | Advertise client caps; record `agentCapabilities`, `authMethods` |
| `authenticate` | yes | yes | Only when the user chooses a method; never auto-login |
| `session/new` | yes | yes | cwd, `additionalDirectories`, MCP servers |
| `session/prompt` | yes | yes | One turn; returns `stopReason` |
| `session/cancel` | yes | yes | Esc / Ctrl-C; respond `cancelled` to pending permissions |
| `session/load` | yes | yes | `--resume` when advertised |
| `session/resume` | yes | agent-dependent | Prefer resume over load when advertised |
| `session/list` / `session/close` | yes | agent-dependent | Resume picker; close on exit |
| `session/set_mode` | no | yes | Map to approval mode |
| `session/set_config_option` | yes | no | Model and thinking level |
| `unstable_setSessionModel` | no | yes | Map `/model` when advertised |
| `fs/read_text_file` | not needed | required | Proxied by client |
| `fs/write_text_file` | not needed | required | Proxied by client |
| `terminal/*` | not advertised | not advertised | Not supported in v1 |
| `elicitation/create` | optional | optional | Decline in v1; Phase 4 renders a prompt |

### 3.5 Update mapping

Target the existing contract in `crates/common/vtcode-exec-events/src/lib.rs`; do not add parallel
types.

| ACP `sessionUpdate` | VT Code output |
| --- | --- |
| `agent_message_chunk` | assistant text (Phase 2: print; Phase 4: message delta) |
| `agent_thought_chunk` | reasoning text, dimmed |
| `user_message_chunk` | echo for replay only; never re-render live input |
| `tool_call` | `ThreadEvent::ItemStarted` |
| `tool_call_update` | `ThreadEvent::ItemUpdated`, terminal state -> `ItemCompleted` |
| `plan` / `plan_update` / `plan_removed` | `ThreadEvent::PlanDelta` (Phase 4) |
| `available_commands_update` | slash command menu (Phase 4) |
| `current_mode_update` | status line mode |
| `config_option_update` | status line model / thinking |
| `session_info_update` | session title |
| `usage_update` | token usage counter |
| `notice` | warning line |
| `compaction_update` / `compaction_summary_chunk` | archive boundary note |

Unknown variants must be ignored with a debug log, never fatal.

## 4. Configuration

```toml
[agent]
provider = "antigravity"   # or "copilot-cli"
default_model = ""        # optional; applied only if the agent advertises a model option

[agent.external_acp]
command = "agy"           # optional; preset default when omitted
args = ["acp"]            # optional; preset default when omitted
startup_timeout_secs = 20
sandbox = true            # pass --sandbox when the preset supports it
skip_permissions = false  # maps to --dangerously-skip-permissions / --yolo; opt-in only
additional_dirs = []
disable_telemetry = false
env = {}
```

Rules:

- `command` and `args` are `Option` so each preset keeps its own defaults. `antigravity` defaults to
  `agy` + `["acp"]`; `copilot-cli` defaults to `copilot` + `["--acp", "--stdio"]`.
- `sandbox = true` passes `--sandbox`. Never silently enable `skip_permissions`; `--full-auto` may
  set it only after the existing workspace-trust check.
- Config keys are added to `docs/config/config_field_reference.md` through the existing generator.
- Provider ids are added to the known-provider list in `src/startup/validation.rs` and the
  availability probe in `src/startup/provider_selection.rs`.
- `GEMINI_API_KEY` present in the environment switches Gemini CLI from subscription quota to API
  billing. Document this explicitly; do not scrub or inject it.

## 5. Authentication

- Detect JSON-RPC error `-32000` with "Authentication required" and print the vendor-specific fix:
  `agy acp --login` for Antigravity, interactive `gemini` for Gemini CLI.
- Never read `~/.gemini/oauth_creds.json`, `~/.gemini/settings.json` auth blocks, `~/.antigravity*`,
  or any `agy` credential store.
- Never call `authenticate` with a method the user did not select.
- Do not add `vtcode login gemini-cli` or `vtcode login antigravity`. Authentication belongs to the
  vendor CLI.

## 6. Permissions and sandbox

- Map `session/request_permission` options (`allow_once`, `allow_always`, `reject_once`,
  `reject_always`, and any agent-specific ids) onto the existing approval UI. Phase 2 uses the same
  `dialoguer` prompt pattern as `prompt_for_approval_decision` in the Codex runtime.
- Fail closed: piped stdin/stdout, timeout, cancelled turn, or unknown option id all resolve to the
  reject option. Never invent an allow.
- `session/cancel` must resolve pending permission requests with the cancelled outcome.
- Antigravity: pass `--sandbox` when configured. Gemini CLI: pass `--sandbox` when configured.
- Do not forward VT Code's own sandbox guarantees as claims about the child; the child enforces its
  own policy. State this in the docs.
- Phase 4 emits `PermissionRequested` / `PermissionResolved` through the harness emitter so the TUI
  and desktop surfaces stay consistent.

## 7. Filesystem proxy (Gemini CLI only)

Gemini CLI routes file access through the client. This makes VT Code part of the trust boundary.

Requirements:

- Advertise `fs.readTextFile` and `fs.writeTextFile` only for the `gemini-cli` preset.
- Resolve `path` with `std::fs::canonicalize`; reject paths outside the session workspace plus
  `additional_dirs`, and reject paths whose canonical form escapes via symlink.
- Treat `PROTECTED_WRITABLE_ROOT_DIR_NAMES` from
  `crates/codegen/vtcode-safety/src/sandboxing/policy/paths.rs` as read-only for writes, matching the
  tool-level policy.
- Honor `line` and `limit` for reads; cap file size before reading.
- Writes go through a temp file plus rename in the same directory to avoid partial content.
- Return a JSON-RPC error, not an empty success, on rejection.
- Adversarial tests are mandatory: `..` traversal, absolute path outside root, symlink to outside,
  symlink inside a protected directory, oversized file, invalid UTF-8.

## 8. Sessions, resume, archives

- `session/new` per VT Code session; store the returned `sessionId` in the session archive metadata.
- `--resume` prefers `session/resume` when advertised, falls back to `session/load`, then to a new
  session with a warning.
- Reuse `SessionArchive` and `SessionContinuation`; store agent id, session id, cwd, and model.
- On exit, call `session/close` when advertised; otherwise drop the child and reap it.
- Kill the child on VT Code exit, including on panic paths, mirroring the Codex sidecar's process
  handling.

## 9. Phases

### Phase 0: protocol spike (0.5 day)

- Install `gemini` and `agy`; confirm `gemini --acp --help` and `agy acp --help`.
- Capture raw JSON-RPC transcripts for: initialize, new session, one prompt with a tool call and a
  permission request, cancel, load/resume.
- Record negotiated protocol version, advertised capabilities, and auth method ids per version.
- Exit criteria: fixtures captured, open questions in §12 answered or explicitly deferred.

### Phase 1: connection and client core (2 days)

Files: `src/external_acp/{mod,preset,connection,client,events}.rs`, `src/external_acp/tests.rs`.

- `AcpConnection` trait: `call`, `notify`, `respond`, `set_request_handler`.
  `StdioTransport` implements it; an in-memory double implements it for tests.
- `initialize` handshake with client capabilities derived from the preset.
- Session lifecycle: new, prompt, cancel, close.
- Typed deserialization using `agent_client_protocol::v1::schema` types; keep the raw `Value` path
  for unknown updates.
- Preset table with provider ids, default command/args, and capability flags.
- Exit criteria: unit tests for mapping and preset resolution; in-memory round trip; one process-level
  test against a Python fixture agent.

### Phase 2: runtime, provider, config (2 days)

Files: `src/external_acp/runtime/mod.rs`, `src/external_acp/runtime/tests.rs`,
`src/agent/agents.rs`, `src/startup/{validation,provider_selection}.rs`,
`src/cli/dispatch/run.rs`, `crates/codegen/vtcode-config/src/core/agent/{mod,external_acp}.rs`.

- `ExternalAcpSessionRuntime` implementing `SessionRuntime<ResumeSession>`.
- Interactive REPL mirroring `run_interactive_session`: read prompt, stream output, handle Ctrl-C as
  cancel, persist archives.
- Non-interactive path for `vtcode ask` / `vtcode exec`, mirroring `run_codex_noninteractive`.
- Permission prompts via `dialoguer`, fail closed on non-TTY.
- Config struct, defaults, validation, `/config` section, docs table regeneration.
- Exit criteria: `provider = "gemini-cli"` and `provider = "antigravity"` both complete a prompt
  against a fake agent; `vtcode ask --provider antigravity` works; config round-trips.

### Phase 3: Gemini filesystem proxy and session options (1.5 days)

Files: `src/external_acp/fs_proxy.rs`, `src/external_acp/client.rs`, `src/external_acp/permissions.rs`.

- fs read/write proxy with containment and adversarial tests.
- `setSessionMode` for approval mode; `unstable_setSessionModel` for `/model` when advertised.
- MCP permission provenance via `_meta["gemini-cli"].mcp` (server name and tool name) in the
  approval prompt.
- Exit criteria: traversal and symlink tests pass; a real Gemini CLI session can edit a file through
  the proxy inside the workspace and is refused outside it.

### Phase 4: TUI and event integration (2 days)

Files: `src/external_acp/events.rs`, `src/agent/runloop/unified/inline_events/`,
`src/agent/runloop/unified/turn/...` as needed.

- Emit `ThreadEvent` through `HarnessEventEmitter` so the TUI, desktop protocol, and logs share one
  contract.
- Render streaming text, tool cards, plan updates, command menu, usage, and session title.
- Emit `PermissionRequested` / `PermissionResolved` and drive the existing overlay.
- Exit criteria: PTY test renders a streamed turn and a permission card; desktop protocol receives
  the same events.

### Phase 5: docs and guardrails (0.5 day)

Files: `docs/acp/external-agents.md`, `docs/acp/acp_integration.md`,
`docs/guides/oauth-authentication.md`, `docs/config/models.md`, `docs/README.md`,
`.vtcode/memory/decisions.md`.

- User guide with setup, billing implications, and troubleshooting.
- Correct the now-false line in `docs/acp/acp_integration.md`: "VT Code does not ship an ACP client".
- Add a "Google subscription credentials" subsection to the OAuth guide stating the prohibition and
  the supported alternatives.
- Record the decision and terms snapshot date in project memory.
- Exit criteria: docs links pass; `scripts/check_docs_links.py` clean.

## 10. Test plan

| Layer | Coverage |
| --- | --- |
| Unit | preset resolution, update mapping, unknown variant tolerance, permission fail-closed, config parse |
| In-memory integration | full turn over `AcpConnection` double, cancel race, EOF mid-turn, malformed JSON |
| Process integration | Python fixture agent: handshake, prompt, permission, fs proxy, auth error `-32000` |
| Adversarial | `..` traversal, symlink escape, protected directory write, oversized frame, invalid UTF-8 |
| PTY | `cargo nextest run -p vtcode-core -E 'binary(/pty_tests/)'` for the rendered turn |
| Manual | real `gemini --acp` and `agy acp` smoke, both auth states, resume, cancel |

Focused verification while developing:

```sh
cargo nextest run -p vtcode -E 'test(external_acp)'
cargo nextest run -p vtcode-config -E 'test(external_acp)'
./scripts/check-dev.sh --lints
```

## 11. Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Vendor changes ACP flags or capabilities | Bridge breaks | Phase 0 fixture pinned per version; capability-driven behavior; clear error on handshake mismatch |
| Users expect third-party models inside Antigravity | Confusion | Document that Gemini is available to all ACP clients and third-party models are allowlisted; never spoof `clientInfo` |
| `GEMINI_API_KEY` silently changes billing | Surprise cost | Detect and print a one-line notice at session start |
| Gemini fs proxy becomes a path-escape vector | Security | Canonicalize, containment checks, protected roots, adversarial tests |
| Permission prompt deadlock | Hung turn | Timeout, fail closed, cancel resolves pending requests |
| Duplicate bridge logic with Codex | Maintenance | One runtime, presets as data; Codex stays on its proprietary protocol |
| Legal drift in vendor terms | Product risk | Terms snapshot date in docs; review before each release that touches this path |

## 12. Open questions

1. Negotiated protocol version and advertised capabilities for the pinned `agy` and `gemini` versions.
2. Whether `agy acp` accepts VT Code's MCP servers in `session/new`, or requires `--ide-mcp-port`.
3. Whether Gemini CLI exposes `session/resume` or only `session/load`.
4. Exact `configOptions` ids for Antigravity model and thinking level.
5. Whether either agent emits `elicitation/create` in normal operation, and with which modes.
6. Windows support and path handling for both CLIs.

## 13. Out of scope

- Direct Gemini/Antigravity credential reuse in VT Code's own loop.
- Implementing an ACP server-side surface for these agents inside `vtcode-acp`.
- `terminal/*` client capability.
- Third-party model allowlist workarounds.
- Subagent/tool-mode delegation (`agy -p`), which is permitted but can be a follow-up once the ACP
  runtime exists.

## 14. Phase 0 spike results (2026-12-09)

The 2026-12-09 amendment widens the plan to six presets: `gemini-cli`, `antigravity`,
`copilot-cli`, `claude-code`, `pi`, `codex-acp`. Each preset is gated separately. Raw
transcripts are redacted and stored under `tests/fixtures/acp_external/<preset>/`. Each
file starts with a provenance header: agent version, command, capture date, and docs
access date.

### 14.1 Capability matrix

| | `antigravity` (`agy` 1.5.25) | `copilot-cli` (1.0.117) |
| --- | --- | --- |
| Negotiated version | v1 | v1 |
| `loadSession` | yes (also emits snake_case duplicates `load_session`, `session_capabilities`) | yes |
| `sessionCapabilities` | `resume`, `close`, `load`, `list`, `additionalDirectories`, `fork` | `close`, `list` (no `resume`) |
| `promptCapabilities` | image, embeddedContext | image, embeddedContext |
| `mcpCapabilities` | not advertised (stdio only) | `http`, `sse` |
| `auth` | `logout`; methods `oauth-personal`, `oauth-business`, `gemini-api-key`, `agent-platform` | `logout`; method `copilot-login` with `_meta.terminal-auth` |
| `systemPrompt` | `_meta.antigravity.systemPrompt.append` only (not the spec field) | not advertised |
| `session/new` extras | `models`, `modes`, `configOptions` (`model`, `thought_level`, `mode`), `_meta` account tier | `configOptions` (`mode`, `allow_all`), `modes`; no model option |
| Permission request | JSON-RPC id is a **string** (`"1"`); options `allow`/`allow_once`, `deny`/`reject_once` | not captured (see 14.2) |
| Tool call shape | spec fields plus non-spec `name` and `args` | not captured |
| Cancel during pending permission | client answers `cancelled`; tool ends `failed`; prompt returns `stopReason: cancelled` with usage | not captured |
| Prompt response | `stopReason` plus `usage` (input/output/cached/thought tokens) | `stopReason` only |
| Unsolicited updates | `available_commands_update` can arrive after `session/close` succeeds | `available_commands_update` re-sent several times per turn (replace semantics) |

### 14.2 Findings that change the design

- Copilot reports turn failures (for example `Model "..." is not available`) as an
  `agent_message_chunk` followed by `stopReason: end_turn`. It does not return a JSON-RPC
  error. The runtime cannot tell these apart from a normal reply, so it renders them as text.
  Model selection is spawn-time only (`--model`). `--model auto` combined with a configured
  reasoning effort fails `session/new` with `-32603`.
- The Copilot reasoning flag is `--reasoning-effort <none|minimal|low|medium|high|xhigh|max>`,
  not `--effort`.
- Copilot `_meta.terminal-auth.command` was an absolute path to an older install
  (`.../copilot-cli/1.0.65/copilot`) while 1.0.117 was running. VT Code must never execute a
  terminal-auth command from the agent. Login guidance uses the user's own `copilot login`.
- v1 `SessionUpdate` in `agent-client-protocol-schema` 1.21.2 is `#[non_exhaustive]` but has
  no catch-all variant. The client must check the `sessionUpdate` tag on the raw value before
  typed deserialization, so unknown variants degrade to a debug log. Unknown fields inside
  known variants (agy `name`/`args`) are ignored by serde.
- Request ids from the agent may be strings. Responses must echo the id value unchanged.
- agy model ids differ between `models.availableModels` (`gemini-4-hydrogen-high`) and the
  `model` config option (`gemini-4-hydrogen`), with effort split into `thought_level`.
  VT Code drives only `configOptions`.

### 14.3 Go / no-go

| Preset | Status | Reason |
| --- | --- | --- |
| `antigravity` | go | Full turn, permission, cancel, list, close verified without client `fs`/`terminal` |
| `copilot-cli` | go (handshake only) | Turn not verified: account had no available model; re-run with a working model before 3c exit |
| `gemini-cli` | deferred | Handshake verified on 0.73.0 (§14.5); no turn yet: the machine is not signed in to Gemini CLI |
| `claude-code` | deferred | `claude-agent-acp` not installed (BYO); `claude` 2.1.340 meets the >=2.1.328 floor |
| `pi` | deferred | `pi-acp` not installed; `pi` 0.83.0 is below the >=0.99.0 floor |
| `codex-acp` | deferred | adapter not installed; optional preset |

### 14.4 Answers to §12

1. agy 1.5.25, copilot 1.0.117 and gemini 0.73.0 all negotiate v1.
2. agy advertises no `mcpCapabilities`, so only stdio MCP servers are sent. `--ide-mcp-port` is
   not needed.
3. Gemini 0.73.0 advertises `loadSession` and `close`, not `resume`. agy supports both `resume` and `load`.
4. agy: `model` and `thought_level` (`low|medium|high|xhigh`), plus `mode`
   (`default|accept-edits|auto|plan`).
5. No `elicitation/create` was observed in agy or Copilot turns.
6. Open. The spike ran on macOS only.

### 14.5 Gemini CLI 0.73.0 probe (2026-12-10)

Installed with `npm install -g @google/gemini-cli@0.73.0`; its optional native install scripts
(`keytar`, `node-pty`) were not allowed.

- `initialize` (v1): `loadSession: true`, `sessionCapabilities: {close}`, prompt capabilities `image`,
  `audio`, `embeddedContext`, and MCP `http` and `sse`. Auth methods: `oauth-personal`, `gemini-api-key`,
  `vertex-ai`, `gateway`.
- `session/new` without a Gemini sign-in returns `-32000` "Gemini API key is missing or not configured.",
  which VT Code already maps to the preset login hint.
- `gemini --acp --sandbox` never answers `initialize`. Root cause (bundled source, sandbox entry in
  `gemini.js`): before relaunching inside the sandbox, Gemini CLI reads non-TTY stdin to EOF and passes it
  as `--prompt`, which swallows the ACP stream. The preset therefore has no sandbox flag; with
  `sandbox = true` VT Code prints a notice that the agent's tools run unsandboxed instead.
- `--model` exists (`-m, --model`); the preset now derives it from `agent.external_acp.model`.
- Exit check still open: one signed-in turn covering an `fs/read_text_file`, a permission request and a
  cancel.

## 15. Implementation status (2026-12-09)

| Phase | State | Notes |
| --- | --- | --- |
| 0 spike | Done | §14 |
| 1 client core | Done | `src/external_acp/` |
| 2 runtime + config | Done | Line-mode REPL, `vtcode ask`, resume/load/new fallback, `[agent.external_acp]` |
| 3 `antigravity` | Done | Real `agy acp` 1.5.25: ask, REPL, `continue` kept context |
| 3 `copilot-cli` | Done | Real Copilot CLI 1.0.124: ask and REPL |
| 3 `gemini-cli` | Removed 2026-12-10 | User decision; preset and Gemini-only fs proxy deleted |
| 3 `claude-code` | Removed 2026-12-10 | Legal: Anthropic bars subscription OAuth in third-party tools including the Agent SDK (§2.7) |
| 3 `codex-acp` | Done (enabled 2026-12-10) | `@agentclientprotocol/codex-acp` 2.13.0 passes a real VT Code `exec` turn with the model set via `session/set_config_option`; the older `@zed-industries/codex-acp` 0.16.0 fails rpc -32603. Legal: local/open-source app-server carve-out, re-audited 2026-12-10 (§2.7) |
| 3 `pi` | Removed 2026-12-10 | Scope: only AI providers' own harnesses (it was also below its 0.99 floor with no adapter installed) |
| 4 TUI / desktop | Done | `runtime/host/`: inline TUI on a terminal, desktop host session; see §15.1 |
| 5 docs | Done | `docs/acp/external-agents.md` |

Since 2026-12-10: plain `vtcode exec` runs one turn through the ask path (`--json` and
`--last-message-file` included); `exec resume|review|eval`, `--dry-run` and `--events`, plus
`vtcode analyze` and `--auto`, refuse presets with guidance. Hosted sessions write the canonical
session event log; line mode, `ask` and `exec` do not.

### 15.1 Phase 4 notes (2026-12-10)

- One driver (`src/external_acp/runtime/host/`) serves both surfaces through `initialize_session_shell`: the TUI on a
  terminal, and the desktop `HostSession` (live event sender plus stop slot) from `start_session`. Line mode remains
  for `ask` and sessions without a terminal.
- Events go to the desktop `LiveEventSender` and (since the 2026-12-10 follow-up) into the canonical session event
  log through `HarnessEventEmitter`, re-exported from `agent::runloop::unified`. The host adds `ThreadStarted`,
  `TurnStarted`, a terminal `TurnCompleted`/`TurnFailed` for every submission (local `/help` included, so the desktop
  never waits on a turn) and `ThreadCompleted`.
- Permission overlay: `allow_once` maps to `ToolApproval(true)`, `allow_always` to `ToolApprovalSession`,
  `reject_once` to `ToolApprovalDenyOnce`, `reject_always` to `ToolApproval(false)`; the first option of each kind is
  offered with the agent's label, the default row is a rejection, and unknown kinds are not offered. The desktop
  infers an approval interaction from these selections.
- Stops: the TUI callback and the desktop stop slot both set `CtrlCState`; the host turns each request into one
  interrupt for `run_turn` (cancel, then abandon). Exit cancels the turn and abandons it after 2 s.
- Tests: `host/tests.rs` drives the fake agent through a desktop host session (painted transcript, overlay, live event
  order, stop); `tests/external_acp_tui_e2e.rs` runs the built binary in a PTY and answers the overlay; the desktop
  server test boots a preset from `start_session`.

MCP forwarding is declined, not pending. A forwarded stdio server would be launched by the vendor agent, outside VT
Code's per-server sandbox overrides, tool policy and workspace-trust gate. A forwarded HTTP server would need VT Code
to pass OAuth or `api_key_env` credentials to the agent, which the no-token-handling rule forbids. Users configure MCP
in the vendor CLI instead.

## 16. Follow-ups (2026-12-10) — closed

1. **`gemini-cli` — removed by decision.** No smoke test; preset and fs proxy deleted, Google focus is
   `antigravity` (plus supported `copilot-cli`).
2. **Session event log — done.** `HarnessEventEmitter` and `resolve_event_log_path` are re-exported from
   `agent::runloop::unified`; the host painter records every published event (canonical store, ephemeral when
   history persistence is off, legacy export path honored) and finalizes on session end. Host test asserts the
   log file carries the lifecycle. Line mode, `ask` and `exec` remain reply-only.
3. **`vtcode exec` / `--auto` — done and decided.** Plain `exec` runs through the shared one-shot ask path,
   with `--json` (same envelope as `ask --json`) and `--last-message-file`; resume/review/eval/`--dry-run`/
   `--events` refuse. `--auto` keeps refusing: it skips confirmations, but permissions belong to the vendor
   agent and VT Code never auto-approves them.
4. **TUI Ctrl+C regression — done.** PTY e2e presses Ctrl+C during a permission wait, checks the turn cancels
   (agent sees the rejection) and a second turn then completes in the same session.
5. **Remaining presets — probed; Claude removed on legal grounds.** `codex-acp` 0.16.0 installed 2026-12-10
   (the old `@zed-industries/*` line) fails `session/prompt` rpc -32603 on this machine (Codex is
   signed in, so this is adapter drift, not auth). Later on 2026-12-10 the preset was enabled after
   re-audit: the new `@agentclientprotocol/codex-acp` adapter completes a real turn through VT Code
   once a catalog-valid model is selected via `session/set_config_option` (the old adapter's failure
   root cause was model gating against a stale local Codex catalog, not protocol drift in VT Code);
   legal basis re-confirmed on the app-server docs carve-out (§2.7). `claude-code` was removed after the §2.7
   legal audit: Anthropic bars subscription OAuth use in third-party tools including the Agent SDK, which the
   Claude adapter drives. `pi` was removed by scope decision (AI providers' harnesses only); it was also
   below its 0.99 floor with `pi-acp` not installed, though Pi itself is MIT-licensed.
6. **Steering and elicitation — settled at current evidence.** ACP v1 has no mid-turn steering message, so
   steered/queued submissions run as the next turn (host test proves order and completion). Elicitation is not
   advertised and elicitation requests are declined with the protocol response (router test); rendering a form
   needs a new transient kind and no spike-verified preset sends elicitation, so it stays declined until a real
   agent requires it.
7. **Discoverability — picker rows (2026-12-10).** Presets appear in the TUI `/model` picker (inline, plain and
   ratatui lists) and the Desktop model palette. They ride the custom-provider selection shape with a dedicated
   completion outcome: picking a supported preset persists the provider for the next session and leaves the live
   runtime untouched; picking a deferred preset shows its reason and changes nothing. `--provider` help lists
   the preset ids.
8. **Freeze (2026-12-10).** The feature is in maintenance mode: keep it, do not grow it. Permitted changes are
   ACP schema upgrades, preset reason/status updates after a real-binary pass, and bug fixes. Not permitted
   without a new explicit user decision: new presets or entry points, elicitation/`fs/*`/`terminal/*` rendering,
   mid-turn steering, or multi-agent orchestration. Enabling a deferred preset additionally requires the §2.7
   legal re-check and the gated-presets test update. `codex-acp` was enabled under this gate on 2026-12-10
   (real VT Code turn + re-audit + user decision); it is the only exception, and no preset is deferred today. If scope grows anyway, the minimalist cut is to drop the
   hosted TUI/Desktop rendering and keep `ask`, `exec`, and line mode. VT Code stays a driver, not a herder:
   the vendor owns the loop, tools, permissions, and sign-in; VT Code relays one prompt at a time.
