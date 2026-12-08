# LM Studio Provider Guide

LM Studio exposes a native REST API and an OpenAI-compatible HTTP server. VT Code uses the OpenAI-compatible endpoint for
inference and the current native REST API for model discovery, so streaming, tool calling, structured output, and loaded
model state work without leaving your machine.

## Prerequisites

- LM Studio 0.4.0+ installed ([download](https://lmstudio.ai/download))
- Developer HTTP server enabled in the app or with `lms server start`
- A current local model downloaded in LM Studio

## Setup

1. Install LM Studio from [lmstudio.ai/download](https://lmstudio.ai/download).
2. Download a current model:

   ```bash
   lms get unsloth/Qwen4-35B-A3B-GGUF
   lms get unsloth/Qwen3.8-27B-GGUF
   lms get unsloth/gemma-4-E4B-it-GGUF
   ```

3. Start the Developer server:

   ```bash
   lms server start
   ```

   The default endpoint is `http://localhost:1234/v1`.
4. Verify model discovery:

   ```bash
   curl http://localhost:1234/api/v1/models
   curl http://localhost:1234/v1/models
   ```

VT Code prefers `GET /api/v1/models` because it reports model type, loaded instances, context length, vision/tool-use
capability, and reasoning options. Older LM Studio versions fall back to `GET /v1/models`.

## Configuration

### Environment variables

- `LMSTUDIO_BASE_URL` (optional): Override the API endpoint; defaults to `http://localhost:1234/v1`.
- `LMSTUDIO_API_KEY` (optional): API token for LM Studio 0.4.0+ authentication. Create tokens in Developer → Server
  Settings and send the same value to VT Code.

### TOML

```toml
[agent]
provider = "lmstudio"
default_model = "unsloth/Inkling-2-Mini-GGUF"

[tools]
default_policy = "prompt"

[tools.policies]
read_file = "allow"
write_file = "prompt"
run_pty_cmd = "prompt"
```

CLI equivalent:

```bash
vtcode --provider lmstudio --model unsloth/Qwen4-35B-A3B-GGUF
```

## Current curated models

Inkling 2 Mini is the default LM Studio model.

| Model | LM Studio identifier | Context |
| --- | --- | --- |
| Qwen4 35B A3B | `unsloth/Qwen4-35B-A3B-GGUF` | 1M |
| Qwen3.8 27B | `unsloth/Qwen3.8-27B-GGUF` | 256K |
| Gemma 4 E4B | `unsloth/gemma-4-E4B-it-GGUF` | 128K |
| Gemma 4 26B A4B | `unsloth/gemma-4-26B-A4B-it-GGUF` | 256K |
| GPT-OSS 20B | `unsloth/gpt-oss-20b-GGUF` | 128K |
| Inkling 2 Mini | `unsloth/Inkling-2-Mini-GGUF` | 1M |

Legacy Llama 3.1, Qwen2.5, Gemma 3, and Phi entries were removed from the curated catalog. Any model exposed by your
LM Studio server can still be selected by its exact identifier.

## API surfaces

### Inference

VT Code sends OpenAI-compatible requests to:

- `POST /v1/chat/completions` — streaming chat, tools, structured output, and `reasoning_content` parsing
- `GET /v1/models` — compatibility fallback for model discovery

### Native REST API

Used for richer discovery and lifecycle operations:

- `GET /api/v1/models` — downloaded models, loaded instances, context and capabilities
- `POST /api/v1/models/load` — load a model, optionally with `context_length`
- `POST /api/v1/models/unload` — unload a loaded instance by `instance_id`
- `POST /api/v1/chat` — native chat with reasoning and performance statistics

The obsolete `/api/v0/*` surface and `LMSTUDIO_USE_NATIVE_API` switch are no longer used.

## Tool calling and reasoning

VT Code forwards tool definitions and JSON Schema expectations through the OpenAI-compatible surface. Reasoning output is
read from `reasoning_content` when the model provides it. Available reasoning controls depend on the loaded model; the
native model list reports each model's allowed options.

## Troubleshooting

1. **Connection refused:** Ensure `lms server start` is running and `LMSTUDIO_BASE_URL` points to the correct host/port.
2. **Model not found:** Confirm the model appears in `GET /api/v1/models` or `GET /v1/models`, then load it in LM Studio.
3. **401 Unauthorized:** Set `LMSTUDIO_API_KEY` to a valid token created in LM Studio's Developer settings.
4. **Slow responses:** Use a smaller current model such as Gemma 4 E4B, or reduce the loaded context length.
5. **Tool payload errors:** Check the LM Studio server log and confirm the loaded model supports tool calling.
6. **Model download fails:** Use `lms get <repository-id>` and verify the identifier in LM Studio's catalog.

## References

- <https://lmstudio.ai/docs/developer>
- <https://lmstudio.ai/docs/developer/openai-compat>
- <https://lmstudio.ai/docs/developer/rest/list>
- <https://lmstudio.ai/docs/developer/core/authentication>
- <https://lmstudio.ai/models?channel=local>
