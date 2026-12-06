# vtcode-mcp

Model Context Protocol (MCP) client, connection pooling, and tool discovery for VT Code.

## Overview

Layer 1 crate that provides MCP integration, enabling VT Code to connect to MCP servers for extended tool capabilities.
Includes connection pooling, tool discovery, and schema validation.

## Module Groups

| Area      | Modules                                                     | Description                               |
| --------- | ----------------------------------------------------------- | ----------------------------------------- |
| Client    | `client.rs`, `provider.rs`, `rmcp_client.rs`                | MCP client implementations                |
| Transport | `rmcp_transport.rs`, `connection_pool.rs`                   | Transport layer and connection management |
| Discovery | `tool_discovery.rs`                                         | Tool discovery                            |
| Types     | `types.rs`, `traits.rs`, `errors.rs`                        | Type definitions                          |
| Utils     | `utils.rs`                                                  | Utility functions                         |

## Key Components

### Client

The MCP client handles communication with MCP servers, including request/response handling and protocol negotiation.

### Connection Pool

`connection_pool.rs` starts configured providers in parallel with bounded concurrency and a per-provider connect
timeout. Providers that disconnect mid-session are not reconnected.

### Tool Discovery

Tool discovery automatically finds and catalogs available tools from MCP servers:

- `tool_discovery.rs` — discovers tools from connected servers

## Architecture Notes

- `cli.rs` stays in vtcode-core (depends on `crate::cli::input_hardening`)
- `rmcp_client` is `pub(crate)` — not part of the public API
- `convert_to_rmcp()` is `pub(crate)` — internal JSON bridge
- `rmcp-reqwest` is a renamed `reqwest` with rustls features — not the same as the workspace `reqwest`

## Configuration

MCP servers are configured through `vtcode.toml`:

```toml
[mcp]
servers = [
  { name = "example", url = "http://localhost:3000" }
]
```

Environment variables:

- `DEFAULT_ENV_VARS` is platform-conditional (`#[cfg(unix)]` / `#[cfg(windows)]`)

## Dependencies

- `vtcode-config` — MCP configuration
- `vtcode-commons` — shared utilities
- `vtcode-utility-tool-specs` — tool specifications

## See Also

- [MCP Integration Guide](../mcp/mcp_integration_guide.md) — setup and usage
- [Tool Specifications](../tools/tool_specs.md) — tool definitions
- [Security Model](../security/security_model.md) — MCP security considerations
