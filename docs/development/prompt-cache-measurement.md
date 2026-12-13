# Prompt-cache measurement

Use measurements to choose caching policies. Local wire tests establish request construction and accounting;
they do not establish live cache performance. No API call is needed to analyze existing trajectory files.

## Available observations

Interactive `prompt_cache_metrics` trajectory rows retain existing fields and add:

| Field | Meaning |
| --- | --- |
| `provider`, `model`, `requested_model` | Provider route, provider-returned route model, and original request model; separate fallback routes when comparing. |
| `input_tokens` | Normalized total input, including reads and writes. |
| `cache_read_tokens_reported`, `cache_write_tokens_reported` | Provider counters; `null` means unavailable, distinct from a reported zero. |
| `output_tokens_reported` | Billable output summed across every sampling iteration; `null` when the producer cannot establish that output was reported (the raw `completion_tokens` field defaults to zero and is not iteration-summed, so cost accounting uses this field). |
| `elapsed_ms` | End-to-end request duration, including retries; this is not time to first token. |
| `run_id`, `turn_id`, `turn` | Correlate foreground usage and clearing projections by run, user turn, and request step. |

Interactive `history_projection_metrics` rows describe local tool-result clearing: original and projected estimated
token counts, changed-message count, and the first changed message index (zero-based, `null` for no change).
The `trigger_tokens` field records the resolved clearing threshold for that projection.
They contain no prompt text. These counts use the existing local estimator, not provider tokenization. A changed
message identifies a local prefix change; it does not prove the size or cause of a server cache miss.
Headless clearing logs the first changed index alongside its existing projection estimates at debug level.

Completed native OpenAI auxiliary calls emit separate `prompt_cache_metrics` debug events under
`vtcode::llm::prompt_cache`, with `scope = "auxiliary"`, the requested cache profile, counters, and duration.
These events do not feed foreground cache health or advance comparison baselines. Inspect them with the existing
debug logger; the reporter also accepts structured tracing JSON exports whose event data is in a `fields` object.

The existing native OpenAI comparison diagnostics can identify model, tool, effort, or input differences. They are
separate from usage counters. Stable system/catalog hashes do not establish that the complete wire history matches.

## Read-only report

Run against explicitly selected files; do not combine duplicate exports of the same requests:

```sh
python3 scripts/analyze_prompt_cache.py .vtcode/logs/trajectory.jsonl
```

The JSON report groups by provider, model, and foreground/auxiliary scope and calculates weighted read/write fractions,
missing-counter counts,
median request duration, and local clearing estimates. Duplicate file paths are counted once. It makes no network
requests and prints no prompt or response content. Historical zero-filled counters are treated as unknown; historical
positive counters remain observations. Legacy prompt counts are listed separately and cannot produce normalized
fractions or a cost estimate. Use `--scope auxiliary` to isolate auxiliary tracing exports.

