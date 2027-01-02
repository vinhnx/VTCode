# Adding Models

A built-in model needs its metadata and one row. Paths are relative to `crates/codegen/vtcode-config/`.

## Any provider except OpenRouter

1. **Id:** add the constant to `src/constants/models/<provider>.rs`, and list it in `SUPPORTED_MODELS`.
2. **Metadata:** add the model under its provider in `docs/models.json`: context window, modalities, reasoning
   efforts, tool calling, cost, and `lightweight_model` when a cheaper sibling exists. `build.rs` compiles this file.
3. **Row:** add one row to `src/models/model_id/table.rs`. It defines the `ModelId` variant, its id, and every other
   fact:

   ```text
   GPT56Luna: OpenAI models::openai::GPT_5_6_LUNA, "5.6" [efficient],
       "GPT-5.6 Luna",
       "GPT-5.6 model optimized for cost-sensitive workloads";
   ```

   - Put other accepted spellings after the id: `, also ["old-name"]`.
   - The flags are `efficient` and `top_tier`. Leave the brackets empty when neither applies.
   - Keep the generation number first (`"5.6"`, `"v2.6"`): the pickers sort by it, newest first.
   - When two rows share an id, it parses to the first one.

## OpenRouter

1. Add the model under `openrouter` in `docs/models.json`, with a `vtcode` object that names its variant, constant,
   display name, description, generation, and flags. Copy a neighbouring entry. `build.rs` writes the row and the
   constant.
2. Add the variant name to the `openrouter` list at the top of the `catalog!` call in `src/models/model_id/table.rs`.
3. Copy the whole `openrouter` section to `build_data/openrouter_models.json`, which builds from a published crate
   use. A test fails when the two differ.

## Mirror native models

A model from a native provider also belongs on Merge Gateway and OpenRouter. First check that the route exists; never
invent one. Route ids are namespaced (`vendor/model`) and differ from the native id. List Merge Gateway routes in
`docs/providers/merge-gateway.md` too.

## When more is needed

| Change | File |
| --- | --- |
| New provider default | `DEFAULT_MODEL` in `src/constants/models/<provider>.rs` |
| Special request handling | `crates/codegen/vtcode-llm/src/providers/<provider>.rs` |
| New id prefix for provider guessing | `heuristic_provider_from_model` in `crates/codegen/vtcode-llm/src/model_resolver.rs` |
| New provider | the `adding-llm-providers` skill |

## Check

```bash
cargo nextest run -p vtcode-config -p vtcode-llm
```
