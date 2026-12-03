<!-- markdownlint-disable MD013 -->

# Privacy Boundaries

How VT Code handles sensitive data (secrets, prompts, PII) at collection, logging, storage, and
transmission boundaries. Normative helpers live in `vtcode-commons`; call sites must use them
instead of inventing local scrubbing.

## Redaction helpers (use these)

| Helper | Location | Use for |
| --- | --- | --- |
| `redact_secrets` | `vtcode-commons/src/sanitizer.rs` | Free text before logs, errors, display |
| `redact_json_value` | `vtcode-commons/src/sanitizer.rs` | Tool args/results and JSON payloads before persist/transmit |
| `sanitize_provider_diagnostic` | `vtcode-commons/src/sanitizer.rs` | Bounded provider/LLM error text |
| `sanitize_terminal_text` | `vtcode-commons/src/sanitizer.rs` | Server-originated strings before terminal/log output |
| `StreamingSecretRedactor` | `vtcode-commons/src/sanitizer.rs` | Chunked PTY/spool streams |
| `mask_key` / `key_preview_head` | `src/startup/first_run_prompts/secret_input.rs` | Credential display (never raw values) |

Rules: redact at the producer (before history, events, archives), never only at display. Log
lengths and redacted previews, never raw prompts or matched secrets. Debug/tracing output is
error-only with no file layer by default; `RUST_LOG` / `debug.enable_tracing` opt into files.

## Local persistence (all plaintext JSON/JSONL, 0600 files / 0700 dirs on Unix)

| Store | Path | Redaction | Opt-out |
| --- | --- | --- | --- |
| Session archives | `<state>/sessions/*.json` | Tool outputs redacted at producer; prompts by design | `history.persistence = "none"` |
| Conversation history | `<ws>/.vtcode/history/*.jsonl` | Secrets redacted at write | `history.persistence = "none"` |
| Trajectory | `<ws>/.vtcode/logs/trajectory.jsonl` | Secrets redacted at write | `telemetry.trajectory_enabled = false` |
| Session events | `<ws>/.vtcode/sessions/<id>/events.jsonl` | Tool outputs redacted at producer | Retention only (50 sessions / 30 days) |
| Checkpoints | `<ws>/.vtcode/checkpoints/turn_*.json` | Same as conversation prefix | Disable checkpoints (loses rewind) |
| Debug logs | `<state>/sessions/debug-*.log` | Producers redacted; 7d / 50MB rotation | Unset `RUST_LOG`, keep `debug.enable_tracing = false` |
| Crash reports | `report-*.toml` via `human_panic` | Panic message redacted | n/a (local file only) |
| Credentials/OAuth | OS keyring; AES-256-GCM files use a separate random key held in the keyring | n/a (encrypted at rest; file reads fail closed without the key) | n/a |

Secrets (API keys, tokens, passwords) are redacted from tool outputs, trajectory args, history
files, log-viewer exports, panic reports, and diagnostics. Full prompt text persists locally by
design (resume, history search, rewind) and is never transmitted except to the configured LLM
provider for the active turn. Pre-existing directories keep their on-disk modes; only newly
created paths get 0700.

## Transmission (explicit by design, no per-request gate)

- Full conversation incl. tool outputs, images (base64 data URLs), and attached files is POSTed
  to the configured LLM provider every turn. Consent is provider + API-key configuration.
- LLM HTTP clients are origin-bound (`same_origin_redirect_policy` on `for_llm`, `for_streaming`,
  `with_timeouts`, `default_client`): same-origin redirects are followed, while cross-origin
  targets, `https`→`http` downgrades, and loops stop — so `x-api-key`-style headers cannot
  replay off-origin.
- MCP HTTP servers receive tool args/results; MCP stdio children get only explicitly configured
  env (`env_clear` + allowlist). Sandbox wrappers rebuild env from `PRESERVED_ENV_VARS`.
- `web_search` sends the raw query to DuckDuckGo under tool approval; `web_fetch` is SSRF-
  hardened with re-validated redirects. The updater phones home to GitHub releases only
  (version metadata; disable with `check_interval_hours = 0`).
- The A2A server (feature-gated) requires bearer auth with constant-time comparison on
  RPC/stream endpoints, binds loopback by default, disables cross-origin CORS, and prints
  a generated token once at startup (caller-supplied tokens are never echoed).

## Consent and least privilege

- Bundled skills install only on `Granted` (or grandfathered `Unasked`); config-load errors
  fail closed. Workspace trust requires explicit `confirmed` and fails closed to restricted.
- Default permission mode is `Ask`; full access is per-session only, never persisted. Approvals
  are session-scoped in memory. Unparseable permission rules are dropped with a warning and
  surfaced by `vtcode doctor` (broken `deny` fails the checkup).
- OS-level sandbox enforcement (Seatbelt/Landlock) is opt-in (`[sandbox] enabled` defaults
  `false` and startup never enables it); default protection is prompt/policy-based. MCP
  allowlist and requirements enforcement both default off (empty lists would deny-all if
  flipped, so changing that ships a breaking change). `vtcode doctor` reports Sandbox and
  MCP Enforcement posture so users can opt into hardening. MCP sandbox derivation is
  narrow-only and refuses unenforceable policies. Clipboard reads happen on explicit paste
  action only.

## Residual risks (accepted or follow-up)

- Session archives, events, and checkpoints keep full prompts locally (single-user file
  permissions are the boundary; no encryption, no secure wipe, retention-based deletion only).
- `FileChange` unified diffs are NOT redacted: desktop undo reverse-applies the recorded
  bytes, so redaction would corrupt restores. Secrets removed from files linger in old
  diffs until retention evicts them.
- `HistoryScope::Everywhere` and global session lookup intentionally cross workspace
  boundaries on local display surfaces.
- Pre-existing `.vtcode` directories keep their modes; Windows ACL equivalents unverified.
- `human_panic` report path/retention is external-crate behavior, unverified in-repo.
- A2A server auth, marketplace/Copilot payloads, PTY scrollback buffers, and OTel exporter
  wiring were not fully traced; see the audit report in session memory.
