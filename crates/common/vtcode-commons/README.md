# vtcode-commons

Shared path, error, text, and protocol helpers reused across VT Code crates.

Keeps thin downstream crates like `vtcode-core` decoupled from VT Code's internal configuration wiring while sharing
common contracts.

<!-- cargo-rdme start -->

Shared primitives and helper types reused across VT Code crates.

This crate provides the foundational building blocks that both the core agent library (`vtcode-core`) and the terminal
UI (`vtcode-ui`) depend on. Modules include ANSI processing, diff rendering, file traversal, color policy, error
classification, and shared protocol types.

Items live here (rather than `vtcode-ui`) when they are consumed by `vtcode-core` or the main binary -- keeping the
dependency direction clean.

See `docs/modules/vtcode_commons_reference.md` for ready-to-use adapters.

<!-- cargo-rdme end -->

## Modules

| Module                                             | Purpose                                                            |
| -------------------------------------------------- | ------------------------------------------------------------------ |
| `ansi`, `ansi_capabilities`, `ansi_codes`          | ANSI escape helpers and terminal capability detection              |
| `async_utils`                                      | Async convenience wrappers                                         |
| `colors`, `color_policy`, `color256_theme`         | Color utilities and theming                                        |
| `diff_paths`, `diff_theme`                         | Diff path and color helpers                                        |
| `errors`, `error_category`                         | Shared error messages and retry classification                     |
| `formatting`                                       | Text formatting helpers                                            |
| `fs`                                               | Filesystem utilities                                               |
| `http`                                             | HTTP client helpers                                                |
| `image`                                            | Image processing utilities                                         |
| `llm`                                              | Core LLM types (`LLMError`, `LLMResponse`, `Usage`) |
| `paths`                                            | Path resolution traits and helpers                                 |
| `sanitizer`                                        | Input sanitization                                                 |
| `serde_helpers`                                    | Custom serde (de)serializers                                       |
| `tokens`                                           | Token estimation and truncation                                    |
| `unicode`                                          | Unicode width monitoring                                           |
| `styling`, `preview`, `ui_protocol`                | Rendering and UI protocol types                                    |

## Public entrypoints

### Paths

- `WorkspacePaths` – workspace-aware path resolution
- `StaticWorkspacePaths` – reference implementation with fixed directories

### LLM types

- `Usage` – token usage tracking

### Error classification

- `ErrorCategory`, `BackoffStrategy`, `Retryability`

## Usage

```rust
use vtcode_commons::{StaticWorkspacePaths, WorkspacePaths};

let paths = StaticWorkspacePaths::new("/projects/demo", "/projects/demo/config");
assert_eq!(paths.workspace_root(), std::path::Path::new("/projects/demo"));
```

## Related docs

- [`docs/modules/vtcode_commons_reference.md`](../../../docs/modules/vtcode_commons_reference.md)

## API reference

<https://docs.rs/vtcode-commons>
