# ACP (Agent Client Protocol) Integration

VT Code speaks the [Agent Client Protocol](https://agentclientprotocol.com/) as an agent over stdio. Editors such as
Zed launch VT Code as an external agent and drive sessions through standard ACP methods.

- Setup, editor wiring, and troubleshooting: [Zed ACP guide](../guides/zed-acp.md).
- Implementation: the `vtcode-acp` crate. `StandardAcpAdapter` and `ZedAcpAdapter` are the entrypoints; the agent lives
  in `crates/codegen/vtcode-acp/src/zed/`.

VT Code is also an ACP **client** for vendor agents launched over stdio (Antigravity, Copilot CLI, ...): see
[External ACP agents](external-agents.md). There is no HTTP ACP client: the earlier HTTP client, agent registry, and
`acp_call`/`acp_discover`/`acp_health` tools were removed and are not coming back.

## VT Code Lifecycle Extensions

Beyond the standard ACP methods (`session/new`, `session/load`, `session/prompt`, `session/cancel`), VT Code serves
three **extension methods** on the same ACP connection for programmatic hosts that need the session-lifecycle operations
Codex's proprietary app-server exposes:

| Method             | Params                          | Result                                                                 |
| ------------------ | ------------------------------- | ---------------------------------------------------------------------- |
| `session/fork`     | `{session_id}`                  | `{session_id}` — new independent session with copied history           |
| `session/rollback` | `{session_id, keep_last_turns}` | `{remaining_messages}` — drops trailing user turns (`0` clears)        |
| `session/compact`  | `{session_id}`                  | `{original_messages, compacted_messages}` — LLM summarization in place |

Standard ACP clients (Zed) are unaffected — they never call the extensions. `session/compact` fails closed (JSON-RPC
internal error with reason `session_changed_during_operation`) if the session history changes while its summarization
request is in flight, instead of overwriting turns processed concurrently. The machine-readable wire contract, including
JSON Schemas for every request and response, is exportable:

```sh
vtcode schema acp
```

This is VT Code's answer to Codex's `thread/fork`/`thread/compact` RPCs: the same capability, on an open protocol,
without a parallel app-server surface.
