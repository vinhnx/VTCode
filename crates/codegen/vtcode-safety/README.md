# vtcode-safety

Command safety detection and sandboxing for VT Code. Extracted from `vtcode-core` to isolate the
safety subsystem into an independently testable crate.

<!-- cargo-rdme start -->

Command safety detection and sandboxing for VT Code.

This crate provides the safety subsystem extracted from `vtcode-core`:

- **command_safety**: Granular command safety evaluation based on subcommands and options
- **sandboxing**: Sandbox policies and execution environment transformations

<!-- cargo-rdme end -->

## Modules

| Module           | Purpose                                                       |
| ---------------- | ------------------------------------------------------------- |
| `command_safety` | Dangerous command detection, shell parsing, safety evaluation |
| `mcp_sandbox`    | Narrower sandbox policy for one MCP server                    |
| `sandboxing`     | Sandbox policy, permissions, execution environments           |

## Public entrypoints

### command_safety

- `command_might_be_dangerous()` – check if a command is potentially harmful
- `command_requires_approval()` – check if a command runs inline code
- `validate_command_safety()` – validate a command string before it starts

### sandboxing

- `SandboxManager` – sandbox lifecycle management
- `SandboxPolicy` – sandbox configuration
- `SandboxPermissions` – permission set for sandboxed execution
- `SandboxType` – sandbox technology selection

## Features

This crate has no feature flags. All functionality is always available.

## Usage

```rust
use vtcode_safety::command_safety::command_might_be_dangerous;

assert!(command_might_be_dangerous("rm -rf /"));
assert!(!command_might_be_dangerous("ls -la"));
```

## API reference

<https://docs.rs/vtcode-safety>
