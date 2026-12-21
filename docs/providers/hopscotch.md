# Hopscotch Integration Guide

[Hopscotch](https://hopscotchlabs.ai) is an OpenAI-compatible LLM router. VT Code can use it through the existing
`[[custom_providers]]` support without a dedicated runtime provider.

See the [Hopscotch documentation](https://docs.hopscotchlabs.ai) and its
[coding harness notes](https://docs.hopscotchlabs.ai/integrations/coding-harnesses).

## Prerequisites

1. Create an API key in the Hopscotch dashboard.
2. Store the key in your environment:

   ```bash
   export HOPSCOTCH_API_KEY="your-hopscotch-api-key"
   ```

## Configuration

Custom providers are trusted configuration, so they do not belong in a workspace `vtcode.toml`: on startup VT Code
removes `custom_providers` from that file and loads without them. Add the entry to the canonical platform config
directory's `vtcode.toml` (for example, `$XDG_CONFIG_HOME/vtcode/vtcode.toml` on Linux/BSD) or pass a file with
`--config path/to/file.toml`. The legacy `$VTCODE_HOME/vtcode.toml` (default `~/.vtcode/vtcode.toml`) has lower
precedence: if the canonical file sets `agent.provider` or `custom_providers`, those values replace the legacy ones. See
[Configuration precedence](../config/configuration_precedence.md).

```toml
[agent]
provider = "hopscotch"
default_model = "google-aistudio/gemini-4-neon"

[[custom_providers]]
name = "hopscotch"
display_name = "Hopscotch"
base_url = "https://api.hopscotchlabs.ai/v1"
api_key_env = "HOPSCOTCH_API_KEY"
model = "google-aistudio/gemini-4-neon"
models = ["google-aistudio/gemini-4-neon"]
# context_window = 128000 # Optional; set to the pinned model's limit in tokens
```

Then run VT Code normally:

```bash
vtcode ask "Summarize this repository"
```

If the entry is in a separate file, pass it with `--config` (or set `VTCODE_CONFIG_PATH` to its path):

```bash
vtcode --config path/to/file.toml ask "Summarize this repository"
```

`base_url` must include `/v1`. VT Code appends `/chat/completions` to that value.

## Model Selection

Hopscotch model IDs name the serving provider as `provider/model`, for example `google-aistudio/gemini-4-neon` or
`anthropic/claude-sonnet-5-5`. A bare ID such as `gpt-4o` is rejected with HTTP 400 `model_id_not_pinned`.

To pin another model, copy an exact ID from the catalog:

```bash
curl https://api.hopscotchlabs.ai/v1/models \
  -H "Authorization: Bearer $HOPSCOTCH_API_KEY"
```

Update both `agent.default_model` and `custom_providers.model`, and add the ID to `models` to list it in `/model`. VT Code
does not import `/v1/models` for custom providers, so the picker shows only the IDs you list.

## Protocol Behavior

- VT Code sends the key as `Authorization: Bearer`.
- Hopscotch IDs are unknown to VT Code's model catalog, so they use OpenAI Chat Completions.
- Streaming and function tools use VT Code's shared OpenAI-compatible paths.
- VT Code does not send `reasoning_effort` for these IDs unless a per-model profile pins it. Pin it only for models
  that accept the value; `anthropic/*` IDs ignore it.
- The `x-hopscotch-served-by` response header names the model that answered.
- Hopscotch also serves embeddings at `/v1/embeddings` (for example `cohere/embed-english-v3.0`). This setup covers
  chat only; VT Code does not send embedding requests to custom providers.
- Custom providers default to a 128K context window. Set `context_window` in tokens to match your pinned model so context
  reporting, compaction, and preflight checks use the real limit.

## Troubleshooting

| Symptom                              | Resolution                                                                                        |
| ------------------------------------ | ------------------------------------------------------------------------------------------------- |
| `hopscotch` is missing from `/model` | Confirm the `[[custom_providers]]` block is in your user config, not the workspace `vtcode.toml`. |
| API key not found                    | Export `HOPSCOTCH_API_KEY`.                                                                       |
| HTTP 400 `model_id_not_pinned`       | Use a `provider/model` ID from `GET /v1/models`.                                                  |
| HTTP 404                             | Confirm that `base_url` ends in `/v1`, without `/chat/completions`.                               |

## References

- [Hopscotch documentation](https://docs.hopscotchlabs.ai)
- [Hopscotch models](https://docs.hopscotchlabs.ai/features/models)
- [VT Code custom provider configuration](../config/models.md#custom_providers)
