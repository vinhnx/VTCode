# Local Inference Servers

> **Experimental.** Local inference (Ollama, LM Studio, llama.cpp) is less reliable than remote APIs and depends on your
> hardware and the model you load. See [Local Models guide](../guides/local-models.md) for trade-offs, hardware sizing,
> and a "getting reliable results" checklist. VT Code now detects a stopped server or an unloaded model _before_
> generating and prints the exact recovery command (e.g. `ollama pull <model>` or `/local start <provider>`).

VT Code manages local LLM inference servers through the `/local` command. Control Ollama, LM Studio, and llama.cpp
directly from the TUI.

## Quick Start

```text
/local                          Open interactive server manager
/local status                   Check all local servers
/local guide                    Check config, explain setup, ask CLI or Desktop
/local start ollama             Start a specific server
/local troubleshoot             Diagnose issues
```

`/local guide` is the interactive entry point: it probes each backend, prints what is missing,
then asks whether to continue in the CLI (`/local`) or in **VT Code Desktop → Settings → Local
Models**. The Desktop choice opens the app directly on that tab via a
`vtcode://settings/local-models` link. Both surfaces render the same setup catalog, so install
commands, model downloads, endpoints, and environment variables cannot drift. The Desktop
settings section is a static guide; use `/local status` for live server state.

## Supported Providers

| Provider                  | Default Endpoint                                 | Binary         | Install                        |
| ------------------------- | ------------------------------------------------ | -------------- | ------------------------------ |
| **Ollama**                | `http://localhost:11434`                         | `ollama`       | `brew install ollama`          |
| **LM Studio**             | `http://localhost:1234/v1`                       | `lms`          | <https://lmstudio.ai/download> |
| **llama.cpp / llama.app** | `http://localhost:8080/v1` (auto-detects `9931`) | `llama-server` | <https://llama.app>            |

