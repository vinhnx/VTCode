# Vendored: filesnap

Patched copy of [`filesnap` 0.5.1](https://github.com/extracurricular-ai/filesnap)
(Apache-2.0). Wired in via `[patch.crates-io]` at the workspace root.

## Why

`filesnap` 0.5.1 pins `gix = "0.87.1"` (caret range `<0.88`), which keeps
`gix` below the fix for GHSA-q54r-jf2p-rfr2 (Dependabot alert #14). Upstream
has not published a release with a newer `gix` yet.

## Patch

- Bump the `gix` dependency from `0.87.1` to `0.90.0`. `filesnap` only calls
  `gix::discover`, `repo.workdir()`, and `repo.index_or_empty()`, so no source
  changes were needed.

Drop this patch when upstream publishes a release requiring `gix >= 0.90.0`.
