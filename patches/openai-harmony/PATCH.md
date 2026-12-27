# Vendored: openai-harmony

Patched copy of [`openai-harmony` 0.0.8](https://github.com/openai/harmony)
(Apache-2.0). Wired in via `[patch.crates-io]` at the workspace root.

## Why

`openai-harmony` 0.0.8 depends on `image` with default features but never uses
it. Cargo merges features across the build, so the `vtcode` binary got every
`image` format (AVIF, EXR, TIFF, and others) and about 40 extra crates,
although the workspace asks for JPEG, PNG, GIF, and WebP only.

## Patch

- Remove the unused `image` dependency.
- Leave out the Python and WebAssembly bindings with their features and the
  `cdylib` crate type, and the upstream tests with their data files.
- No other source change.

`[patch]` does not reach `cargo install vtcode`, which still builds the
crates.io version. That build works the same and is only larger.

Drop this patch when upstream stops depending on `image` or turns off its
default features.
