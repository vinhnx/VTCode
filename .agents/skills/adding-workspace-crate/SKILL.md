---
name: adding-workspace-crate
description: Adds a new crate to the VT Code workspace with all required metadata, documentation, release script integration, and crates.io compatibility. Use when creating a new workspace crate, extracting code into a new crate, or splitting an existing crate.
---

# Adding a Workspace Crate

The contract is executable: `python3 scripts/check_new_crate.py --crate <name>`
(from `scripts/common.sh` governance gates, `--all` covers every crate).
Run it before and after scaffolding; its findings are the checklist.
`./scripts/check.sh` runs the full verification.

Judgement the checker cannot make:

- `keywords`/`categories` must be real, discoverable crates.io values;
  the checker only counts them.
- Publish order is derived from the dependency graph by
  `scripts/publish_order.py`: add the crate name to the `PUBLISH_CRATES`
  set in `scripts/publish_extracted_crates.sh`, never hand-place it.
- Internal crates set `publish = false` and omit packaging metadata;
  the checker exempts them.
- After scaffolding, regenerate the docs map:
  `python3 scripts/generate_docs_map.py` then
  `python3 scripts/sync_embedded_assets.py`.
- Verify packaging for real when the crate will publish:
  `cargo publish --dry-run -p <crate>` (needs network).