[llmman](https://github.com/llmmanorg/llmman) serves the Ollama API on port `17434` and works through the `ollama`
provider; see [Using llmman](#using-llmman) below.

---

## Running Ollama

### Install

```bash
# macOS
brew install ollama

# Linux
curl -fsSL https://ollama.com/install.sh | sh

# Windows
# Download from https://ollama.com/download
```

### Start the server

```bash
ollama serve
```

Or use VT Code: `/local start ollama`

### Pull a model

```bash
ollama pull gemma4:e4b
ollama pull qwen3.8:27b
ollama pull qwen4:35b-a3b
```

### Run a model interactively

```bash
ollama run gemma4:e4b
```

### List available models

```bash
ollama ls
```

### List running models

```bash
ollama ps
```

### Stop a running model

```bash
ollama stop gemma4:e4b
```

### Verify the server

```bash
curl http://localhost:11434/api/tags
```

### Logs

```bash
cat ~/.ollama/logs/server.log
```

### Environment variables

| Variable          | Description    | Default                  |
| ----------------- | -------------- | ------------------------ |
| `OLLAMA_BASE_URL` | Server URL     | `http://localhost:11434` |
| `OLLAMA_HOST`     | Listen address | `127.0.0.1:11434`        |

### VT Code integration

```text
/local ollama              Open Ollama actions in TUI
/local status ollama       Check if Ollama is running
/local start ollama        Start the Ollama server
/local configure ollama    Show environment config
/local troubleshoot ollama Diagnose connection issues
```

### Using llmman

[llmman](https://github.com/llmmanorg/llmman) is a local model runner that serves the Ollama API (alongside OpenAI- and
Anthropic-compatible ones) on port `17434`. Models are pulled as OCI artifacts or straight from Hugging Face
(`hf.co/org/model`) and served by upstream `llama.cpp`, `vllm`, or `mlx-lm`. Because the API is the same, VT Code's
`ollama` provider works unchanged; only the base URL differs.

```bash
# Install and start
curl -fsSL https://raw.githubusercontent.com/llmmanorg/llmman/main/install.sh | sh
llmman serve

# Pull a model
llmman pull gemma4
llmman pull hf.co/unsloth/Qwen3.5-0.8B-GGUF

# Point VT Code's ollama provider at llmman
export OLLAMA_BASE_URL=http://localhost:17434
vtcode --provider ollama --model gemma4
```

Override the listen address on the llmman side with `LLMMAN_HOST` (`[host][:port]`), then set `OLLAMA_BASE_URL` to
match.

llmman does not serve `/api/embed`; embeddings are only available via its OpenAI-compatible `/v1/embeddings` route.
`/local start ollama` manages the `ollama` binary, not `llmman`, so start `llmman serve` yourself.

---

## Running LM Studio

### Install

Download from <https://lmstudio.ai/download> (macOS, Windows, Linux).

The `lms` CLI ships with LM Studio. Verify:

```bash
lms --help
```

If `lms` is not on PATH, it may be at `~/.lmstudio/bin/lms`.

### Start the server

```bash
lms server start
```

Or use VT Code: `/local start lmstudio`

Custom port:

```bash
lms server start --port 3000
```

Bind to all interfaces (for network access):

```bash
lms server start --bind 0.0.0.0
```

### Stop the server

```bash
lms server stop
```

### Check server status

```bash
lms server status
lms server status --json --quiet
```

### Download models

```bash
lms get unsloth/gemma-4-E4B-it-GGUF
lms get unsloth/Qwen3.8-27B-GGUF
lms get unsloth/Qwen4-35B-A3B-GGUF
```

### List models on disk

```bash
lms ls
```

### List models in memory

```bash
lms ps
```

### Load a model

```bash
lms load
lms load openai/gpt-oss-20b --identifier="my-model"
```

### Unload a model

```bash
lms unload
lms unload --all
```

### Run LM Studio headless (as a service)

1. Open LM Studio app
2. Go to Settings (Cmd+,)
3. Enable "Run LLM server on machine login"
4. Exit the app -- it runs in the background

### Environment variables

| Variable            | Description | Default                    |
| ------------------- | ----------- | -------------------------- |
| `LMSTUDIO_BASE_URL` | Server URL  | `http://localhost:1234/v1` |

### VT Code integration

```text
/local lmstudio              Open LM Studio actions in TUI
/local status lmstudio       Check if server is running
/local start lmstudio        Start the server via lms CLI
/local configure lmstudio    Show environment config
/local troubleshoot lmstudio Diagnose connection issues
```

---

## Running llama.cpp

### Install

```bash
# macOS (Homebrew)
brew install llama.cpp

# Or download from https://llama.app

# Build from source
git clone https://github.com/ggml-org/llama.cpp
cd llama.cpp
cmake -B build
cmake --build build --config Release
```

The server binary is `llama-server`.

### Start the server

```bash
llama-server -m /path/to/model.gguf
```

Current llama.cpp releases listen on `127.0.0.1:9931` by default. VT Code checks that port automatically and retains
`8080` compatibility for older servers. Pass `--port 8080` or set `LLAMACPP_BASE_URL` when you need an explicit endpoint.

Or use VT Code (auto-start): set `LLAMACPP_MODEL_PATH` and VT Code manages everything.

### Verify the server

```bash
curl http://localhost:9931/health
```

### List loaded models

```bash
curl http://localhost:9931/v1/models
```

### Download a model

Download `.gguf` files from <https://huggingface.co> or <https://llama.app/models>:

- <https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF>
- <https://huggingface.co/unsloth/Qwen3.8-27B-GGUF>
- <https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF>
- <https://huggingface.co/unsloth/Inkling-2-Mini-GGUF>

### Auto-start with VT Code

Set `LLAMACPP_MODEL_PATH` to a `.gguf` file. VT Code will:

1. Detect the model path
2. Start `llama-server` automatically when needed
3. Wait for the server to be ready
4. Connect and serve requests

```bash
export LLAMACPP_MODEL_PATH=/path/to/model.gguf
```

### Extra arguments

Pass additional arguments to `llama-server`:

```bash
export LLAMACPP_EXTRA_ARGS="--ctx-size 4096 --n-gpu-layers 99"
```

### Environment variables

| Variable                           | Description               | Default                                          |
| ---------------------------------- | ------------------------- | ------------------------------------------------ |
| `LLAMACPP_BASE_URL`                | Server URL                | `http://localhost:8080/v1` (auto-detects `9931`) |
| `LLAMACPP_MODEL_PATH`              | Model file for auto-start | (none)                                           |
| `LLAMACPP_BINARY_PATH`             | Path to `llama-server`    | search `PATH`                                    |
| `LLAMACPP_EXTRA_ARGS`              | Extra server arguments    | (none)                                           |
| `LLAMACPP_STARTUP_TIMEOUT_SECONDS` | Startup timeout           | 60                                               |

### VT Code integration

```text
/local llamacpp              Open llama.cpp actions in TUI
/local status llamacpp       Check if server is running
/local start llamacpp        Start server (requires LLAMACPP_MODEL_PATH)
/local configure llamacpp    Show environment config
/local troubleshoot llamacpp Diagnose connection issues
```

---

## Command Reference

### Interactive Mode

```text
/local
```

Opens an inline modal showing all providers with status. Select a provider to see actions.

### Explicit Subcommands

```text
/local status                          Check all servers
/local status ollama                   Check Ollama only
/local start ollama                    Start Ollama
/local start lmstudio                  Start LM Studio
/local start llamacpp                  Start llama.cpp
/local stop ollama                     Stop Ollama
/local configure                       Show setup steps and env vars for all backends
/local configure llamacpp              Show llama.cpp setup and config
/local guide [provider]                Check config and choose CLI or Desktop setup
/local troubleshoot                    Diagnose all servers
/local troubleshoot ollama             Diagnose Ollama
```

### Provider Shortcuts

```text
/local ollama                          Open Ollama actions
/local lmstudio                        Open LM Studio actions
/local llamacpp                        Open llama.cpp actions
/local ollama status                   Check Ollama status
```

### Aliases

- `lm-studio`, `lm_studio` -> `lmstudio`
- `llama.cpp`, `llama-cpp`, `llama_cpp`, `llama.app`, `llama-app` -> `llamacpp`

[llama.app](https://llama.app/docs/introduction) serves the same llama.cpp HTTP API on
`http://127.0.0.1:9931/v1`; pick models from [llama.app/models](https://llama.app/models), and see
the [server guide](https://llama.app/docs/serve) for flags. Leave `LLAMACPP_BASE_URL` unset and VT
Code detects it automatically; set it explicitly when llama.app uses a different port.

---

## Troubleshooting

### Server not detected

1. Check if binary is installed: `/local configure <provider>`
2. Try starting: `/local start <provider>`
3. Run diagnostics: `/local troubleshoot <provider>`

### Ollama not responding

```bash
# Check if running
curl http://localhost:11434/api/tags

# Start manually
ollama serve

# Check logs
cat ~/.ollama/logs/server.log
```

### LM Studio not responding

```bash
# Check status
lms server status --json

# Start server
lms server start

# Open the app
open -a "LM Studio"
```

### llama.cpp not responding

```bash
# Check health
curl http://localhost:9931/health

# Check model path
echo $LLAMACPP_MODEL_PATH

# Check binary
which llama-server
```

## See Also

- [Local Models guide](../guides/local-models.md) — trade-offs, hardware, reliable-setup checklist
- [Ollama Provider Guide](ollama.md)
- [LM Studio Provider Guide](lmstudio.md)
- [llama.cpp Provider Guide](llamacpp.md)
