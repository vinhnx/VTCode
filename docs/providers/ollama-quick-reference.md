# Ollama Provider Quick Reference

## Runtime surface

- Provider: `crates/codegen/vtcode-llm/src/providers/ollama/mod.rs`
- Request conversion: `ollama/payload.rs`
- Wire types: `ollama/wire.rs`
- Response and usage: `ollama/response.rs`
- Streaming: `ollama/stream.rs`
- Capability discovery: `ollama/capabilities.rs`
- Model listing and pull orchestration: `ollama/manage.rs`, `ollama/client.rs`, `ollama/pull.rs`

## Endpoints

| Purpose | Endpoint |
| --- | --- |
| Chat | `POST /api/chat` |
| Model list | `GET /api/tags` |
| Model capabilities | `POST /api/show` |
| Running models | `GET /api/ps` |
| Version | `GET /api/version` |
| Pull | `POST /api/pull` |

## Request controls

| Control | Source |
| --- | --- |
| `think` | `LLMRequest.reasoning_effort`, normalized with cached `/api/show` values |
| `options.num_ctx` | `OLLAMA_NUM_CTX` |
| `keep_alive` | `OLLAMA_KEEP_ALIVE` |
| `options.temperature` | `LLMRequest.temperature` |
| `options.num_predict` | `LLMRequest.max_tokens` |
| `options.top_p` | `LLMRequest.top_p` |
| `options.top_k` | `LLMRequest.top_k` |
| `options.stop` | `LLMRequest.stop_sequences` |
| `format` | `LLMRequest.output_format` |
| `tools` | `LLMRequest.tools` |

## Response fields

- `message.content` — final answer
- `message.thinking` — reasoning trace
- `message.tool_calls` — function calls
- `prompt_eval_count` — prompt tokens
- `prompt_eval_cached_count` — cached prompt tokens
- `eval_count` — completion tokens
- `done_reason` — finish reason

## Verification

```bash
cargo nextest run --locked -p vtcode-llm -E 'test(ollama)'
cargo nextest run --locked -p vtcode-llm -E 'test(local_readiness) | test(local_server)'
```

## References

- <https://docs.ollama.com/api/chat>
- <https://docs.ollama.com/api-reference/show-model-details>
- <https://docs.ollama.com/capabilities/thinking>
- <https://docs.ollama.com/context-length>
