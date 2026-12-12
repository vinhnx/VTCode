# Merge Gateway Quick Reference

| Setting           | Value                                                                                                                                                                                 |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Provider key      | `merge-gateway`                                                                                                                                                                       |
| API key           | `MERGE_GATEWAY_API_KEY`                                                                                                                                                               |
| Native endpoint   | `https://api-gateway.merge.dev/v1`                                                                                                                                                    |
| Endpoint override | `MERGE_GATEWAY_BASE_URL`                                                                                                                                                              |
| Default model     | `default_routing`                                                                                                                                                                     |
| Curated routes    | See the full list below; all are available in the model picker                                                                                                                        |
| Default transport | Merge Responses API (`POST /responses`)                                                                                                                                               |
| Legacy transport  | Explicit base URLs ending in `/v1/openai` use Chat Completions                                                                                                                        |
| Catalog           | Authenticated `GET /models`, paginated and cache-backed                                                                                                                               |
| Authentication    | **\*\***                                                                                                                                                                              |
| Tool calls        | Supported                                                                                                                                                                             |
| Streaming usage   | Supported via native Responses SSE                                                                                                                                                    |
| Reasoning effort  | Per-route reasoning_effort or thinking.budget_tokens; unknown routes omitted. See the provider guide.                                                                                 |

Native Merge requests currently omit text verbosity. Use explicit prompt output requirements; direct OpenAI settings
do not imply gateway support. See [evaluation guidance](../development/prompt-model-evaluation.md).

Curated routes:

```text
openai/gpt-5.5
anthropic/claude-opus-5
anthropic/claude-opus-5-5
anthropic/claude-sonnet-5
anthropic/claude-sonnet-5-5
google/gemini-3.6-flash
google/gemini-3.7-flash
google/gemini-4-argon
google/gemini-4-carbon
google/gemini-4-neon
google/gemini-4-hydrogen
deepseek/deepseek-v4.1-flash-1017
xai/grok-4.6
qwen/qwen3.8-max
minimax/minimax-h3
minimax/minimax-m3.1-flash
moonshot/kimi-k3
moonshot/kimi-k3.1-pro
thinkingmachines/inkling
zai/glm-5.3-flash
zai/glm-5.3-flashx
openai/gpt-5.6-luna
openai/gpt-5.6-sol
openai/gpt-5.6-terra
openai/gpt-6.3-astra
openai/gpt-6.2-astra
openai/gpt-6.2-sol
openai/gpt-6-astra
openai/gpt-6-sol
openai/gpt-6.1-sol
openai/gpt-6.1-terra
openai/gpt-6-luna
xiaomimimo/mimo-v2.6-pro
xiaomimimo/mimo-v2.6-flash
```

## Minimal setup

```bash
export MERGE_GATEWAY_API_KEY="your-merge-api-key"
vtcode --provider merge-gateway --model default_routing
```

For arbitrary valid Merge routes:

```bash
vtcode --provider merge-gateway --model deepseek/deepseek-v4.1-flash-1017
```

Create keys in the [Merge dashboard](https://dashboard.merge.dev/). See the
[full Merge Gateway guide](./merge-gateway.md) for configuration, limitations, and troubleshooting.
