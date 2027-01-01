# vtcode-acp

`vtcode-acp` is the canonical ACP crate for VT Code.

Canonical surface is the SACP stdio agent in `src/zed/` (`StandardAcpAdapter`,
`ZedAcpAdapter`, `ZedAgent` on upstream `agent-client-protocol`).

The `capabilities`, `session`, and `jsonrpc` modules hold legacy wire types with date
versions like `2025-01-01`. They are not the ACP stdio transport and must not be extended
for new protocol work. See `AGENTS.md` for the module map.

<!-- cargo-rdme start -->

ACP (Agent Communication Protocol) support for VT Code.

This crate exposes both the ACP client library and the VT Code Zed bridge. Downstream crates should treat this as the
canonical ACP entrypoint.

<!-- cargo-rdme end -->

## Public entrypoints

- `StandardAcpAdapter` and `ZedAcpAdapter` for launching VT Code over ACP stdio (canonical)

## API reference

See [docs.rs/vtcode-acp](https://docs.rs/vtcode-acp).

## Related docs

- [ACP integration guide](../../../docs/acp/acp_integration.md)
- [Zed ACP guide](../../../docs/guides/zed-acp.md)
