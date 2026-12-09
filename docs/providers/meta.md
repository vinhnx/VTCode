# Meta AI Integration Guide

VT Code has a first-class Meta AI provider for Meta's Muse models. Prefer this provider when you want to call Meta
directly; use the [OpenRouter guide](./openrouter.md#meta-muse-models) when you specifically want OpenRouter billing,
routing, or fallback options.

## Prerequisites

Create a Meta AI API key using the [Meta AI developer documentation](https://dev.meta.ai/docs/llms.txt). Meta's
documentation uses `MODEL_API_KEY`; VT Code accepts that variable and also supports the provider-specific `META_API_KEY`
variable.

```bash
export MODEL_API_KEY="your-meta-api-key"
# Or: export META_API_KEY="your-meta-api-key"
```

## Quickstart

Use the official provider and its default Muse model:

```bash
vtcode --provider meta --model muse-spark-1.3 chat
```

The equivalent persistent configuration is:

```toml
[agent]
provider = "meta"
default_model = "muse-spark-1.3"
```

The endpoint defaults to `https://api.meta.ai/v1`. Set `META_BASE_URL` when a compatible gateway or test endpoint is
required.

## Curated models

| Model                        | Notes                                                                                                                                             |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `muse-wonder-full-1.0`       | Most advanced Muse Wonder Full model for critical workflows (Muse Code subscription)                                                              |
| `muse-wonder-1.0`            | Frontier Muse Wonder model for coding, long-running agents, and advanced computer use                                                             |
| `muse-spark-1.3`             | Default curated Standard-tier Muse Spark model                                                                                                    |
| `muse-spark-1.3-contributor` | Opt-in Contributor-tier variant; review Meta's data-use terms before use                                                                          |
| `muse-ember-1.1`             | Latest efficient execution model; improved agents, coding, and multimodal work over 1.0, about 30% cheaper per token with no long-context premium |
| `muse-ember-1.0`             | Efficient execution model for high-volume sub-agent tasks, tool calls, and routing                                                                |

For development and test runs, prefer `muse-spark-1.3-contributor`: it serves the same Muse Spark 1.3 model at
Contributor pricing (`$0.10` input / `$0.20` output per 1M tokens, versus `$1.25` / `$4.25` Standard) in exchange for
allowing Meta to train on the prompts and completions. Keep Standard `muse-spark-1.3` for real work with content you
cannot share.

Prefer `muse-ember-1.1` for new efficient/sub-agent work: Meta lists it at $0.07 input / $0.35 output per 1M tokens
($0.002 cached input) at any context length, 30% below Muse Ember 1.0, free on the Model API through December 15, 2026.

All six models are exposed through the `/model` picker and support streaming, function tools, structured output,
multimodal input, and reasoning effort controls through Meta's OpenAI-compatible Chat Completions API.

See the [Meta model catalog](https://developer.meta.com/ai/models), [Muse Wonder](https://developer.meta.com/ai/models/muse-wonder/)
([announcement](https://research.meta.ai/blog/muse-wonder)),
[Muse Ember](https://dev.meta.ai/docs/muse-ember)
([announcement](https://research.meta.ai/blog/muse-ember);
[Ember 1.1 announcement](https://research.meta.ai/blog/muse-ember-1-1)),
[Chat Completions protocol](https://dev.meta.ai/docs/protocols/chat-completions.md), and
[authentication guide](https://dev.meta.ai/docs/authentication.md) for provider-side details.

## Troubleshooting

| Symptom                 | Resolution                                                                                                                                                                  |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Missing credentials     | Set `META_API_KEY` or the documented `MODEL_API_KEY` variable.                                                                                                              |
| Model rejected          | Use one of `muse-wonder-1.0`, `muse-wonder-full-1.0`, `muse-spark-1.3`, `muse-spark-1.3-contributor`, `muse-ember-1.1`, or `muse-ember-1.0` for the official Meta provider. |
| Custom endpoint failure | Confirm the endpoint implements Meta's `/v1/chat/completions` protocol and set `META_BASE_URL`.                                                                             |
