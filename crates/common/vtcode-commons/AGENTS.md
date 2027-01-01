<!-- markdownlint-disable MD013 -->
# vtcode-commons

[Root AGENTS.md](../../../AGENTS.md) | Shared traits and utilities with zero business logic.

## Rules

- `paths` owns workspace containment and `safe_archive_relative_path` archive-entry validation; downstream crates delegate, never fork.
- Canonical string homes: `tool_types::tool_names` (tool ids), `config_keys::ConfigKey` (dotted settings), `provider` (provider ids). No raw identity literals.
- Origin-bound HTTP follows same-origin redirects only; ctors never fall back to a redirect-following client.
- `http::HttpTimeouts` is the single process-global HTTP timeout set, where `None` means disabled (never a zero deadline), so do not add per-module timeout constants.
- `classify_anyhow_error` is the single tool-error classifier and `RetryPolicy` in `retry` the canonical retry policy. Background fetch loops use `http::send_with_retry` (`_transport_only` for non-idempotent POSTs), not hand-rolled loops; interactive LLM requests never use it.
- `.vtcodegitignore` registered by `walk::apply_defaults` is the single ignore source of truth, so never fork a UI-side skip list.
- `VtCodePaths::write_private_file_atomic` owns synced atomic private writes without pre-deleting the destination, and legacy migration copies only regular files and never follows links.
- Canonical helpers (`formatting/`, `search`, `validation`, `task_guard`, `tracker_title`, `env_flag_enabled`, `box_glyph_tier`, `display_width`, `Usage::billable_totals`, `TtyExt`, `mcp_tool_names`, `line_blocks`) are single homes; delegate.
- `content_search` owns native content search and `lexical` owns comment/string classification; both report one-based **byte** columns, so results match `rg --column`. `content_search` narrows each file with one whole-file search and then matches line by line; keep matching line by line, because `scan_file_reports_exactly_what_line_by_line_matching_reports` pins the result to a per-line scan.
- `validation::validate_secure_http_url` is the shared boundary for credentialed/payload-bearing HTTP endpoints: HTTPS off-loopback, HTTP loopback-only, no URL userinfo.
- `network_guard` is the single "is this host or address public?" decision; callers that resolve names must also check each answer with `is_public_ip` and dial that address.
- `Utf8StreamDecoder` (`utf8_stream`) is the single chunked UTF-8 decoder: never `from_utf8_lossy` one read chunk, since a character split across reads becomes U+FFFD; use `push_cow` in hot loops and `finish()` at EOF.
- Stream parsers of untrusted bytes (`ansi::AnsiStripStream`, `sanitizer::StreamingSecretRedactor`, `utf8_stream`) must return what the one-shot call returns wherever a read lands; `stream_generative_tests` and the `untrusted_byte_streams` fuzz target pin it. `StreamingSecretRedactor` releases only where no secret is split (not inside a whitespace-free run, not after an open head), so release through `safe_release` only; call `AnsiStripStream::finish` at end of stream.
- `redact_secrets` patterns that can span whitespace decide what `StreamingSecretRedactor` holds: a head is the last `HEAD_RUNS` runs probed with `OPEN_HEAD_PROBES`, and a value that starts like a generic (`Option<`, `std::vector<`) is held while its `<` is open, because `spaced_generic_value` looks 512 chars ahead. That look-ahead stops at a replaced token on purpose (it runs on text the earlier passes shrank), so never let it run past a marker or widen a head without a probe.
- `ascii::from_ascii_bytes` is the single branchless ASCII-validation home (OR-fold + unchecked conversion): `&[u8]` validation fast paths go fold-first with `from_utf8` fallback; never hand-roll `all(is_ascii)` loops, scalar byte scans, or call-site unchecked conversions. For `&str`, delegate to `str::is_ascii` (already SIMD on SSE2/NEON).
- `stdio_transport` is the single JSON-RPC-over-stdio client (ACP agents, Copilot, Codex app-server): EOF, timeout, and cancel must clear pending calls, and frames and stderr stay bounded through `line_framing`.
- Keep `ui_protocol::tool_summary` and `ui_protocol::progress` out of `ThreadEvent` and independent of TUI/runtime types.
- `HistoryScope` (`history_scope`) is the single prompt-history scope model (labels, Ctrl+S cycle order, wire values) for the CLI picker, desktop palette, and desktop service; never fork per-surface copies.
- `at_pattern::file_reference_at` (the `@` token), `path_search` (ranking), and `exclusions::is_listable_file_name` are the one `@` file picker behind the CLI palette and the desktop app; change them here, never per surface.
- `prompt_tokens` (composer decoration), `search::rank_commands` (slash ranking), `git_branch`, and `tokens::context_used_percent` serve both the terminal and desktop shells.
- `tool_headlines` (headlines, detail lines, session labels, harness visibility) and `tool_intent` (session/file actions, spool reads, pure-diff probes) are the single display homes for the CLI, desktop, and core re-exports; surfaces compose locally and never mirror them.
- `CompactActivityMetadata` is UI-only activity data; do not add output-line counters to it. `should_apply_iterm2_profile_now` is the live gate for the one-shot iTerm2 profile switch.

## Gotchas

- `ArcSwap` globals (`vtcodegitignore`, `HttpTimeouts`) use whole-value swaps, and clients built before an install keep their old timeouts.
- `ui_protocol::SessionSurface` defaults to `Inline`, so alternate-screen detection must request `Auto`/`Alternate`.
- `runtime_diagnostics` exposes only stable Tokio metrics, since the rest need `--cfg tokio_unstable`.
- `diff` and `diff_preview` are compatibility re-exports, so new diff consumers use `vtcode-diff` directly.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-commons.md) — read relevant sections before editing.
