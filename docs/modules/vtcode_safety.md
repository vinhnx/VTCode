# vtcode-safety

Command safety detection and sandboxing for VT Code.

## Overview

Layer 1 crate that provides the safety subsystem for command execution. Detects dangerous commands and enforces
sandboxing constraints.

## Module Groups

| Area           | Modules           | Description                                         |
| -------------- | ----------------- | --------------------------------------------------- |
| Command Safety | `command_safety/` | Dangerous command detection, shell parsing          |
| Sandboxing     | `sandboxing/`     | Sandbox policy, permissions, execution environments |
| MCP Isolation  | `mcp_sandbox.rs`  | Narrower sandbox policy for one MCP server          |

## Command Safety

The `command_safety` module detects potentially dangerous commands before execution:

- Shell command parsing and analysis
- Dangerous pattern detection (rm -rf, sudo, etc.)
- Approval rules for inline code and mounted-target deletes

## Sandboxing

The `sandboxing` module provides execution environment constraints:

- Sandbox policy definitions
- Permission management
- Execution environment configuration

## Rules

- Re-export facades in vtcode-core (`command_safety/mod.rs`, `sandboxing/mod.rs`) must stay in sync
- The `BashParser` singleton (`once_cell::Lazy`) is safe across crates — read-after-init pattern

## Dependencies

- `vtcode-commons` — filesystem, paths, JSON parsing
- Tree-sitter — Bash AST analysis (pinned versions)

## See Also

- [Security Model](../security/security_model.md) — security architecture
- [Process Hardening](../development/process_hardening.md) — runtime hardening controls
- [Command Security Model](../development/command_security_model.md) — command security details
