# Local Models: Ollama, LM Studio & llama.cpp

VT Code can run models entirely on your machine through three local inference backends. This guide explains when local
makes sense, how it compares to remote APIs, what hardware you need, and how to get reliable results.

> **Status: experimental.** Local inference is less reliable than remote APIs. Tool use, reasoning, and streaming
> fidelity depend on the model and the backend you choose. Remote providers (OpenAI, Anthropic, Gemini, etc.) are
> recommended for production work; use local models for privacy, offline use, or cost-free experimentation.

## Local vs Remote

| Dimension                | Local (Ollama / LM Studio / llama.cpp) | Remote API                        |
| ------------------------ | -------------------------------------- | --------------------------------- |
| **Privacy**              | Data never leaves your machine         | Sent to a third-party API         |
| **Cost**                 | Free after hardware                    | Per-token billing                 |
| **Latency**              | Limited by your CPU/GPU                | Typically faster, datacenter GPUs |
| **Model quality**        | Smaller open-weight models             | Frontier models (GPT-5.x, etc.)   |
| **Tool use / reasoning** | Works, but less consistent             | Most reliable                     |
| **Setup**                | You manage server + model              | Zero setup                        |
| **Reliability**          | Server/load state must be correct      | Generally "just works"            |

**Recommendation:** use remote APIs as the default. Switch to a local model when you need offline access, maximum
privacy, or want to avoid API costs for lightweight tasks.

## Current local model catalog

VT Code's curated local catalog tracks current model families rather than legacy releases. Inkling 2 Mini is the default
local model on all three backends; Inkling 2 Small is the default Ollama Cloud model:

| Model           | Ollama                   | LM Studio                         | llama.cpp         | Context | Notes                                          |
| --------------- | ------------------------ | --------------------------------- | ----------------- | ------- | ---------------------------------------------- |
| Qwen4 35B A3B   | `qwen4:35b-a3b`          | `unsloth/Qwen4-35B-A3B-GGUF`      | `qwen4-35b-a3b`   | 1M      | Newest efficient Qwen; vision, tools, thinking |
| Qwen3.8 27B     | `qwen3.8:27b`            | `unsloth/Qwen3.8-27B-GGUF`        | `qwen3.8-27b`     | 256K    | Dense coding and agent model                   |
| Gemma 4 E4B     | `gemma4:e4b`             | `unsloth/gemma-4-E4B-it-GGUF`     | `gemma-4-e4b`     | 128K    | Compact multimodal model                       |
| Gemma 4 26B A4B | `gemma4:26b`             | `unsloth/gemma-4-26B-A4B-it-GGUF` | `gemma-4-26b-a4b` | 256K    | Workstation MoE                                |
| GPT-OSS 20B     | `gpt-oss:20b`            | `unsloth/gpt-oss-20b-GGUF`        | `gpt-oss-20b`     | 128K    | Open-weight reasoning and tool use             |
| Inkling 2 Mini  | `inkling-2-mini:26b-a5b` | `unsloth/Inkling-2-Mini-GGUF`     | `inkling-2-mini`  | 1M      | Compact coding and computer-use model          |

Legacy local entries such as Llama 3.1, Qwen2.5, Gemma 3, Phi 3.1, and Laguna XS.2 are no longer part of the curated
catalog. You can still enter any model ID exposed by your server.

## Hardware & model sizing

Local performance is dominated by memory bandwidth and VRAM. Rough guidance:

| Tier        | VRAM / RAM | Example models                                 | Use case                                |
| ----------- | ---------- | ---------------------------------------------- | --------------------------------------- |
| Tiny        | 8–16 GB    | Gemma 4 E4B                                    | Quick edits and lightweight assistance  |
| Mid         | 16–32 GB   | Qwen3.8 27B, GPT-OSS 20B                       | General coding assistance               |
| Workstation | 32–64 GB   | Qwen4 35B A3B, Gemma 4 26B A4B, Inkling 2 Mini | Long-horizon coding and agent workflows |

Quantized GGUF models run with far less VRAM than full-precision weights. Prefer Q4/Q5 quantizations for the best
speed/quality trade-off.

## Getting reliable results

Local generation fails most often because the server is stopped, the model is not loaded, or the context window is too
small. VT Code checks readiness before generating and returns an actionable recovery command.

0. **Check and choose a setup surface.** Run `/local guide` to probe the backends and see what
   is missing. It asks whether to continue with `/local` in the CLI or in VT Code Desktop →
   Settings → Local Models; both show the same install, model, and environment guidance.
1. **Start the server.** Use `/local status` to check, or `/local start <provider>`.
   - Ollama: `ollama serve`
   - LM Studio: `lms server start`
   - llama.cpp: `llama-server -m /path/to/model.gguf` (current default port `9931`; VT Code also checks legacy `8080`)
2. **Load the model.**
   - Ollama: `ollama pull <model>`; models auto-load on request.
   - LM Studio: load the model in the app or with `lms load <model>`.
   - llama.cpp: the model passed to `llama-server` is loaded directly; router mode can expose multiple models.
3. **Set enough context.** Ollama defaults to 4096 tokens on smaller systems. For coding agents, set a larger value:

   ```bash
   export OLLAMA_NUM_CTX=65536
   export OLLAMA_KEEP_ALIVE=10m
   ```

   `OLLAMA_KEEP_ALIVE` accepts durations such as `10m`, seconds such as `3600`, `-1` to keep the model resident, or `0`
   to unload it after the response.
4. **Configure authentication when enabled.**
   - LM Studio 0.4.0+: set `LMSTUDIO_API_KEY` to a valid API token.
   - llama.cpp: start with `--api-key ...` and set `LLAMACPP_API_KEY` to the same value.
5. **Use `/local troubleshoot`** for guided diagnostics.

## Backend notes

- **Ollama** uses the native `/api/chat` API. VT Code discovers model thinking controls through `/api/show`, sends
  context and sampling options, and records cached prompt tokens. Parallel tool calls and some `tool_choice` modes are
  not supported; requests fall back gracefully.
- **LM Studio** uses OpenAI-compatible `/v1/chat/completions` for inference and prefers `/api/v1/models` for discovery,
  with `/v1/models` as a compatibility fallback. Only one model is active at a time in the standard server.
- **llama.cpp** uses OpenAI-compatible `/v1/chat/completions`. VT Code supports authenticated servers, multi-model
  router mode, and automatic detection of the current `9931` default while preserving `8080` compatibility. Tool and
  reasoning support depends on the loaded GGUF and its chat template; start the server with `--jinja` for tool calling.

## See also

- [Local Inference Servers (CLI & `/local` command)](../providers/local-servers.md)
- [Ollama Provider](../providers/ollama.md) · [LM Studio Provider](../providers/lmstudio.md) · [llama.cpp Provider](../providers/llamacpp.md)
