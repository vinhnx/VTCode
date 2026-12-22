# Infer Integration Guide

[Infer](https://infer.flow7.org) is an OpenAI-compatible API to models from several labs. VT Code can use it through the
existing `[[custom_providers]]` support without a dedicated runtime provider.

See the [Infer documentation](https://infer.flow7.org/docs).

## Prerequisites

1. Create an API key on the [Infer keys page](https://infer.flow7.org/app#/keys).
2. Store the key in your environment:

   ```bash
   export INFER_API_KEY="your-infer-api-key"
   ```

## Configuration

Custom providers are trusted configuration, so they do not belong in a workspace `vtcode.toml`. Add the entry to the
canonical platform config directory's `vtcode.toml` (for example, `$XDG_CONFIG_HOME/vtcode/vtcode.toml` on Linux/BSD) or
pass a file with `--config path/to/file.toml`. See
[Configuration precedence](../config/configuration_precedence.md).

```toml
[agent]
provider = "infer"
default_model = "infer/claude-opus-5-5:low-cost"

[[custom_providers]]
name = "infer"
display_name = "Infer"
base_url = "https://infer.flow7.org/v1"
api_key_env = "INFER_API_KEY"
model = "infer/claude-opus-5-5:low-cost"
models = ["infer/claude-opus-5-5:low-cost", "infer/gpt-6.3-astra:low-cost"]
context_window = 250000
```

Then run VT Code normally:

```bash
vtcode ask "Summarize this repository"
```

`base_url` must include `/v1`. VT Code appends `/chat/completions` to that value.

## Model Selection

Infer model IDs are `infer/<model>:<route>`. The route suffix is `:low-cost`, `:balanced`, `:stable`, or `:official`, and
not every model has every route. [Models and prices](https://infer.flow7.org/models) lists what is available.

To use another model, copy an exact ID from the catalog:

```bash
curl https://infer.flow7.org/v1/models \
  -H "Authorization: Bearer $INFER_API_KEY"
```

The list also includes video generation models, which do not work for chat.

Update both `agent.default_model` and `custom_providers.model`, and add the ID to `models` to list it in `/model`. VT Code
does not import `/v1/models` for custom providers, so the picker shows only the IDs you list.

## Protocol Behavior

- VT Code sends the key as `Authorization: Bearer`.
- Infer IDs are unknown to VT Code's model catalog, so they use OpenAI Chat Completions.
- Streaming and function tools use VT Code's shared OpenAI-compatible paths.
- VT Code does not send `reasoning_effort` for these IDs unless a per-model profile pins it.
- Custom providers default to a 128K context window. `:low-cost` routes accept up to 1,000,000 input characters, so the
  example sets 250,000 tokens (about four characters per token). Lower it if your text averages more characters per
  token.
- `:low-cost` routes take text input only.

## Troubleshooting

| Symptom                          | Resolution                                                                                        |
| -------------------------------- | ------------------------------------------------------------------------------------------------- |
| `infer` is missing from `/model` | Confirm the `[[custom_providers]]` block is in your user config, not the workspace `vtcode.toml`. |
| API key not found                | Export `INFER_API_KEY`.                                                                           |
| Model not found                  | Copy the full ID, including the route suffix, from `GET /v1/models`.                              |
| HTTP 404                         | Confirm that `base_url` ends in `/v1`, without `/chat/completions`.                               |

## References

- [Infer documentation](https://infer.flow7.org/docs)
- [Infer models and prices](https://infer.flow7.org/models)
- [VT Code custom provider configuration](../config/models.md#custom_providers)
