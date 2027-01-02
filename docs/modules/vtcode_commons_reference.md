# Reference Implementations for `vtcode-commons`

`vtcode-commons` ships one ready-to-use adapter.

## Workspace Paths

`StaticWorkspacePaths` implements the
[`WorkspacePaths`](../../crates/common/vtcode-commons/src/paths/scopes.rs) trait for callers that already know their
workspace root and configuration directory, such as tests and embedders.

```rust
use std::path::{Path, PathBuf};

use vtcode_commons::{StaticWorkspacePaths, WorkspacePaths};

let paths = StaticWorkspacePaths::new("/projects/demo", "/projects/demo/config");

assert_eq!(paths.workspace_root(), Path::new("/projects/demo"));
assert_eq!(paths.config_dir(), PathBuf::from("/projects/demo/config"));
```

The trait also has optional `cache_dir` and `telemetry_dir` methods. They return `None` by default; implement
`WorkspacePaths` on your own type to supply them.
