# VT Code Platform Compatibility Matrix

Inspired by [caniuse.rs](https://caniuse.rs), this document tracks feature availability and platform support across the
VT Code ecosystem.

## Quick Reference

| Feature               | Linux | macOS   | Windows  | WASM    | Notes                                                                                                                                                                                    |
| --------------------- | ----- | ------- | -------- | ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Core CLI              | Yes   | Yes     | Yes      | No      | Full terminal agent support                                                                                                                                                              |
| TUI Interface         | Yes   | Yes     | Yes      | No      | Requires crossterm                                                                                                                                                                       |
| Desktop Workspace     | No    | Partial | No       | No      | Local GPUI app for macOS 15+ (Apple Silicon or Intel); ad hoc signed only, no Developer ID trust or notarization; [requirements](./development/desktop-workspace.md#system-requirements) |
| Keyring Auth          | Yes   | Yes     | Yes      | No      | OS-specific backends                                                                                                                                                                     |
| MCP Protocol          | Yes   | Yes     | Yes      | No      | Model Context Protocol                                                                                                                                                                   |
| ACP Client            | Yes   | Yes     | Yes      | Partial | Agent Client Protocol                                                                                                                                                                    |
| WebMCP browser bridge | Yes   | Yes     | No       | No      | First-class authenticated bridge; filesystem access requires Unix directory-handle support and the browser client is a separate supported WebMCP page                                    |
| File Watching         | Yes   | Yes     | Yes      | No      | notify crate                                                                                                                                                                             |
| Desktop Notifications | Yes   | Yes     | Yes      | No      | Optional feature                                                                                                                                                                         |
| Bash Runner           | Yes   | Yes     | Improved | No      | Windows uses PowerShell with cross-platform process groups                                                                                                                               |
| PTY Sessions          | Yes   | Yes     | Partial  | No      | Limited on Windows                                                                                                                                                                       |

**Legend:** Yes = Fully Supported | Partial = Partial Support | No = Not Supported

---

## Minimum Supported Rust Version (MSRV)

### Current MSRV: Rust 1.100.1

All VT Code crates require Rust 1.100.1 or later under the workspace toolchain policy.
The pin is workspace-wide and guarded; see [Rust Toolchain and MSRV](./development/toolchain-updates.md) before changing
it.

### Crate Version Matrix

| Crate                       | Version  | MSRV    | Edition | Published | Notes                                                      |
| --------------------------- | -------- | ------- | ------- | --------- | ---------------------------------------------------------- |
| `vtcode`                    | 0.192.3  | 1.100.1 | 2024    | Yes       | Binary crate                                               |
| `vtcode-core`               | 0.192.3  | 1.100.1 | 2024    | Yes       | Main runtime                                               |
| `vtcode-config`             | 0.192.3  | 1.100.1 | 2024    | Yes       | Configuration                                              |
| `vtcode-diff`               | 0.192.3  | 1.100.1 | 2024    | Yes       | Bounded structured diffs and semantic terminal rows        |
| `vtcode-commons`            | 0.192.3  | 1.100.1 | 2024    | Yes       | Shared primitives                                          |
| `vtcode-indexer`            | 0.192.3  | 1.100.1 | 2024    | Yes       | File indexing + markdown storage                           |
| `vtcode-bash-runner`        | 0.192.3  | 1.100.1 | 2024    | Yes       | Shell execution                                            |
| `vtcode-exec-events`        | 0.192.3  | 1.100.1 | 2024    | Yes       | Event schemas                                              |
| `vtcode-computer-use`       | 0.192.3  | 1.100.1 | 2024    | Yes       | Computer-use types and turn-local driver lifecycle         |
| `vtcode-webmcp`             | 0.192.3  | 1.100.1 | 2024    | Yes       | Authenticated browser bridge and bounded workspace adapter |
| `vtcode-memory`             | 0.192.3  | 1.100.1 | 2024    | Yes       | Session memory and retention                               |
| `vtcode-eval`               | 0.192.3  | 1.100.1 | 2024    | Yes       | Agent evaluation framework                                 |
| `vtcode-acp`                | 0.192.3  | 1.100.1 | 2024    | Yes       | Agent Communication Protocol                               |
| `vtcode-auth`               | 0.192.3  | 1.100.1 | 2024    | Yes       | OAuth/PKCE                                                 |
| `vtcode-macros`             | 0.192.3  | 1.100.1 | 2024    | Yes       | Proc macros                                                |
| `vtcode-threads`            | 0.192.3  | 1.100.1 | 2024    | Yes       | Thread identifiers and lifecycle types                     |
| `vtcode-ui`                 | 0.192.3  | 1.100.1 | 2024    | Yes       | TUI framework                                              |
| `vtcode-tui-runtime`        | 0.192.3  | 1.100.1 | 2024    | Yes       | TUI/ANSI rendering stack extracted from vtcode-core        |
| `vtcode-desktop`            | 0.192.3  | 1.100.1 | 2024    | No        | macOS GPUI app (publish=false)                             |
| `vtcode-desktop-protocol`   | 0.192.3  | 1.100.1 | 2024    | Yes       | Desktop JSON-RPC contract (required by the vtcode binary)  |
| `vtcode-utility-tool-specs` | 0.192.3  | 1.100.1 | 2024    | Yes       | Tool schemas                                               |
| `vtcode-safety`             | 0.192.3  | 1.100.1 | 2024    | Yes       | Command safety and sandboxing                              |
| `vtcode-a2a`                | 0.192.3  | 1.100.1 | 2024    | Yes       | Agent2Agent (A2A) protocol client and server               |
| `vtcode-mcp`                | 0.192.3  | 1.100.1 | 2024    | Yes       | Model Context Protocol                                     |
| `vtcode-llm`                | 0.192.3  | 1.100.1 | 2024    | Yes       | LLM provider abstraction                                   |
| `vtcode-skills`             | 0.192.3  | 1.100.1 | 2024    | Yes       | Skill types, discovery, loading, and validation            |
| `vtcode-agent-plugins`      | 0.192.3  | 1.100.1 | 2024    | Yes       | Agent Plugins loader                                       |
| `xtask`                     | 0.192.3  | 1.100.1 | 2024    | No        | Internal build tasks (publish=false)                       |

---

## Platform-Specific Features

### Linux

| Feature                  | Status | Dependencies  | Notes                                    |
| ------------------------ | ------ | ------------- | ---------------------------------------- |
| Secret Service (Keyring) | Yes    | `libsecret`   | Requires `secret-service` DBus interface |
| Desktop Notifications    | Yes    | `libnotify`   | Via `notify-rust` crate                  |
| PTY Sessions             | Yes    | `libc`        | Full Unix PTY support                    |
| File Permissions         | Yes    | `libc`        | Unix permission model                    |
| Signal Handling          | Yes    | `signal-hook` | POSIX signals                            |

### macOS

| Feature               | Status  | Dependencies           | Notes                                                                                                                                 |
| --------------------- | ------- | ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| Keychain (Keyring)    | Yes     | Security Framework     | Native macOS keychain                                                                                                                 |
| Desktop Notifications | Yes     | `mac-notification-sys` | Native NSUserNotification; sent via the Finder bundle (`com.apple.finder`) to avoid the Apple Events automation permission prompt     |
| PTY Sessions          | Yes     | `libc`                 | Full Unix PTY support                                                                                                                 |
| File Permissions      | Yes     | `libc`                 | Unix permission model                                                                                                                 |
| Signal Handling       | Yes     | `signal-hook`          | POSIX signals                                                                                                                         |
| Touch ID Auth         | No      | -                      | Not yet implemented                                                                                                                   |
| Desktop Workspace     | Partial | GPUI Kit               | Local app build on macOS 15+; ad hoc signing, no notarization; [requirements](./development/desktop-workspace.md#system-requirements) |

### Windows

| Feature                      | Status  | Dependencies    | Notes                     |
| ---------------------------- | ------- | --------------- | ------------------------- |
| Credential Manager (Keyring) | Yes     | Windows API     | Via `keyring` crate       |
| Desktop Notifications        | Yes     | Windows Runtime | Via `windows` crate       |
| PTY Sessions                 | Partial | `conpty`        | Limited via ConPTY        |
| File Permissions             | Partial | `windows-sys`   | ACL-based, not Unix perms |
| Signal Handling              | Partial | `windows-sys`   | Limited Ctrl+C/Ctrl+Break |
| PowerShell Integration       | Yes     | -               | Default shell backend     |

### WebAssembly (WASM)

| Feature       | Status  | Notes                     |
| ------------- | ------- | ------------------------- |
| Core Logic    | Partial | Pure Rust logic may work  |
| TUI Interface | No      | Requires terminal backend |
| File System   | No      | No native FS access       |
| Network       | Partial | Via WASI or web APIs      |
| Keyring       | No      | No OS keyring access      |
| PTY/Bash      | No      | No process spawning       |

---

## LLM Provider Compatibility

| Provider          | Status | Feature Flag    | Notes                                                                                                                          |
| ----------------- | ------ | --------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| OpenAI            | Yes    | `openai`        | Full support                                                                                                                   |
| Anthropic         | Yes    | `anthropic-api` | Via HTTP API                                                                                                                   |
| Google (Gemini)   | Yes    | `google`        | Full support                                                                                                                   |
| Ollama            | Yes    | `ollama`        | Native local/cloud API; context, keep-alive, thinking controls, tools, structured output                                       |
| OpenRouter        | Yes    | `openrouter`    | Multi-provider gateway                                                                                                         |
| LM Studio         | Yes    | `lmstudio`      | Local inference; authenticated `/api/v1/models` discovery and OpenAI-compatible chat                                           |
| llama.cpp         | Yes    | `llamacpp`      | Local inference; authenticated probes, multi-model router mode, and 9931/8080 endpoint compatibility                           |
| DeepSeek          | Yes    | `deepseek`      | Full support                                                                                                                   |
| Meta AI           | Yes    | `meta`          | Official Muse models via Meta's OpenAI-compatible API                                                                          |
| Moonshot          | Yes    | `moonshot`      | Full support                                                                                                                   |
| Z.AI              | Yes    | `zai`           | GLM-5.3 support                                                                                                                |
| Xiaomi MiMo       | Yes    | `mimo`          | Full support                                                                                                                   |
| Evolink           | Yes    | `evolink`       | Full support                                                                                                                   |
| StepFun           | Yes    | `stepfun`       | Native Responses API (`/responses`); streaming, tools, reasoning effort, image input, structured output                        |
| MiniMax           | Yes    | `minimax`       | Full support                                                                                                                   |
| Poolside          | Yes    | `poolside`      | Full support                                                                                                                   |
| Qwen              | Yes    | `qwen`          | Alibaba Cloud                                                                                                                  |
| HuggingFace       | Yes    | `huggingface`   | Inference Providers                                                                                                            |
| xAI               | Yes    | `xai`           | Grok models                                                                                                                    |
| NVIDIA            | Yes    | `nvidia`        | NVIDIA NIM, OpenAI compatible                                                                                                  |
| Merge Gateway     | Yes    | `merge-gateway` | Native Merge Responses API and authenticated model catalog; explicit `/v1/openai` Chat compatibility                           |
| OpenCode Zen      | Yes    | `opencode-zen`  | Full support                                                                                                                   |
| OpenCode Go       | Yes    | `opencode-go`   | Full support                                                                                                                   |
| Mistral           | Yes    | `mistral`       | Full support                                                                                                                   |
| Vercel AI Gateway | Yes    | `vercel`        | Multi-model gateway; streaming, tools, structured output, and reasoning (all curated models except `alibaba/qwen3-coder-next`) |

---

## Feature Flags Matrix

| Feature                 | Default | Description                                              | Platform Notes                          |
| ----------------------- | ------- | -------------------------------------------------------- | --------------------------------------- |
| `tool-chat`             | Yes     | Compatibility feature flag (currently no-op)             | All platforms                           |
| `a2a-server`            | No      | Agent-to-Agent protocol HTTP server                      | All platforms                           |
| `anthropic-api`         | No      | Anthropic API integration and compatibility HTTP server  | All platforms                           |
| `desktop-notifications` | Yes     | OS desktop notifications                                 | Not on WASM                             |
| `schema`                | No      | JSON schema export (`vtcode-config`, `vtcode-core`)      | All platforms                           |
| `telemetry-tracing`     | No      | Tracing instrumentation (`vtcode-exec-events`)           | All platforms                           |

---

## Dependency Compatibility

### Critical Dependencies

| Dependency     | Version            | MSRV          | Platform Support                |
| -------------- | ------------------ | ------------- | ------------------------------- |
| `tokio`        | 1.54.1             | 1.85          | All platforms                   |
| `crossterm`    | 0.29.0             | 1.63          | All platforms (workspace fork)  |
| `ratatui`      | 0.30.2             | 1.88          | All platforms                   |
| `serde`        | 1.0.230            | 1.71          | All platforms                   |
| `reqwest`      | 0.12.28 / 0.13.4   | 1.64 / 1.85   | All platforms                   |
| `keyring-core` | 1.1.0              | 1.85          | Linux, macOS, Windows           |
| `notify`       | 9.0.0              | 1.91          | All platforms                   |

### Optional Dependencies

| Dependency    | Version | Feature                                  | Platform Support      |
| ------------- | ------- | ---------------------------------------- | --------------------- |
| `notify-rust` | 4.19.0  | `desktop-notifications`                  | Linux, macOS, Windows |
| `schemars`    | 1.2.3   | `schema` (0.9 also appears transitively) | All platforms         |
| `axum`        | 0.8.9   | Root `anthropic-api`; A2A transitively   | All platforms         |

---

## Known Limitations

### Cross-Platform Issues

1. **File Permissions**: Unix permission model doesn't map cleanly to Windows ACLs
2. **PTY Support**: Windows ConPTY has different behavior than Unix PTYs
3. **Signal Handling**: Windows has limited signal support (Ctrl+C, Ctrl+Break only)
4. **Keyring Fallback**: Auto-fallback from keyring to file storage when unavailable

### Platform-Specific Workarounds

| Platform | Issue                       | Workaround                        |
| -------- | --------------------------- | --------------------------------- |
| Linux    | Missing `libsecret`         | Falls back to file-based storage  |
| macOS    | Old macOS versions          | Limited to macOS 10.13+           |
| Windows  | PowerShell execution policy | May require `Set-ExecutionPolicy` |

---

## Checking Compatibility

### Check MSRV Compatibility

```bash
# Verify MSRV across all crates
cargo msrv verify

# Check for newer MSRV requirements
cargo msrv find
```

### Check Platform Support

```bash
# Check Linux build
cargo build --target x86_64-unknown-linux-gnu

# Check macOS build
cargo build --target aarch64-apple-darwin
cargo build --target x86_64-apple-darwin

# Check Windows build
cargo build --target x86_64-pc-windows-msvc
cargo build --target x86_64-pc-windows-gnu

# No wasm32 build of the vtcode binary is supported. The browser client is a
# separate Vite/TypeScript app under apps/webmcp; GPUI has no web build in
# this repo (the desktop app is macOS-only).
```

### Check Feature Compatibility

```bash
# Check with all features
cargo check --all-features

# Check with no default features
cargo check --no-default-features

# Check specific feature combinations
cargo check --features "desktop-notifications,anthropic-api"
```

---

## Contributing

When adding new features, please:

1. **Update this matrix**: Document platform support in the appropriate section
2. **Add feature flags**: Use conditional compilation for platform-specific code
3. **Test cross-platform**: Verify builds on at least 2 platforms
4. **Document limitations**: Note any platform-specific caveats

### Template for New Features

```markdown
| New Feature | Linux | macOS | Windows | WASM | Notes |
|-------------|-------|-------|---------|------|-------|
| Feature Name | Yes/Partial/No | Yes/Partial/No | Yes/Partial/No | Yes/Partial/No | Implementation notes |
```

---

## Related Resources

- [caniuse.rs](https://caniuse.rs) - Rust feature stability tracker
- [rust-lang.github.io/rust-clippy](https://rust-lang.github.io/rust-clippy) - Clippy lint documentation
- [arewewebyet.org](https://arewewebyet.org) - Rust web ecosystem compatibility
- [rust-lang.github.io/rfcs](https://rust-lang.github.io/rfcs) - Rust RFCs and feature tracking

---

_Last updated: 2026-12-20_ _VT Code Version: 0.192.3_
