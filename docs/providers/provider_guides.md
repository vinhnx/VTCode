# Provider Guides

This index collects provider-specific guides for configuring VT Code with different LLM backends.

## Provider whitelisting

Use `providers_whitelist` in `vtcode.toml` to restrict which providers VT Code may access. This is a governance control
for environments where only approved inference endpoints should be reachable — for example, a corporate gateway or an
air-gapped setup.

```toml
# Allow only corporate gateways + Gemini
providers_whitelist = ["opencode-zen", "opencode-go", "gemini"]
```

When `providers_whitelist` is non-empty:

- The `/model` picker shows only the listed providers.
- The first-run wizard offers only the listed providers.
- The startup validator rejects `agent.provider` values not in the list.
- Saving a model selection that falls outside the list is blocked.

When `providers_whitelist` is empty (the default), all built-in providers and `[[custom_providers]]` entries are
available.

Whitelist entries may be a built-in provider key or a `name` from `[[custom_providers]]`. Matching is case-insensitive.

See the [Configuration guide](../config/models.md#provider-whitelisting) for full details.

## Custom providers

Use `[[custom_providers]]` for an OpenAI-compatible endpoint that does not have a dedicated built-in provider. A custom
provider can represent a private gateway, an aggregator, or an internal inference service.

### Basic configuration

A typical entry includes a stable `name`, a human-friendly `display_name`, a `base_url`, and a default `model`. Set
`api_key_env` when the endpoint requires an API key. Use `models` to expose several known model IDs in the model picker.

```toml
[[custom_providers]]
name = "mycorp"
display_name = "MyCorp"
base_url = "https://llm.corp.example/v1"
api_key_env = "MYCORP_API_KEY"
model = "gpt-5-mini"
models = ["gpt-5-mini", "gpt-5.6-sol"]
context_window = 256000   # optional; defaults to 128000 tokens
```

Set the corresponding environment variable before launching VT Code:

```bash
export MYCORP_API_KEY="..."
```

Secure credentials are scoped by the custom provider `name` and `api_key_env`. They are not shared with another
configured endpoint that happens to reuse the same environment variable.

### Capability settings

`context_window` declares the provider capability in tokens. It controls the context size shown in the UI, automatic
compaction, and preflight token checks. When omitted, the provider uses the default context window. The separate
`context.max_context_tokens` setting can impose a lower session budget.

Use `api_format` when the endpoint needs an explicit request shape. Accepted values are `auto`, `openai-chat`,
`openai-responses`, and `anthropic-messages`. Omitting the field preserves legacy autodetection. An explicit value is
honored and does not silently fall back to another format.

Provider-level capability defaults are useful when the endpoint does not return model metadata. Supported defaults
include:

- `supports_tools`
- `supports_reasoning`
- `supports_reasoning_effort`
- `supports_vision`
- `supports_structured_output`
- `supports_parallel_tool_calls`
- `supports_prompt_cache_options` — opt-in support for `prompt_cache_options.ttl` on `openai-responses` routes
- `supports_context_caching`
- `supports_responses_compaction`
- `supports_context_edits`

Sampling values can also be pinned at the provider level or per model profile: `temperature` (0.0-2.0), `top_p`
(0.0-1.0), `top_k` (>= 0), `presence_penalty` / `frequency_penalty` (-2.0-2.0), `max_tokens` (> 0), and
`reasoning_effort`. Pinning `reasoning_effort` in a profile implies effort support for that model.

### Model profiles

Use sparse profiles for model-specific overrides:

```toml
[custom_providers.profiles."corp-model"]
api_format = "openai-responses"
context_window = 131072
temperature = 0.2            # sampling temperature (0.0-2.0)
# max_tokens = 8192          # overrides built-in per-task limits (800/2000)
reasoning_effort = "low"
supports_tools = true
supports_vision = false
supports_structured_output = true
supports_parallel_tool_calls = true
```

Profiles apply only to an existing model identifier. They do not add models to the picker. Use `model` or `models` on
the provider entry to control model availability.

When VT Code resolves a model's runtime shape, values are applied in this order, from highest to lowest priority:

1. The matching per-model profile
2. Provider-level capability defaults
3. Metadata returned by the provider
4. Conservative built-in defaults

Sampling values resolve on the same chain with one extra global layer beneath the provider: profile → provider default →
`agent.temperature` / `agent.reasoning_effort` globals → built-in per-task limits (`max_tokens` only). Simple sub-tasks
force `reasoning_effort = "minimal"` regardless of a profile pin, and Anthropic Messages backends (native
Anthropic/MiniMax, or `api_format = "anthropic-messages"` profiles) drop `temperature`, `top_p`, and `top_k` on every
request: Anthropic API version `2026-10-21` rejects them outright, so a pinned value never reaches the wire.

An explicit boolean `false` is honored at every level. Omitting `api_format` preserves autodetection, while an explicit
value selects that API shape.

Name-based OpenAI sampling gates apply to custom endpoints too: models named `gpt`, `gpt-5.2`, `gpt-5.4`, `gpt-5.5*`
accept sampling only while reasoning effort resolves to `none` (pinned values are silently omitted otherwise),
`gpt-5`/`gpt-5-mini`/`gpt-5-nano` never receive sampling parameters, and `gpt-6-astra`, `gpt-6-sol`, and `gpt-6-luna`
never receive sampling parameters (`temperature`/`top_p` are unsupported by the GPT-6 family). Prefer neutral model IDs
on gateways if you need pinned values on such names.

### Custom Responses cache lifetime

Set `supports_prompt_cache_options = true` in the custom provider defaults or an exact model profile only when the
endpoint accepts OpenAI Responses cache options. Profiles override provider defaults, including explicit `false`;
absence disables this capability. The flag does not enable it on `openai-chat`, `auto`, or Anthropic routes.
Select the lifetime globally with `prompt_cache.providers.openai.prompt_cache_ttl = "12h"` (default: `"30m"`).
Both the global prompt-cache switch and the OpenAI provider cache switch must remain enabled. This opt-in does
not enable native-only comparison diagnostics or explicit breakpoints. Endpoint errors are surfaced without a
silent TTL downgrade. Check the endpoint's pricing before enabling longer writes; see the
[prompt-caching guide](../tools/prompt_caching_guide.md#openai).

### Validate the configuration

List built-in and custom providers to confirm your user configuration was picked up (`vtcode models config` only
supports built-in providers, so edit the user configuration file directly for custom providers):

```bash
vtcode models list
```

Run a simple request after configuration:

```bash
vtcode ask "Summarize this repository"
```

Worked examples: [Atlas Cloud](./atlascloud.md), [OmniRoute](./omniroute.md), [OpenLLM](./openllm.md),
[Hopscotch](./hopscotch.md), and [Infer](./infer.md). See the
[Configuration guide](../config/models.md#custom_providers) for the complete field reference and precedence rules.

## Collapsed tool-result disclosure

When compact transcript review or bounded tool-output mode hides most of a tool result, VT Code adds one exact
disclosure per user turn to canonical conversation history, after the first bounded tool result of that turn, for every
provider and model. Copies already sent are never moved or removed, so each request only appends to the previous one
(required by models that bind replayed thinking to the exact prior prefix, and by prompt caches):

```text
Only you see that command's output — the user's terminal shows at most a few lines of it, and routine tool failures stay hidden entirely. If the user needs to read any of it, put it in your reply; never reference hidden details as if the user saw them.
```

Provider adapters translate that typed history marker into their supported system, history, instructions, or transcript
representation. Anthropic wire routes whose selected provider/model capability supports it use
`clear_at: "next_user_message"` with the required beta; unsupported Anthropic models and gateways use a top-level system
directive. Routes without that capability never receive the Anthropic-only `clear_at` field, and receive only the latest
copy, so a folded system prompt stays constant. Complete tool output remains available in Transcript Review, so this
disclosure does not replace the retained evidence or expose provider chain-of-thought.

## Google Gemini

- **Official docs:** [Gemini API models](https://ai.google.dev/gemini-api/docs/models) ·
  [Gemini 4 Carbon](https://ai.google.dev/gemini-api/docs/models/gemini-4-carbon) ·
  [Gemini deprecations](https://aistudio.google.com/docs/deprecations) ·
  [Gemini 4 Argon](https://ai.google.dev/gemini-api/docs/models/gemini-4-argon) ·
  [Gemini 4 Neon](https://ai.google.dev/gemini-api/docs/models/gemini-4-neon) ·
  [Gemini 4 Hydrogen](https://ai.google.dev/gemini-api/docs/models/gemini-4-hydrogen) ·
  [Gemini 3.8 Flash](https://ai.google.dev/gemini-api/docs/models/gemini-3.8-flash) ·
  [Gemini Nano Banana 2.1](https://ai.google.dev/gemini-api/docs/models/gemini-nano-banana-2.1)
- **Provider key:** `gemini` (env: `GEMINI_API_KEY` or `GOOGLE_API_KEY`)
- **Default model:** `gemini-3.8-flash`
- **Curated models:**
  - `gemini-4-neon` — frontier intelligence with fast end-to-end task completion across complex software engineering,
    knowledge work, and science, unified 1M context window (input, thinking, and output share one window), 64K sync
    output, tunable thinking (low/medium/high/xhigh, high default), and long decode up to 1M output tokens. Pricing is
    $3.00 per 1M input tokens and $15.00 per 1M output tokens. Explicit `cachedContents` is not supported; implicit
    caching applies automatically, and VT Code's `[prompt_cache] mode = "explicit"` setting is ignored for this model.
    Sampling parameters (`temperature`, `top_p`, `top_k`) are ignored by the API.
  - `gemini-4-hydrogen` — fast and efficient model for everyday coding and agentic workflows, unified 1M context
    window (input, thinking, and output share one window), 64K sync output, tunable thinking (low/medium/high/xhigh,
    high default). Explicit `cachedContents` is not supported; implicit caching applies automatically, and VT Code's
    `[prompt_cache] mode = "explicit"` setting is ignored for this model (requests use the implicit shape). Sampling
    parameters (`temperature`, `top_p`, `top_k`) are ignored by the API.
  - `gemini-4-carbon` — strongest reasoning model for sustained agentic coding, multimodal knowledge work, scientific
    reasoning, and cybersecurity defense, unified 1M context window (input, thinking, and output share one window),
    64K sync output, tunable thinking (low/medium/high, medium default). Spends more thinking tokens per turn than
    Argon; use for complex root-cause debugging, architectural design, scientific proofs, and security auditing.
    Explicit `cachedContents` is not supported; implicit caching applies automatically, and VT Code's
    `[prompt_cache] mode = "explicit"` setting is ignored for this model (requests use the implicit shape). Sampling
    parameters (`temperature`, `top_p`, `top_k`) are ignored by the API.
  - `gemini-4-argon` — deprecated. Effective December 15, 2026, requests automatically route to `gemini-4-carbon` at
    Carbon rates; use Carbon instead. Before then, it was a flagship reasoning model with a unified 1M context window
    (input, thinking, and output share one window), 64K sync output, tunable thinking (low/medium/high, medium default).
    Explicit `cachedContents` is not supported; implicit caching applies automatically, and VT Code's
    `[prompt_cache] mode = "explicit"` setting is ignored for this model (requests use the implicit shape). Sampling
    parameters (`temperature`, `top_p`, `top_k`) are ignored by the API.
  - `gemini-3.8-flash` — most intelligent Flash for long-horizon SWE and agents, 1M context, tunable thinking
    (low/medium/high)
  - `gemini-3.6-flash` — flash model with improved reasoning and efficiency, 1M context
- **Nano Banana 2.1 output limitation:** Google’s API can return generated images, but VT Code currently cannot surface
  image artifacts. If Gemini returns image data, VT Code returns an explicit unsupported-output error rather than
  silently discarding it. The model remains listed with Google’s API capabilities; text output is still supported.
- **Features:** Streaming, tool calls, structured output, image/video/audio input, context caching, code execution, and
  configurable reasoning effort
- **Hard-prompt timeouts:** Argon at `high` thinking can take several minutes per turn. If long reasoning turns time
  out, raise `timeouts.streaming_ceiling_seconds` (default `600`); Google recommends at least 15 minutes for hard
  prompts. Single responses are capped at 64K tokens — VT Code does not use long decode (Interactions
  `background: true`); long work proceeds across turns instead.
- Configuration details are covered in the main
  [Getting Started guide](../user-guide/getting-started.md#api-requirements).
- Models and constants are defined in
  [`crates/codegen/vtcode-config/src/constants/models/google.rs`](../../crates/codegen/vtcode-config/src/constants/models/google.rs).

## OpenAI

- **Official docs:**
  - [API reference index](https://developers.openai.com/api/reference/llms.txt)
  - [Models catalog](https://developers.openai.com/api/docs/models)
  - [Deprecations](https://developers.openai.com/api/docs/deprecations)
- Follow the [Getting Started guide](../user-guide/getting-started.md#api-requirements) for API key setup.
- See
  [`crates/codegen/vtcode-config/src/constants/models/openai.rs`](../../crates/codegen/vtcode-config/src/constants/models/openai.rs)
  for the latest supported models.
- **Authentication for `provider = "openai"`:** API key only. Run `vtcode secret add openai` or set
  `OPENAI_API_KEY`; use `/secret` to manage stored keys.
- **ChatGPT plans:** install the Codex CLI and run `vtcode login openai`. It signs in through the official Codex
  sidecar and saves `provider = "codex"`; without Codex it fails and leaves the provider unchanged. VT Code no longer
  has its own ChatGPT login: `--unofficial`, `--from-codex`, Codex `auth.json` reuse, and `[auth.openai]` were removed
  on 2026-12-07.
- **Sessions from older releases:** a stored ChatGPT session is never used. With no API key, startup fails with a
  migration message; `vtcode logout openai` (or `/logout openai`) deletes the session.
- **Login/logout commands:**
  - CLI: `vtcode login openai`, `vtcode login codex`, `vtcode logout openai`, `vtcode auth openai`
  - TUI: `/login openai` (prints the Codex instructions), `/logout openai`, `/auth`
- See the [OAuth authentication guide](../guides/oauth-authentication.md) for full details.
- **Endpoint override (`OPENAI_BASE_URL`):** intentional and stable. Resolution order is explicit config `base_url` →
  `OPENAI_BASE_URL` → built-in default (`https://api.openai.com/v1`), so a
  local recording proxy works without code changes or TLS interception. Point it at a proxy for one run to capture the
  full exchange, then replay offline:

  ```bash
  OPENAI_BASE_URL=http://127.0.0.1:8931/v1 vtcode ask "say ok"
  ```

  VT Code speaks the Responses API: it appends `/responses` to the resolved base URL, so a gateway must serve
  `POST <base>/responses` returning `{"output": [...]}`. A Chat-Completions-only gateway fails with
  `Invalid Responses API format: missing output array`, which means the endpoint was reached but answered in the
  wrong dialect.
- VT Code's default OpenAI profile is `gpt-5.4` with `reasoning_effort = "none"` and `verbosity = "medium"`; raise
  reasoning only when the task shape justifies the extra latency.
- VT Code applies a compact GPT-5.4 prompt contract rather than a verbatim cookbook prompt: compact outputs, low-risk
  follow-through, dependency-aware tool use, completeness checks, verification, and conditional grounding/citation
  rules.
- **Structured Outputs:** auxiliary calls that request a JSON schema (persistent memory, tool-failure diagnosis) send
  strict `text.format` on `/responses` or `response_format` on `/v1/chat/completions`; JSON mode is sent as
  `{"type":"json_object"}`. This applies to API-key and compatible Responses routes. A `refusal` finish reason is
  surfaced as a typed refusal (with `message.refusal` text) instead of being reported as a generic error.
- Deprecated models (gpt-5, gpt-5-mini, gpt-5-nano, o3, o4-mini, gpt-5-codex, gpt-5.1-codex, gpt-5.1, gpt-5.3-codex,
  gpt-5.4-nano, gpt-4o, gpt-4o-mini, gpt-4.1, gpt-4.1-mini, etc.) are removed from the
  model picker but retained in routing constants for backward compatibility with existing configs.
- **GPT-6.3 Astra (`gpt-6.3-astra`):** flagship OpenAI model for hardest coding, visual design, and professional work
  (1,050,000 context, 128k max output, reasoning `low`/`medium`/`high` (default)/`xhigh`/`max` plus `persistent`;
  $8 input / $40 output per 1M). Native audio and video understanding inputs. Supports Fast mode; does not support Pro
  mode or Ultrafast mode. **Persistent reasoning:** set `agent.reasoning_effort = "persistent"` (or pick Persistent in
  `/model`) to send `reasoning.experimental.persistent.deadline = "24h"` with the hosted `clock` tool and no fixed
  effort — the model manages its own time toward the deadline across tool calls. Persistent is advertised only on
  native `gpt-6.3-astra`; every other model and route (including Merge Gateway and OpenRouter) omits or rejects it.
  `/persistent [on|off]` toggles it for the current native route (off restores the preset default effort). The header
  shows the remaining window once the server reports one (`persistent · 23h41m left`); if a tool result lands after
  the cutoff, the next request renews the window with a `configuration_update` item, and a turn cut short by the
  deadline explains how to continue. Planning turns fall back to a fixed effort instead of persistent mode.
  Same Responses API route, GPT-6 prompt contract, explicit cache breakpoints, and `30m` cache TTL as 6.2 Astra;
  sampling and logprobs unsupported.
- **GPT-6.2 Astra (`gpt-6.2-astra`):** most capable OpenAI model for hardest end-to-end work (1,050,000 context, 128k max
  output, reasoning `low`/`medium` (default)/`high`/`xhigh`/`max` — `none`/`minimal` unsupported;
  $8 input / $40 output per 1M). Same Responses API route, GPT-6 prompt contract, explicit cache
  breakpoints, and `30m` cache TTL as Astra/6.1 Sol; sampling and logprobs unsupported. Supports the
  Multi-agent beta (`responses_multi_agent=v1`) for subagent delegation.
- **GPT-6.2 Sol (`gpt-6.2-sol`):** go-to model for everyday coding and agents at scale (1,050,000 context, 128k max output,
  reasoning `low`/`medium` (default)/`high`/`xhigh`/`max` — `none`/`minimal` unsupported; $2 input / $10 output per 1M).
  Same Responses API route, GPT-6 prompt contract, explicit cache breakpoints, and `30m` cache TTL as 6.2 Astra; sampling
  and logprobs unsupported. Also supports the Multi-agent beta.
- **GPT-6 Astra (`gpt-6-astra`):** most capable OpenAI model for end-to-end agentic work (1,050,000 context, 128k max
  output, reasoning `low`/`medium`/`high`/`xhigh`/`max`). The catalog drives its Responses API route, sampling and
  logprob capabilities, cache TTL, prompt contract, and supported reasoning levels. Unsupported reasoning requests are
  blocked before transport unless `agent.allow_reasoning_effort_downgrade` explicitly permits selection of the nearest
  lower catalog level.
- **GPT-6 Sol (`gpt-6-sol`):** cost-efficient high-end GPT-6 model for demanding professional work (1,050,000 context,
  128k max output, reasoning `low`/`medium`/`high`/`xhigh`/`max`, default `medium`). Same Responses API route, GPT-6
  prompt contract, explicit cache breakpoints, and `30m` cache TTL as Astra; sampling and logprobs unsupported.
- **GPT-6.1 Sol (`gpt-6.1-sol`):** near-Astra performance for complex coding, computer use, and professional work at a
  lower cost ($2 input / $10 output per 1M, 1,050,000 context, 128k max output, reasoning `low`/`medium`
  (default)/`high`/`xhigh`/`max` — `none`/`minimal` unsupported). Same Responses API route, GPT-6 prompt contract,
  explicit cache breakpoints, and `30m` cache TTL as Astra/Sol; sampling and logprobs unsupported.
- **GPT-6.1 Terra (`gpt-6.1-terra`):** fast, efficient model for visual reasoning, precise computer use, and clear,
  natural writing ($1 input / $5 output per 1M, 1,050,000 context, 128k max output, reasoning `none`/`low`/`medium`
  (default)/`high`/`xhigh`/`max`). Same Responses API route, GPT-6 prompt contract, explicit cache breakpoints, and
  `30m` cache TTL as 6.1 Sol; sampling and logprobs unsupported. Tool calling requires the Responses API.
- **GPT-6 Luna (`gpt-6-luna`):** fast cost-efficient GPT-6 model for high-volume latency-sensitive workloads (1,050,000
  context, 128k max output, reasoning `low`/`medium`/`high`/`xhigh`/`max`, default `medium`). Same Responses API route,
  GPT-6 prompt contract, explicit cache breakpoints, and `30m` cache TTL as Astra; sampling and logprobs unsupported.
- **Service tiers:** Use `/fast [on|off]` to toggle ultrafast on 6.2 Astra/Sol, Astra, and 6.1 Sol; `/fast off` clears
  the override. See the [fast mode guide](../development/fast-mode.md). `provider.openai.service_tier` accepts `flex`,
  `priority`, and `ultrafast` (`ultrafast` is native-OpenAI-only; see the config field reference). `ultrafast` is the
  fastest tier: supported on `gpt-6.2-astra`, `gpt-6.2-sol`, `gpt-6-astra`, and `gpt-6.1-sol`
  (`model = "gpt-6-astra"` + `service_tier = "ultrafast"` on every `response.create`). It costs more and has separate
  rate limits from Standard and Fast modes (check your organization's limits; Astra defaults 500k / 1M / 5M TPM and
  6.1-sol 1M / 4M / 40M TPM). Data residency is US-only on 6.2 Astra/Sol, US/global on Astra, and US/EU/global on
  6.1-sol. Pair it with `provider.openai.websocket_mode = true` to keep one persistent Responses WebSocket +
  `previous_response_id` chain across turns and tool results — HTTP handshake overhead erodes the speedup on agentic
  tool-call bursts.
  When OpenAI rejects the requested tier for a model — unsupported
  tier, account/model enablement gap, or project policy — VT Code remembers the rejection for that model and retries the
  request once without the tier (serving the provider default) instead of failing the turn.
- **WebSocket streaming:** `provider.openai.websocket_mode = true` covers generation and both streaming APIs.
  One connection serializes responses and sends only new input when completed history matches. Startup
  failure uses HTTP SSE once; failure after output emits a stream error without replay. Cancellation and
  early drop clear the socket and continuation. See the [development guide](../development/responses-websocket-streaming.md).
- File inputs are supported for native OpenAI Responses API requests through `input_file` parts.
- Supported file input fields in VT Code message parts: `file_id`, `file_data`, `file_url`, `filename`.
- Inline `file_data` is serialized as a MIME-prefixed base64 data URL (for example,
  `data:text/markdown;base64,...` for `@README.md`); existing data URLs are preserved.
  Raw base64 in replayed messages is normalized without rewriting stored history. See the
  [file-input contract](../development/responses-websocket-streaming.md#inline-file-inputs) and
  [official OpenAI guide](https://developers.openai.com/api/docs/guides/file-inputs).
- `file_url` is Responses API only; VT Code rejects `file_url` when a request uses Chat Completions.
- VT Code only upgrades local non-image file refs such as `@report.pdf` and `@"Quarterly Deck.pptx"` into structured
  file attachments for native OpenAI Responses sessions on `api.openai.com`.
- Remote external document URLs such as `@https://example.com/letter.pdf` are also only elevated to structured
  `file_url` inputs for native OpenAI Responses sessions.
- OpenAI-compatible endpoints and other providers keep non-image `@file` refs as plain
  text plus file-reference metadata so the agent can resolve the path and read the file with tools.
- Raw image paths still use the existing multimodal image path flow. Non-image files require explicit `@...` references.
- Official OpenAI Responses replays now preserve assistant phase metadata for replayed assistant history (`commentary`
  for tool-oriented turns, `final_answer` for completed answers) when the target GPT model supports it. This metadata
  does not require a natural-language pre-tool announcement. VT Code does not send this field to Chat Completions,
  tool/user items, or non-native OpenAI-compatible endpoints.
- OpenAI Responses hosted tools currently map through `ToolDefinition` for `web_search`, `file_search`, hosted
  `tool_search`, and remote `mcp`, with hosted config passed through directly on each tool entry.
- OpenAI hosted shell mounts are configured through `provider.openai.hosted_shell` in `vtcode.toml`.
- Hosted shell skill mounts support both `skill_reference` and `inline` bundle entries; VT Code forwards them to OpenAI
  but does not upload/create hosted skills in this path.
- This hosted-shell workflow is separate from VT Code's local `SKILL.md` filesystem skills.
- For large corpora, prefer File Search/Retrieval instead of sending full files inline.
- For spreadsheet-heavy analysis, use Hosted Shell workflows instead of large inline sheet prompts.

## Anthropic

- **Provider key:** `anthropic` (env: `ANTHROPIC_API_KEY`)
- **Default model:** `claude-sonnet-5`
- **Curated models:** `claude-sonnet-5-5`, `claude-sonnet-5`, `claude-fable-5`, `claude-fable-5-1`, `claude-fable-5-2`,
  `claude-mythos-5`, `claude-mythos-5-1`, `claude-opus-5`, `claude-opus-5-5`, `claude-opus-4-8`, `claude-sonnet-4-6`, and
  `claude-haiku-4-5`
- Collapsed or bounded tool output is disclosed to every provider/model with the fixed turn-scoped notice. Anthropic
  wire routes use `clear_at: "next_user_message"` plus the required beta only when the selected provider/model
  capability allows it; unsupported Claude models and other routes use ordinary top-level system/history mapping.
- Key management and defaults mirror the Gemini/OpenAI flow in
  [Getting Started](../user-guide/getting-started.md#api-requirements).
- Supported model IDs live in
  [`crates/codegen/vtcode-config/src/constants/models/anthropic.rs`](../../crates/codegen/vtcode-config/src/constants/models/anthropic.rs).

- **Fast mode:** `/fast [on|off]` and `/model` support native Claude API `claude-opus-5-5`, `claude-opus-5`,
  and explicitly selected `claude-opus-4-8`. Set `provider.anthropic.speed = "fast"` for premium pricing;
  `"standard"` or unset uses standard speed. Other routes retain dormant preferences. Switching speeds
  invalidates prompt-cache reuse. See [fast mode](../development/fast-mode.md).

## DeepSeek

- **Provider key:** `deepseek`
- **Authentication:** `DEEPSEEK_API_KEY` environment variable
- **Base URL:** `https://api.deepseek.com/v1`, override with `DEEPSEEK_BASE_URL`
- **Default model:** `deepseek-v4-pro`
- **Curated models:**
  - `deepseek-v4-pro` — high-performance reasoning model with advanced thinking capabilities
  - `deepseek-v4-flash` — official release with significantly enhanced agent capabilities for coding and tool use
- **Features:** Streaming, tool calls, structured output, and reasoning support

## xAI (Grok)

- **Official docs:** [xAI Docs](https://docs.x.ai) · [Models](https://docs.x.ai/developers/models)
- **Provider key:** `xai`
- **Authentication:** `XAI_API_KEY` environment variable
- **Setup:** Set `XAI_API_KEY` from the [xAI Console](https://console.x.ai/), then configure `provider = "xai"` in
  `vtcode.toml`
- **Default model:** `grok-4.6`
- **Curated models:**
  - `grok-4.6` — flagship reasoning model, 500k context, reasoning_effort (low/medium/high/xhigh)
  - `grok-4.5` — previous flagship reasoning model, 500k context
  - `grok-4.3` — balanced general-purpose model, 1M context
  - `grok-build-0.1` — fast coding model for agentic software engineering, 256k context
- **Features:** Streaming, tool calls, structured output, image input, configurable reasoning effort, native
  `/responses/compact` compaction for curated Grok models, and 500k-token context

## Meta AI

- **Guide:** [Meta AI Integration](./meta.md)
- **Official docs:** [LLM documentation](https://dev.meta.ai/docs/llms.txt) ·
  [Models](https://developer.meta.com/ai/models)
- **Provider key:** `meta`
- **Authentication:** `META_API_KEY` or Meta's documented `MODEL_API_KEY`
- **Base URL:** `https://api.meta.ai/v1`, override with `META_BASE_URL`
- **Default model:** `muse-spark-1.3`
- **Curated models:** Muse Wonder 1.0, Muse Wonder Full 1.0 (Muse Code subscription), Muse Spark 1.3, and the
  efficient Muse Ember 1.1 and 1.0 execution models
- **Features:** Streaming, tool calls, structured output, multimodal input, reasoning effort, and 1M-token context

## NVIDIA NIM

- **Guide:** [NVIDIA NIM Integration](./nvidia.md)
- **Official docs:** [NVIDIA API catalog](https://build.nvidia.com/llms.txt) ·
  [NIM API reference](https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html)
- **Provider key:** `nvidia`
- **Authentication:** `NVIDIA_API_KEY` (Bearer token)
- **Base URL:** `https://integrate.api.nvidia.com/v1`, override with `NVIDIA_BASE_URL`
- **Default model:** `nvidia/nemotron-3-ultra-550b-a55b`
- **Curated picker models:** Nemotron 3 Ultra, Nemotron 3 Super, Nemotron 3 Nano, GLM-5.2, and DeepSeek V4 Flash
- **Features:** Streaming, tool calls, structured output, 1M-token context, and NVIDIA reasoning-content extraction

## Merge Gateway

- **Guide:** [Merge Gateway Integration](./merge-gateway.md) · [Quick Reference](./merge-gateway-quick-reference.md)
- **Official docs:** [Merge Gateway API overview](https://docs.merge.dev/merge-gateway/api-overview/llms.txt) ·
  [Coding-agent integration](https://docs.merge.dev/merge-gateway/features/use-in-your-ide/overview)
- **Provider key:** `merge-gateway`
- **Authentication:** `MERGE_GATEWAY_API_KEY` (Bearer token; create a key in the
  [Merge dashboard](https://dashboard.merge.dev/))
- **Base URL:** `https://api-gateway.merge.dev/v1` (native Responses), override with `MERGE_GATEWAY_BASE_URL`; explicit
  `/v1/openai` selects legacy Chat Completions
- **Default model:** `default_routing`
- **Curated picker models:** `openai/gpt-5.5`, `anthropic/claude-opus-5`, `anthropic/claude-opus-5-5`,
  `anthropic/claude-sonnet-5`, `anthropic/claude-sonnet-5-5`, `google/gemini-3.6-flash`, `google/gemini-3.7-flash`,
  `google/gemini-4-argon`, `google/gemini-4-carbon`, `google/gemini-4-neon`, `google/gemini-4-hydrogen`,
  `deepseek/deepseek-v4-pro-0813`,
  `deepseek/deepseek-v4-flash-0731`, `xai/grok-4.6`, `qwen/qwen3.8-max`,
  `minimax/minimax-h3`, `minimax/minimax-m3.1-flash`, `moonshot/kimi-k3`, `moonshot/kimi-k3.1-pro`,
  `thinkingmachines/inkling`, `zai/glm-5.3-flash`,
  `zai/glm-5.3-flashx`, `openai/gpt-5.6-luna`, `openai/gpt-5.6-sol`, `openai/gpt-5.6-terra`, `openai/gpt-6.2-astra`,
  `openai/gpt-6.2-sol`, `openai/gpt-6-astra`,
  `openai/gpt-6-sol`, `openai/gpt-6.1-sol`, `openai/gpt-6.1-terra`, `openai/gpt-6-luna`, `mistral/mistral-large-4-0`,
  `anthropic/claude-fable-5-1`, `anthropic/claude-fable-5-2`, and `meta/muse-spark-open`
- **Features:** Native Responses, streaming, tool calling, structured outputs, authenticated paginated model catalog,
  cache-backed picker metadata, and arbitrary explicit Merge route IDs
- **Limitations:** Reasoning controls remain route-specific and are not inferred generically; routing metadata and
  billed cost remain outside VT Code's normalized response fields. Explicit `/v1/openai` endpoints retain the legacy
  compatibility path.

## GitHub Copilot

- **Guide:** [GitHub Copilot Managed Auth](./copilot.md)
- **Runtime dependency:** `copilot` must be installed and runnable for login/logout
- **Optional fallback:** `gh` is only used when VT Code probes an existing GitHub CLI auth session
- **Commands:** `vtcode login copilot`, `vtcode logout copilot`, `/login copilot`, `/logout copilot`

## OpenRouter Marketplace

- **Guide:** [OpenRouter Integration](./openrouter.md)
- **Official docs:**
  - [API overview](https://openrouter.ai/docs/api-reference/overview/llms)
  - [Streaming](https://openrouter.ai/docs/api-reference/streaming/llms)
  - [Model catalog](https://openrouter.ai/docs/llms)
- OpenRouter's default model: `xiaomi/mimo-v2.6-pro`. Xiaomi MiMo V2.6 Flash and V2.6 Pro UltraSpeed are also available.
  VT Code's global default is Anthropic with `claude-sonnet-5`.
- For Meta Muse, prefer the official [`meta` provider](./meta.md) when direct Meta access is desired. OpenRouter's
  `meta/...` entries are separately namespaced marketplace routes.
- **Meta Muse models via OpenRouter:** `meta/muse-glimmer-30b`, `meta/muse-spark-1.3` and `meta/muse-spark-open`
- **Curated picker catalog:** `openrouter/meta/muse-glimmer-30b`, `openrouter/meta/muse-spark-1.3`,
  `openrouter/meta/muse-spark-open`,
  `openrouter/deepseek/deepseek-chat`, `openrouter/z-ai/glm-5.1`, `openrouter/z-ai/glm-5.2`,
  `openrouter/z-ai/glm-5.3-flash`, `openrouter/z-ai/glm-5.3-flashx`, `openrouter/moonshotai/kimi-k3`,
  `openrouter/moonshotai/kimi-k2.6`, `openrouter/moonshotai/kimi-k2.7-code`, `openrouter/qwen/qwen3.7-max`,
  `openrouter/tencent/hy3-preview`, `openrouter/x-ai/grok-build-0.1`, `openrouter/x-ai/grok-4.6`,
  `openrouter/xiaomi/mimo-v2.6-pro`, `openrouter/xiaomi/mimo-v2.6-flash`, `openrouter/xiaomi/mimo-v2.6-pro-ultraspeed`,
  `openrouter/poolside/laguna-m.1:free`, `openrouter/poolside/laguna-s-2.1:free`,
  `openrouter/minimax/minimax-m3.1-flash:free`,
  `openrouter/google/gemini-3.5-flash-lite`, `openrouter/google/gemini-3.6-flash`, `openrouter/google/gemini-3.7-flash`,
  and `openrouter/qwen/qwen3.8-27b`
- **Xiaomi MiMo models:**
  - `xiaomi/mimo-v2.6-pro` — flagship agentic model, 1M context, reasoning + tool calls
  - `xiaomi/mimo-v2.6-flash` — efficient high-volume model, 1M context, reasoning + tool calls
  - `xiaomi/mimo-v2.6-pro-ultraspeed` — fastest flagship variant, 1M context, reasoning + tool calls

## Atlas Cloud

- **Guide:** [Atlas Cloud Integration](./atlascloud.md)
- **Official docs:**
  - [LLM / Chat](https://www.atlascloud.ai/docs/models/llm)
  - [FAQ](https://www.atlascloud.ai/docs/en/faq)
- **Integration mode:** configure Atlas Cloud through VT Code's `[[custom_providers]]` support because the LLM endpoint
  is OpenAI-compatible.
- **Base URL:** `https://api.atlascloud.ai/v1`
- **Recommended model:** start with `deepseek-ai/deepseek-v4-flash` (DeepSeek's latest flash model, 1M context, $0.14/M
  input tokens).

## Vercel AI Gateway

- **Guide:** [Vercel AI Gateway Integration](./vercel-ai-gateway.md) ·
  [Quick Reference](./vercel-ai-gateway-quick-reference.md)
- **Official docs:** [Vercel AI Gateway](https://vercel.com/docs/ai-gateway) ·
  [Getting started](https://vercel.com/docs/ai-gateway/getting-started)
- **Provider key:** `vercel` (aliases: `vercel-ai-gateway`, `ai-gateway`)
- **Auth:** `AI_GATEWAY_API_KEY` (Bearer token; create a key in the [Vercel dashboard](https://vercel.com/dashboard)
  under AI Gateway)
- **Base URL:** `https://ai-gateway.vercel.sh/v1` (OpenAI Chat Completions compatible), override with
  `VERCEL_AI_GATEWAY_BASE_URL`
- **Default model:** `anthropic/claude-sonnet-5`
- **Curated models:** 16 models from Anthropic, OpenAI, Google, DeepSeek, Moonshot, Alibaba, and MiniMax
- **Features:** Streaming, tool calls, structured output, reasoning traces (all curated models except
  `alibaba/qwen3-coder-next`), zero token markup, automatic failover, and unlisted gateway `vendor/model` IDs accepted
- **Shared IDs:** several curated IDs also exist in OpenRouter's catalog; set `provider = "vercel"` explicitly when
  configuring the model string (picking from the `/model` picker always routes to Vercel)

## OmniRoute

- **Guide:** [OmniRoute Integration](./omniroute.md)
- **Integration mode:** configure OmniRoute through `[[custom_providers]]` as an OpenAI-compatible gateway.
- **Local base URL:** `http://localhost:20128/v1`
- **Default model:** `auto` delegates model selection and fallback to OmniRoute.
- **Features:** Chat Completions, optional Responses API routing for compatible models, streaming, and function tools
  through VT Code's shared OpenAI-compatible transport.

## OpenLLM

- **Guide:** [OpenLLM Integration](./openllm.md)
- **Official docs:** [OpenLLM documentation](https://docs.openllm.sh)
- **Integration mode:** configure OpenLLM through `[[custom_providers]]` as a local-first gateway that routes API keys,
  OAuth subscription accounts, and local models.
- **Local base URL:** `http://127.0.0.1:8787/v1` (cloud origin: `https://www.openllm.sh/v1`)
- **Auth:** `OPENLLM_API_KEY`. The local daemon uses your saved OpenLLM login, so any non-empty placeholder works there.
  The cloud origin needs an `sk-llm-` key.
- **Default model:** `plus`. The `ultra`, `plus`, and `lite` aliases are built-in chains that depend on the accounts you
  have connected.
- **Features:** Chat Completions, streaming, and function tools through VT Code's shared OpenAI-compatible transport.

## Hopscotch

- **Guide:** [Hopscotch Integration](./hopscotch.md)
- **Official docs:** [Hopscotch documentation](https://docs.hopscotchlabs.ai)
- **Integration mode:** configure Hopscotch through `[[custom_providers]]` as an OpenAI-compatible router.
- **Base URL:** `https://api.hopscotchlabs.ai/v1`
- **Auth:** `HOPSCOTCH_API_KEY`
- **Default model:** `google-aistudio/gemini-4-neon`. Model IDs name the serving provider (`provider/model`).
- **Features:** Chat Completions, streaming, and function tools through VT Code's shared OpenAI-compatible transport.
  Hopscotch also serves `/v1/embeddings`, which this setup does not use.

## Infer

- **Guide:** [Infer Integration](./infer.md)
- **Official docs:** [Infer documentation](https://infer.flow7.org/docs)
- **Integration mode:** configure Infer through `[[custom_providers]]` as an OpenAI-compatible API.
- **Base URL:** `https://infer.flow7.org/v1`
- **Auth:** `INFER_API_KEY`
- **Default model:** `infer/claude-opus-5-5:low-cost`. Model IDs end in the route (`infer/<model>:<route>`).
- **Features:** Chat Completions, streaming, and function tools through VT Code's shared OpenAI-compatible transport.

## Xiaomi MiMo

- **Provider key:** `mimo`
- **Docs:** [Xiaomi MiMo Platform](https://platform.xiaomimimo.com/docs/en-US/welcome)
- **Pricing:** [Pay-as-you-go](https://platform.xiaomimimo.com/docs/en-US/price/pay-as-you-go) ·
  [Subscription](https://platform.xiaomimimo.com/docs/en-US/price/tokenplan/subscription) ·
  [Quick Access](https://platform.xiaomimimo.com/docs/en-US/price/tokenplan/quick-access)
- **Setup:** Set `MIMO_API_KEY` or use the MiMo provider in VT Code's configuration
- **Models:**
  - `mimo-v2.6-pro` — flagship agentic model, 1M context, deep thinking
  - `mimo-v2.6-flash` — efficient high-volume model (text, image, audio, video), 1M context
  - `mimo-v2.6-pro-ultraspeed` — fastest flagship variant, 1M context

## Ollama Local & Cloud Models

- **Guide:** [Local Inference Servers](./local-servers.md) (unified `/local` command)
- **Setup:** Install and run Ollama locally ([official install](https://ollama.com/download))
- **Configuration:** Local usage needs no key; set `OLLAMA_API_KEY` to access Ollama Cloud
- **Default model:** `inkling-2-mini:26b-a5b` (local); `inkling-2-small:cloud` is the default Ollama Cloud model
- **Curated local catalog:** `qwen4:35b-a3b`, `qwen3.8:27b`, `gemma4:e4b`, `gemma4:26b`, `gpt-oss:20b`, and
  `inkling-2-mini:26b-a5b`, plus current Ollama Cloud models
- **Cloud models:** Use IDs like `inkling-2-small:cloud` with `OLLAMA_BASE_URL=https://ollama.com`
- **Custom models:** Use the `custom-ollama` option in the model picker to enter any locally or cloud-available model ID
- **Base URL:** Configurable via `OLLAMA_BASE_URL` (defaults to `http://localhost:11434`)
- **Context and keep-alive:** Configure `OLLAMA_NUM_CTX` and `OLLAMA_KEEP_ALIVE`; 64K+ context is recommended for coding
- **Features:** Native `/api/chat`, cached `/api/show` capability discovery, streaming tools, structured output, thinking
  traces, and cached-token usage

## LM Studio Local Server

- **Guide:** [LM Studio Provider Guide](./lmstudio.md)
- **Server:** Enable the OpenAI-compatible Developer server in LM Studio (defaults to `http://localhost:1234/v1`)
- **Environment:** Optional `LMSTUDIO_API_KEY` when auth is enabled; override host/port via `LMSTUDIO_BASE_URL`
- **Default model:** `unsloth/Inkling-2-Mini-GGUF` (local inference)
- **Catalog:** Qwen4 35B A3B, Qwen3.8 27B, Gemma 4 E4B, Gemma 4 26B A4B, GPT-OSS 20B, and Inkling 2 Mini, plus any custom
  GGUF models you expose
- **Discovery:** Prefers authenticated `/api/v1/models` with `/v1/models` fallback
- **Features:** Streaming, tool calling, structured output, loaded-model detection, and `reasoning_content` parsing

## llama.cpp Local Server

- **Guide:** [llama.cpp Provider Guide](./llamacpp.md)
- **Default model:** `inkling-2-mini`
- **Server:** VT Code targets `llama-server`, defaults to `http://localhost:8080/v1`, and auto-detects the current
  upstream `9931` default when no explicit endpoint is configured
- **Environment:** `LLAMACPP_BASE_URL` overrides the endpoint; `LLAMACPP_API_KEY` enables authenticated servers;
  `LLAMACPP_MODEL_PATH` enables VT Code-managed startup
- **Managed startup:** VT Code can launch `llama-server -m /path/to/model.gguf --port ...` when the endpoint is
  localhost and a GGUF path is configured
- **Features:** Streaming, authenticated `/v1/models` discovery, multi-model router support, reasoning-content parsing,
  and OpenAI-compatible request handling

## Evolink Multi-Model Gateway

- **Provider key:** `evolink`
- **Official docs:** [Evolink Docs](https://docs.evolink.ai/llms.txt)
- **Base URL:** `https://direct.evolink.ai/v1`
- **Auth:** `EVOLINK_API_KEY` environment variable
- **Setup:** Set `EVOLINK_API_KEY` from [Evolink dashboard](https://evolink.ai/dashboard/keys), then configure
  `provider = "evolink"` in `vtcode.toml`
- **Models:**
  - `evolink/gpt-5.6` (default)
  - `evolink/gpt-5.6-sol`
  - `evolink/gemini-3.7-flash`
  - `evolink/MiniMax-M3`
  - `evolink/claude-sonnet-5`
  - `evolink/claude-opus-5`
  - `evolink/claude-opus-5-5`
  - `evolink/claude-haiku-4-5-20251001`
- **Features:** OpenAI-compatible gateway exposing many upstream models behind one endpoint. Evolink serves models under
  bare upstream names (e.g. `gpt-5.2`) that collide with VT Code's first-class providers, so curated model IDs are
  namespaced as `evolink/<model>`. The provider strips the prefix before sending requests upstream.

## Anthropic API Compatibility Server

VT Code provides compatibility with the Anthropic Messages API to help connect existing applications to VT Code,
including tools like Claude Code.

- **Feature:** Anthropic API compatibility server
- **Command:** `vtcode anthropic-api --port 11434`
- **Endpoint:** `/v1/messages` (mirrors Anthropic Messages API)
- **Environment variables:**
  - `ANTHROPIC_AUTH_TOKEN=ollama` (required but ignored)
  - `ANTHROPIC_BASE_URL=http://localhost:11434`
  - `ANTHROPIC_API_KEY=ollama` (required but ignored)
- **Features:** Streaming, tool calling, vision support, multi-turn conversations

## Z.AI (ZAI)

- **Guide:** [Z.AI Integration](./zai.md) · [Quick Reference](./zai-quick-reference.md)
- **Provider key:** `zai`
- **Official docs:** [Z.AI Platform](https://z.ai/docs) · [GLM-5.3 Flash](https://docs.z.ai/guides/vlm/glm-5.3-flash) ·
  [GLM-5 docs](https://docs.z.ai/guides/llm/glm-5)
- **Auth:** `ZAI_API_KEY` environment variable
- **Base URL:** `https://api.z.ai/api`, override with `ZAI_BASE_URL`
- **Setup:** Set `ZAI_API_KEY` from Z.AI platform, then configure `provider = "zai"` in `vtcode.toml`
- **Models:**
  - `glm-5.3` — flagship coding model, 1M context, reasoning + tool calls
  - `glm-5.3-flash` — efficient multimodal model, 320B total / 18B active, hybrid sparse+linear attention, 1M context,
    native vision (text+image), reasoning + tool calls
  - `glm-5.3-flashx` — high-speed Flash variant (up to 200 tok/s), same Flash multimodal stack, 1M context, native
    vision, reasoning + tool calls
  - `glm-5.2` — flagship model for long-horizon tasks, 1M context, reasoning + tool calls
- **Default:** `glm-5.3`
- **Features:** Streaming, tool calling, reasoning effort support, native vision (Flash), context caching, structured
  output, tool streaming

## Moonshot (Kimi)

- **Provider key:** `moonshot`
- **Official docs:** [Moonshot Platform](https://platform.moonshot.ai/docs)
- **Auth:** `MOONSHOT_API_KEY` environment variable
- **Setup:** Set `MOONSHOT_API_KEY` from Moonshot platform, then configure `provider = "moonshot"` in `vtcode.toml`
- **Models:**
  - `kimi-k3.1-pro` — 3T-class open-weight flagship post-trained from K3, 1M context
  - `kimi-k3` — 2.8T parameter flagship with Delta Attention, native vision, 1M context
  - `kimi-k2.7-code` — most capable coding model with long-horizon coding breakthrough, 256K context
  - `kimi-k2.5` — enhanced reasoning model
- **Default:** `kimi-k3`
- **Features:** Streaming, tool calling, reasoning support, multimodal input (text, image, video)

## StepFun

- **Provider key:** `stepfun`
- **Official docs:** [StepFun Platform](https://platform.stepfun.ai/docs)
- **Auth:** `STEPFUN_API_KEY` environment variable (legacy `STEP_API_KEY` still accepted)
- **Base URL:** `https://api.stepfun.ai/v1`, override with `STEPFUN_BASE_URL`
- **Wire API:** native Responses API (`POST /responses`) — history replays as `input` items, the system prompt travels
  as `instructions`, reasoning uses `reasoning.effort`, and the output budget uses `max_output_tokens`
- **Setup:** Set `STEPFUN_API_KEY` from StepFun platform, then configure `provider = "stepfun"` in `vtcode.toml`
- **Models:**
  - `step-5` — flagship agent model with 1M context, native image/video input, and 64K max output
- **Default:** `step-5`
- **Features:** Streaming, tool calling, reasoning with `low`/`medium`/`high` effort, image input, structured output
  (`text.format`)

## MiniMax

- **Provider key:** `minimax`
- **Official docs:** [MiniMax Platform](https://platform.minimax.io/docs)
- **Auth:** `MINIMAX_API_KEY` environment variable
- **Setup:** Set `MINIMAX_API_KEY` from MiniMax platform, then configure `provider = "minimax"` in `vtcode.toml`
- **Models:**
  - `MiniMax-M4` — natively multimodal flagship with 1M context and tunable thinking depth (`low`–`max`, defaults to `max`)
  - `MiniMax-M3.1-Flash` — latest ultra-efficient multimodal model, 1M context, tunable thinking depth (`low`–`max`)
  - `MiniMax-M3` — frontier multimodal coding model, 1M context
  - `MiniMax-M2.7` — efficient model for general tasks
- **Default:** `MiniMax-M3`
- **Features:** Streaming, tool calling

## HuggingFace

- **Provider key:** `huggingface`
- **Official docs:** [HuggingFace Inference API](https://huggingface.co/docs/api-inference)
- **Auth:** `HF_TOKEN` environment variable
- **Base URL:** `https://router.huggingface.co/v1`, override with `HUGGINGFACE_BASE_URL`
- **Setup:** Set `HF_TOKEN` from HuggingFace settings, then configure `provider = "huggingface"` in `vtcode.toml`
- **Default model:** `openai/gpt-oss-120b`
- **Notable models:** `openai/gpt-oss-20b`, `deepseek-ai/DeepSeek-R1`,
  `deepseek-ai/DeepSeek-V4-Pro:together`, `deepseek-ai/DeepSeek-V4-Pro:novita`, `zai-org/GLM-5.1:zai-org`,
  `zai-org/GLM-5.2:novita`, `moonshotai/Kimi-K3:together`, `moonshotai/Kimi-K2.6:novita`, `MiniMaxAI/MiniMax-M3:novita`,
  `MiniMaxAI/MiniMax-M2.7:novita`, `meta-models/Muse-Spark-Open-816B-A42B:baseten`
- **Features:** Access to various models through HuggingFace's inference API, including models from OpenAI, DeepSeek,
  Z.AI, Moonshot, MiniMax, Meta (Muse Spark Open via Baseten), and other providers

## Poolside

- **Provider key:** `poolside`
- **Auth:** `POOLSIDE_API_KEY` environment variable
- **Base URL:** `https://api.poolsi.de/openai/v1`, override with `POOLSIDE_BASE_URL`
- **Default model:** `poolside/laguna-s-2.1`
- **Curated picker models:** `poolside/laguna-s-2.1`, `poolside/laguna-m.1`, `poolside/laguna-xs.2`
- **Setup:** Set `POOLSIDE_API_KEY` from Poolside platform, then configure `provider = "poolside"` in `vtcode.toml`

## Mistral

- **Provider key:** `mistral`
- **Authentication:** `MISTRAL_API_KEY` environment variable
- **Base URL:** `https://api.mistral.ai/v1`, override with `MISTRAL_BASE_URL`
- **Default model:** `mistral-large-2512`
- **Curated picker models:** `mistral-large-2512`, `mistral-large-4`, `mistral-medium-3-5`, `mistral-small-2603`, `mistral-medium-2508`,
  `codestral-2508`
- **Features:** Streaming, tool calls, structured output, and reasoning support

## Qwen

- **Provider key:** `qwen`
- **Authentication:** `QWEN_API_KEY` (alternate `DASHSCOPE_API_KEY`)
- **Base URL:** `https://dashscope.aliyuncs.com/compatible-mode/v1`, override with `QWEN_BASE_URL`
- **Default model:** `qwen3.6-plus`
- **Curated picker models:** `qwen3.6-plus`
- **Features:** Streaming, tool calls, and reasoning support

## OpenCode Zen

- **Provider key:** `opencode-zen`
- **Authentication:** `OPENCODE_ZEN_API_KEY` environment variable
- **Base URL:** `https://opencode.ai/zen/v1`, override with `OPENCODE_ZEN_BASE_URL`
- **Default model:** `gpt-5.6-sol`
- **Curated picker models:** `gpt-5.6-sol`
- **Setup:** Set `OPENCODE_ZEN_API_KEY` from the [OpenCode Zen console](https://opencode.ai/docs/zen/), then configure
  `provider = "opencode-zen"` in `vtcode.toml`
- **Features:** Curated pay-as-you-go gateway over flagship models

## OpenCode Go

- **Provider key:** `opencode-go`
- **Authentication:** `OPENCODE_GO_API_KEY` environment variable
- **Base URL:** `https://opencode.ai/zen/go/v1`, override with `OPENCODE_GO_BASE_URL`
- **Default model:** `opencode-go/glm-5.1`
- **Curated picker models:** `opencode-go/glm-5.1`, `opencode-go/glm-5.2`, `opencode-go/kimi-k2.7-code`,
  `opencode-go/kimi-k2.6`, `opencode-go/minimax-m3`, `opencode-go/minimax-m2.7`, `opencode-go/qwen3.7-max`,
  `opencode-go/qwen3.7-plus`, `opencode-go/qwen3.6-plus`, `opencode-go/deepseek-v4-pro`, `opencode-go/deepseek-v4-flash`
- **Setup:** Set `OPENCODE_GO_API_KEY` from the [OpenCode Go console](https://opencode.ai/docs/go/), then configure
  `provider = "opencode-go"` in `vtcode.toml`
- **Features:** Subscription-based access to flagship open models for agentic coding

> ℹ Additional provider-specific guides will be added as new integrations land in VT Code.
