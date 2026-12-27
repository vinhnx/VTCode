# llama.cpp Provider Guide

VT Code includes a built-in `llamacpp` provider for local inference through [`llama-server`](https://github.com/ggml-org/llama.cpp/tree/master/tools/server).

## What VT Code manages

- OpenAI-compatible transport to `http://localhost:8080/v1` by default, with automatic fallback to the current upstream
  `http://localhost:9931/v1` default when no explicit base URL is configured
- Optional managed `llama-server` startup when a local GGUF path is configured
- Authenticated readiness polling through `/health` and `/v1/models`
- Dynamic model discovery, including multi-model router mode
- Inkling 2 Mini as the default local model
- A current starter catalog:
  - `qwen4-35b-a3b`
  - `qwen3.8-27b`
  - `gemma-4-e4b`
  - `gemma-4-26b-a4b`
  - `gpt-oss-20b`
  - `inkling-2-mini`

## Quick start

1. Install [llama.app](https://llama.app/) (see the [introduction](https://llama.app/docs/introduction)) or build
   `llama-server` from source.
2. Browse [llama.app/models](https://llama.app/models) or download a current GGUF model, for example
   [Qwen4 35B A3B](https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF) or
   [Gemma 4 E4B](https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF).
3. Start the server:

   ```bash
   llama-server -m /absolute/path/to/model.gguf
   ```

Current llama.cpp releases listen on `127.0.0.1:9931`. VT Code checks `9931` automatically while retaining `8080`
compatibility. To pin an endpoint:

```bash
export LLAMACPP_BASE_URL=http://localhost:9931/v1
```

## Managed startup

```bash
export VTCODE_PROVIDER=llamacpp
export LLAMACPP_MODEL_PATH=/absolute/path/to/model.gguf
```

If `llama-server` is on `PATH`, VT Code starts it on first request and waits for `/health` and `/v1/models` to become
ready. Set `LLAMACPP_BINARY_PATH` when the binary is not on `PATH`.

## Authentication

Start llama.cpp with a key when the endpoint is not strictly local:

```bash
llama-server -m /absolute/path/to/model.gguf --api-key my-secret
```

Configure the same value in VT Code:

```bash
export LLAMACPP_API_KEY=my-secret
```

The key is sent to `/health`, `/v1/models`, and inference requests. A rejected key produces an authentication-specific
recovery hint instead of a generic "server down" error.

## Multi-model router mode

Current `llama-server` can serve multiple models from a model directory or preset file:

```bash
llama-server --models-dir /absolute/path/to/models --models-preset /absolute/path/to/models.ini
```

VT Code returns every model reported by `/v1/models` and preserves an explicitly selected request model. Automatic
substitution to the discovered model happens only for empty/default requests when a single model is available.

## Configuration

### Environment variables

| Variable | Purpose | Default |
| --- | --- | --- |
| `LLAMACPP_BASE_URL` | OpenAI-compatible endpoint | `http://localhost:8080/v1`; `9931` auto-detected when unset |
| `LLAMACPP_API_KEY` | Optional server API key | unset |
| `LLAMACPP_MODEL_PATH` | Local GGUF path for managed startup | unset |
| `LLAMACPP_BINARY_PATH` | Override path to `llama-server` | PATH lookup |
| `LLAMACPP_EXTRA_ARGS` | Extra CLI flags appended to `llama-server` | unset |
| `LLAMACPP_STARTUP_TIMEOUT_SECONDS` | Startup/readiness timeout | `60` |

### TOML

```toml
[agent]
provider = "llamacpp"
default_model = "inkling-2-mini"

[provider_overrides.llamacpp]
base_url = "http://localhost:9931/v1"
```

If the model points at a local `.gguf` path, VT Code also treats it as a managed-start hint.

## Reasoning, tools, and structured output

- `reasoning_content` is parsed from OpenAI-compatible responses and streams.
- `reasoning_effort` is forwarded for curated reasoning models.
- Server flags such as `--reasoning-format deepseek`, `--reasoning-effort high`, and
  `--chat-template-kwargs '{"enable_thinking":false}'` can be passed through `LLAMACPP_EXTRA_ARGS`.
- Tool calling requires a compatible GGUF chat template; start the server with `--jinja`.
- Structured output uses llama.cpp's JSON schema-constrained response formats.

## Notes

- Managed startup is intentionally limited to localhost endpoints.
- The current llama.cpp architecture registry includes Qwen4/Qwen3.8, Gemma 4, GPT-OSS, and Inkling 2 families.
- Model quality and tool reliability still depend on the GGUF quantization and template.
