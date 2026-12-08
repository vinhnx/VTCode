# Ollama Integration Documentation Index

- [Ollama Provider Guide](./ollama.md) — setup, current models, configuration, cloud usage, and troubleshooting
- [Ollama Quick Reference](./ollama-quick-reference.md) — runtime modules, endpoints, request controls, and verification
- [Local Models Guide](../guides/local-models.md) — comparison of Ollama, LM Studio, and llama.cpp
- [Local Inference Servers](./local-servers.md) — `/local` lifecycle and diagnostics

## Runtime modules

| Module | Responsibility |
| --- | --- |
| `ollama/mod.rs` | Provider construction, readiness, validation |
| `ollama/payload.rs` | Message, tool, reasoning, and sampling conversion |
| `ollama/wire.rs` | Native `/api/chat` request and response types |
| `ollama/response.rs` | Response, tool-call, finish-reason, and usage conversion |
| `ollama/stream.rs` | NDJSON streaming and transport fallback |
| `ollama/capabilities.rs` | Cached `/api/show` thinking-control discovery |
| `ollama/manage.rs` | `/api/tags` model listing and optional pull orchestration |
| `ollama/client.rs` | Server probing and pull streaming |
| `ollama/pull.rs` | Pull progress reporting |
| `ollama/parser.rs` | Pull event parsing |
| `ollama/url.rs` | Native and OpenAI-compatible URL normalization |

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