To estimate input cost, filter one exact provider/model route and supply all three applicable rates in USD per million
tokens. Obtain rates from [official pricing](https://developers.openai.com/api/docs/pricing); confirm the endpoint,
service tier, region, and context-length premiums. The report does not fetch prices or infer those settings.

```sh
python3 scripts/analyze_prompt_cache.py .vtcode/logs/trajectory.jsonl \
  --provider openai --model gpt-6-luna \
  --input-rate 10 --read-rate 1 --write-rate 12.5
```

The example rates are illustrative, not a current model price. Input cost is:

```text
ordinary = input_tokens - cache_read_tokens - cache_write_tokens
estimated_input_cost = (ordinary * input_rate + reads * read_rate + writes * write_rate) / 1_000_000
```

Writes replace ordinary-input charges; they are not an additive charge on the same tokens. Missing counters leave
cost unknown. Output tokens, tool fees, unreported failed attempts, and prewarming are outside this input-only report.
Provider billing remains the authority for actual spend.

OpenAI GPT-5.6+ usage may include `input_tokens_details.cache_write_tokens_details` with `ttl_30m_tokens` and
`ttl_12h_tokens`. VT Code logs those counts at debug level under `vtcode::llm::responses::prompt_cache` as
`OpenAI Responses cache-write lifetime breakdown`. They split `cache_write_tokens` by requested lifetime, not
additional charges. When `prompt_cache.providers.openai.stable_prefix_ttl` mixes lifetimes in one request, estimate
cost from each component's write rate instead of a single `--write-rate`.

## Harness-tax attribution

The report also consumes events the trajectory already emits, so a run's cost can be split without new
runtime instrumentation (HarnessTax, arXiv:2612.05657 — harness choice moves cost severalfold at similar
success rates; prefix, accumulated context, output, and subagent calls are where the tax comes from):

- `token_budget_by_model` sums the pre-provider `token_budget_breakdown` estimates per provider and
  requested model: system prompt, tool schemas, fixed overhead (their sum), message history,
  first-call count, peak on-wire tools, and client-local-deferral requests. These are local estimates,
  not billed usage. Rows recorded before the provider field existed key under provider `unknown`.
  Usage rows match either the requested or the provider-returned model identity; budget rows match
  the requested model recorded before the provider responds, so filtering by a provider-returned
  alias drops budget rows. `joined_requests`, `joined_prefix_tokens_est`, and
  `joined_reported_input_tokens` pair breakdown and usage rows exactly by run and turn identifiers
  when present, and `join_coverage` reports how many rows carried identifiers and paired; rows
  recorded before the identifiers existed join nothing.
- Each usage group gains `observed_output_tokens` (from `output_tokens_reported`, falling back to
  positive legacy `completion_tokens` on older rows), `legacy_reported_output_tokens` for rows without
  normalized input accounting, and `requests_missing_output_counter`. `--output-rate` additionally
  prices output and reports `estimated_total_cost_usd`, only when every counter is complete.
- `tool_usage_by_file` lists, per trajectory file and run (`run_id`, null on legacy rows without
  identifiers), the union of on-wire tool names from catalog-change rows, the tools with logged
  calls, the on-wire-but-never-logged difference (`wire_tools_without_logged_calls`, with
  `wire_tools_known` false when no catalog snapshot was recorded), and subagent tool-call counts.
  Only runs with usage or budget rows matching the active provider/model/scope filters appear,
  plus catalog-matched runs when no provider filter is set (catalog rows carry no provider); tool
  rows alone carry no model identity and cannot establish a match. Tool arguments are never
  printed. The producer logs every attempted unified-loop call exactly once, including
  malformed-args calls rejected by handlers, HITL, planning, pipeline safety-denied,
  conflict-failed, and rolled-back executions, while calls rejected by handler-side validation
  before the pipeline are not logged (calls that fail admission before name resolution log the
  requested, possibly aliased, name);
  child-agent internal executions are not recorded in this file, and
  `subagent_tool_calls` counts rows the producer flags as subagent-related (delegation calls such as
  spawn/send/wait, plus any child-context calls). Without logged calls is not automatically waste:
  conditionally needed tools (for example `request_user_input`, planning tools) are on the wire for
  runs that legitimately never call them, so judge by schema-token share from the budget split, not
  by name count alone.

A corpus baseline (34 local trajectory files, 2026-12-10): fixed overhead averaged about 11.6k
estimated tokens per call against about 53k of message history, and output was under 1% of input
tokens. The same corpus showed zero subagent-flagged calls, but that flag was always false in rows
recorded before the producer fix, so read it as unmeasured rather than absent. Re-measure before
acting on any of these numbers; they describe one operator's interactive history, not a benchmark.

## Compare policies after paid testing is authorized

1. Keep endpoint, exact model, service tier, reasoning effort, tool definitions/order, and task inputs fixed.
2. Use separate output files for each policy. Report cold starts separately from warm requests and compare the same
   number of turns. Include more than one conversation; one warm run cannot establish a general improvement.
3. Compare clearing thresholds using `history_projection_metrics`, total input, reads, writes, estimated cost, duration,
   and task success. Do not disable clearing simply to raise hit rate: retaining history increases context volume.
4. For native GPT-5.6/GPT-6 auxiliary calls, try `prompt_cache.providers.openai.auxiliary_explicit_cache = true`.
   It keeps only the stable instruction breakpoint and selects explicit-only caching. The default remains `false`.
   Compare disposable-suffix write savings against reduced suffix reuse on retries. Other backends and interactive
   requests retain their current policy. Prefixes still need the model's minimum cacheable length; do not add padding.
5. Use comparison diagnostics to investigate differences, then repeat. Label reported usage as measured and all
   price-derived costs as estimates. Record sample size, missing telemetry, idle gaps, and quality results.

## Prefix ordering contract

Provider prefix caches match from the first byte, so the harness keeps the prompt ordered from most stable
to most volatile and never rewrites an earlier byte mid-segment:

1. Stable prefix (cached): base contract, structured reasoning, shell profile, skills, the segment-frozen
   `## Environment` section, then caller-appended project instructions and primary-agent skills. The
   environment section is frozen at segment build by the local system-prompt cache (date-only, never clock
   time), so it is stable by construction and sits ahead of everything catalog-derived. Simple-task headless
   bundles recompose on catalog refresh, so a date rollover there is a genuine-change miss, not a stable hit.
2. Dynamic suffix (uncached): `## Active Tools` guidelines, planning/full-auto notices, agent runtime state
   and instructions, `[Harness Limits]`, `[Runtime Tool Catalog]`, `[Deferred Tools]`, and per-turn runtime
   context. The single dynamic-header list is `DYNAMIC_PROMPT_SECTION_HEADERS` in
   `vtcode-config` (`constants::prompt_cache`); the core stable-prefix hash and every provider wire split
   read it, so the classified header set cannot drift. Split semantics differ by design (wire cuts at the
   first dynamic header; the hash toggles per section): divergence can only over-rotate cache identity (a
   missed cache), never a false hit, because providers key caches on the actual prompt bytes.
3. Anthropic breakpoints (max 4): last function tool, stable system block, then rolling anchors on the last
   two qualifying user messages — long-enough text or any tool-result block, so long tool loops keep writing
   fresh prefixes. Long-context message hoisting is skipped while message anchoring is active because
   reordering history invalidates every later anchor.
4. Session keys stay stable per session (`vtcode:{provider}:{session}` lineage); catalog or prefix changes
   never rotate the key. Distinct prefixes still route distinctly via their prefix hash.

OpenRouter currently inherits automatic prefix caching only (no explicit `cache_control` annotations);
adding Anthropic-model-gated annotations there needs OpenRouter contract verification first.

## Retention and deferred optimizations

Native GPT-5.6/GPT-6 requests use `prompt_cache_options.ttl: "30m"`. `prompt_cache.providers.openai.stable_prefix_ttl`
can give the stable developer-instruction breakpoint a longer lifetime while history keeps the request TTL; it is
unset by default and applies only to native OpenAI routes. Model-aware gap advisories use 30 minutes even if legacy
24h retention is configured; legacy settings do not extend the modern TTL. Older supported routes retain their
configured policy; explicit legacy 24h retention uses a cautious 30-minute advisory because 24 hours is a maximum,
not a guarantee. Explicit warning thresholds remain overrides. A warning expresses possible expiry, not proof.
OpenAI-compatible services may implement different cache semantics; evaluate them with their own documentation.

Session cache keys and deterministic tool ordering remain unchanged. GPT-5.6+ keys separate accounting; older models
also use them for routing. Changing key scope requires a separate accounting/isolation decision, not an assumed speedup.

Do not introduce automatic prewarming without a paid latency/cost experiment: prewarm requests are billed.
Do not automatically inject reasoning `configuration_update` items: GPT-6 supports them only in standard single-agent
mode, and they conflict with automatic compaction/truncation and standalone `/responses/compact`, which VT Code uses.
Effort remains request-level. See the [reasoning guide](https://developers.openai.com/api/docs/guides/reasoning#change-reasoning-mid-conversation).

Source guidance: [OpenAI prompt caching](https://developers.openai.com/api/docs/guides/prompt-caching) and
[cache diagnostics](https://developers.openai.com/api/docs/guides/prompt-caching/diagnostics).
