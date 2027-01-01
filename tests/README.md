# VT Code integration tests

Each file here is one test binary that drives the library crates or the built `vtcode` binary. Widget rendering is
tested next to the widgets in `crates/codegen/vtcode-ui`.

Run one file with `cargo nextest run -p vtcode -E 'binary(<file name without .rs>)'`.

## Tool-schema stability baselines

`tests/snapshots/tool_schemas/` holds committed JSON baselines checked by `ci_validate_no_schema_drift`. When a tool
schema change is intentional, bless them and review the diff:

```bash
VTCODE_BLESS_TOOL_SNAPSHOTS=1 cargo nextest run -p vtcode -E 'test(ci_validate_no_schema_drift)'
```

The same command without `VTCODE_BLESS_TOOL_SNAPSHOTS` verifies current output against the committed baselines.
