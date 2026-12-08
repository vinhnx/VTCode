# Ollama Provider Guide

Ollama serves models locally and can proxy larger releases through Ollama Cloud. VT Code uses the native `/api/chat`
API so it can control thinking, context length, keep-alive, sampling, tools, and structured output.

## Prerequisites

- Ollama installed and running ([download](https://ollama.com/download))
- Optional Ollama Cloud account and API key for remote models
- At least one current model pulled locally or available in your cloud workspace

## Setup

```bash
ollama serve
ollama pull qwen4:35b-a3b
ollama pull qwen3.8:27b
ollama pull gemma4:e4b
ollama list
```

## Configuration

### Environment variables

- `OLLAMA_BASE_URL` (optional): Endpoint override; defaults to `http://localhost:11434`. Set it to `https://ollama.com`
  for direct cloud access or to another Ollama-compatible server.
- `OLLAMA_API_KEY` (optional): Required for Ollama Cloud; not sent to loopback endpoints.
- `OLLAMA_NUM_CTX` (optional): Context size in tokens. Ollama defaults to 4096 on smaller systems; coding agents should
  usually use `65536` or more when memory allows.
- `OLLAMA_KEEP_ALIVE` (optional): Duration such as `10m`, seconds such as `3600`, `-1` to keep the model resident, or
  `0` to unload it after the response.

```bash
export OLLAMA_NUM_CTX=65536
export OLLAMA_KEEP_ALIVE=10m
```

### TOML

```toml
[agent]
provider = "ollama"
default_model = "inkling-2-mini:26b-a5b"

[tools]
default_policy = "prompt"

[tools.policies]
read_file = "allow"
write_file = "prompt"
run_pty_cmd = "prompt"
```

CLI:

```bash
vtcode --provider ollama --model qwen4:35b-a3b ask "Review this code"
```

## Current curated local models

Inkling 2 Mini is the default local model; Inkling 2 Small is the default Ollama Cloud model.

| Model | Ollama ID | Context |
| --- | --- | --- |
| Qwen4 35B A3B | `qwen4:35b-a3b` | 1M |
| Qwen3.8 27B | `qwen3.8:27b` | 256K |
| Gemma 4 E4B | `gemma4:e4b` | 128K |
| Gemma 4 26B A4B | `gemma4:26b` | 256K |
| GPT-OSS 20B | `gpt-oss:20b` | 128K |
| Inkling 2 Mini | `inkling-2-mini:26b-a5b` | 1M |

Legacy Llama, Qwen2.5, Gemma 3, Phi, and Laguna entries were removed from the curated catalog. Any model exposed by
your Ollama server can still be selected by its exact ID.

## Thinking and capability discovery

VT Code calls `/api/show` and caches each model's `thinking.values` and default. Requested reasoning efforts are mapped
to the exact values the model supports; boolean-only models receive `true`/`false`. If discovery fails, VT Code falls
back to its curated reasoning metadata.

Thinking output is read from `message.thinking` and streamed separately from `message.content`. Cached prompt tokens from
`prompt_eval_cached_count` are included in usage accounting.

## Tools and structured output

VT Code forwards tool definitions to `/api/chat`, parses streamed `tool_calls`, and sends tool results in follow-up
messages. JSON Schema output uses Ollama's `format` field. Parallel tool configuration and explicit `tool_choice`
overrides are not supported by the native API and are rejected or degraded gracefully.

## Ollama Cloud

```bash
export OLLAMA_API_KEY="sk-..."
export OLLAMA_BASE_URL="https://ollama.com"
vtcode --provider ollama --model inkling-2-small:cloud ask "Summarize this spec"
```

Cloud model IDs use the `:cloud` suffix and bypass local readiness checks.

## Troubleshooting

1. **Connection refused:** Run `ollama serve` and verify `OLLAMA_BASE_URL`.
2. **Model not found:** Run `ollama pull <model>` and confirm it appears in `ollama list`.
3. **401 Unauthorized:** Set `OLLAMA_API_KEY` when targeting Ollama Cloud.
4. **Context errors:** Increase `OLLAMA_NUM_CTX` if memory allows, or reduce prompt size.
5. **Slow first response:** The model may be loading; use `OLLAMA_KEEP_ALIVE` to keep it resident.
6. **Tool calls fail:** Confirm the model supports tools and that its Ollama template exposes function calling.

## References

- <https://docs.ollama.com/api/chat>
- <https://docs.ollama.com/api-reference/show-model-details>
- <https://docs.ollama.com/capabilities/thinking>
- <https://docs.ollama.com/context-length>
- <https://ollama.com/search?c=local>
