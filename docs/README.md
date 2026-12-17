# VT Code Documentation Hub

Welcome to the comprehensive documentation for **VT Code**, a Rust-based terminal coding agent with modular architecture
supporting multiple LLM providers and advanced code analysis capabilities.

The default model surface is deliberately small: six tools
(`apply_patch`, `exec_command`, `write_stdin`, `search_tools`, `record_decision`, `message_user`;
plus `code_search` in the advanced profile) backed by 33 builtin registrations across 9 packs.
Skills, MCP servers, subagents, planning, and web research load on demand through `search_tools`,
so the prompt stays lean while the registry stays complete. See the
[Tool Reference](./tools/tool_specs.md).

## Quick Installation

[![Crates.io](https://img.shields.io/crates/v/vtcode.svg)](https://crates.io/crates/vtcode)
[![Homebrew](https://img.shields.io/badge/dynamic/json?url=https://formulae.brew.sh/api/formula/vtcode.json&query=$.versions.stable&label=homebrew)](https://formulae.brew.sh/formula/vtcode)
[![GitHub release](https://img.shields.io/github/release/vinhnx/vtcode.svg)](https://github.com/vinhnx/vtcode/releases)

### Choose Your Installation Method

#### Cargo (Recommended)

```bash
cargo install vtcode
```

[API Documentation](https://docs.rs/vtcode) | [Crates.io](https://crates.io/crates/vtcode)

#### Homebrew (macOS)

```bash
brew install vinhnx/tap/vtcode
```

[Homebrew Formula](https://formulae.brew.sh/formula/vtcode)

#### Homebrew Cask (macOS desktop app, Apple Silicon)

```bash
brew install --cask vinhnx/tap/vtcode-desktop
```

> [!WARNING]
> The first launch needs a one-time macOS security approval: release builds are not notarized. Open the app once so
> macOS records the block, then click **Open Anyway** in **System Settings › Privacy & Security** and open it again.
> The button only shows for about an hour after a blocked launch. See the
> [installation guide](./installation/README.md#desktop-app-macos-15).

#### Pre-built Binaries

Download from [GitHub Releases](https://github.com/vinhnx/vtcode/releases) for Linux, macOS, or Windows.

## What Makes VT Code Special

VT Code represents a modern approach to AI-powered software development, featuring:

- **Single-Agent Reliability (default)** - Streamlined, linear agent with robust context engineering
- **HOVER Self-Correction** - Hypothesize, Observe, Verify, Evaluate, Revise, Repeat on tool mismatch with
  evidence-backed revision guidance. See [validation](./development/hypothesis-revision-validation.md).
- **Decision Ledger** - Structured, compact record of key decisions injected each turn for consistency
- **Error Recovery & Resilience** - Intelligent error handling with pattern detection and context preservation
- **Conversation Summarization** - Automatic compression when exceeding thresholds with quality assessment
- **Multi-Provider LLM Support** - 27+ providers including Gemini, OpenAI, Anthropic, Meta AI, xAI, DeepSeek,
  OpenRouter, Vercel AI Gateway, Merge Gateway, Evolink, Qwen, StepFun, Poolside, NVIDIA, Ollama, LM Studio, Xiaomi
  MiMo, Z.AI, Moonshot, MiniMax, HuggingFace
- **LLM-Native Code Understanding** - Precise semantic analysis across all modern languages
- **Bash Safety Parsing** - Accurate shell command validation via tree-sitter-bash
- **Self-Contained Search** - Native content search and declaration lookup; no external search binaries to install
- **Enterprise-Grade Safety** - Comprehensive security controls and path validation
- **Flexible Configuration** - TOML-based configuration with granular policies
- **Workspace-First Execution** - Full read/write/command capabilities anchored to `WORKSPACE_DIR` with built-in
  indexing workflows

### Provider index

| Category        | Providers                                                                                                                                                                                                                                                |
| --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Cloud LLMs      | Gemini, OpenAI, Anthropic, Meta AI, xAI, DeepSeek, Z.AI, Moonshot, MiniMax, Mistral, Qwen, StepFun                                                                                                                                                       |
| Gateways        | OpenRouter, **[Vercel AI Gateway](./providers/vercel-ai-gateway.md)**, **[Merge Gateway](./providers/merge-gateway.md)**, Evolink, HuggingFace, Atlas Cloud, OmniRoute, **[OpenLLM](./providers/openllm.md)**, **[Hopscotch](./providers/hopscotch.md)** |
| Local inference | Ollama, LM Studio, llama.cpp                                                                                                                                                                                                                             |

See the complete [Provider Guides](./providers/provider_guides.md) index for authentication, endpoints, model catalogs,
and setup details.

## Documentation Overview

This documentation is organized to support different user personas and use cases:

### Recent Major Enhancements

VT Code has undergone significant improvements:

- **Loop Engineering** - Worktree isolation for parallel agents, propose/verify sub-agent separation, durable loop state
  persistence (`.vtcode/state/`), and token-cost guardrails. See [Loop Engineering](./loop-engineering.md).

- **Agent Plugins** - Support for the [Agent Plugins](https://agent-plugins.org/specification) portable package format:
  install plugins that bundle Agent Skills and MCP servers under a root `plugin.json` manifest with
  `vtcode plugins list/info/validate/add/remove`. Plugin skills and MCP servers are discovered automatically at session
  startup. See [Agent Plugins Guide](./guides/agent-plugins.md) and
  [Agent Plugins User Guide](./user-guide/agent-plugins.md).

- **Planning Workflow** - Iterate on a build plan with `/plan` and the `plan` primary agent. The agent can propose
  planning itself via an "Enter Planning workflow?" confirmation prompt, and you steer it with intent phrases
  (`approve`/`implement` to exit, `stay in planning` to remain). Approve via a structured review gate and hand off to
  `build`/`auto`. See [Planning Workflow](./guides/planning-workflow.md).
- **WebMCP Browser Bridge** - Connect a supported browser editor to an active VT Code session or a bounded standalone
  workspace bridge through authenticated pairing, origin validation, and terminal-owned approval. See
  [WebMCP Browser Bridge](./user-guide/webmcp.md).
- **Primary Agent Switching & Mode Guard** - Switch main-session agents (`plan`/`build`/`auto`) with `Shift+Tab`; mode
  switches lock during a turn to keep tool-access and instructions consistent. See
  [Keyboard Shortcuts](./user-guide/keyboard-shortcuts.md#agent-and-mode-switching).
- **Context Clearing & Automatic Compaction** - Request-only clearing protects complete recent tool batches, and headless
  runs measure the cleared projection before summarizing. Both runloops share the compaction engine and memory envelope;
  canonical `ThreadEvent` history remains authoritative. See
  [context architecture](./architecture.md#request-projection-and-context-budgets) and the
  [Compaction Engine](./development/compaction.md).
- **`/doctor` Command** - Setup diagnostics that surface reversible, confirm-before-apply optimizations, plus
  `/doctor prompt-audit` for read-only instruction, skill, and MCP context-cost auditing.
- **GPT-5.6 Models** - Added support for OpenAI's GPT-5.6 family across configurations.

- **GLM-5.3 Model Support** - Z.ai's flagship coding model with frontier long-horizon agentic performance and 1M-token
  context, as the new ZAI provider default
- **Byte-Range File Reading** - Large file reading with offset and page size parameters for efficient partial reads
- **Kimi K2.7 Code Model** - Moonshot's latest code-focused model across all configurations
- **GPT-5-Codex Integration** - OpenAI's Codex model with Responses API support
- **Cross-Platform Process Groups** - Proper process group management on Windows via platform-specific APIs
- **Signal Handling Architecture** - Comprehensive Ctrl+C / SIGINT priority guarantees with double-Ctrl+C emergency exit
- **Compile-Time Tool Validation** - Pre-main validation of tool name constants for early error detection
- **Provider Stream Refactoring** - Simplified stream handling across DeepSeek, StepFun, and ZAI providers
- **Decision Transparency System** - Complete audit trail with reasoning and confidence scores
- **Error Recovery & Resilience** - Intelligent error handling with pattern detection and multiple recovery strategies
- **Advanced Code Search** - Bounded definitions, syntactic usages, literal text, and matching paths through
  `code_search` in the advanced VT Code profile
- **Web Search & Fetch** — `web_search` and `web_fetch` tools with TOML-driven network allowlist and domain-scoped
  approval caching
- **Post-Tool Recovery Cycles** — Automatic detection and cap enforcement for post-tool recovery loops with temporary
  file cleanup
- **CLI `did you mean?`** — Fuzzy suggestions for unrecognized commands with colorized output
- **Session Resume** — `/resume` picker (CLI: `vtcode --continue`) to resume archived sessions
- **Loop Detection Hardening** — Blocked-streak fuse prevents false positives; read-extent-aware duplicate detection

See [CHANGELOG](../CHANGELOG.md) for complete details on these improvements.

### For Users

New to VT Code? Start with installation and basic usage:

- **[Getting Started](./user-guide/getting-started.md)** - Installation, configuration, and first steps
- **[Subagents](./user-guide/subagents.md)** - Create, configure, invoke, and switch between delegated child agents with
  VT Code-native tool metadata
- **[Agent Plugins](./user-guide/agent-plugins.md)** - Install portable plugins that bundle Agent Skills and MCP servers
  under a `plugin.json` manifest
- **[Memcode MCP](./guides/memcode-mcp.md)** - Connect a remote memory provider with PKCE OAuth and explicit write
  consent
- **[Baizhi Agent Toolkit MCP](./guides/baizhi-mcp.md)** - Configure optional web search, page reading, and extraction
  with an environment-supplied API key
- **[Interactive Mode Reference](./user-guide/interactive-mode.md)** - Terminal workflows (shortcuts:
  [Keyboard Shortcuts](./user-guide/keyboard-shortcuts.md))
- **[WebMCP Browser Bridge User Guide](./user-guide/webmcp.md)** - Connect a browser editor to an active VT Code session
  or a bounded standalone workspace bridge
- **[Computer Use](./user-guide/computer-use.md)** - Drive an isolated, offline browser preview with per-turn approval
  and redacted summaries
- **[Scheduled Tasks](./user-guide/scheduled-tasks.md)** - Reminders and durable `vtcode schedule` automations
- [Decision Ledger](./context/context_engineering.md#4-decision-ledger-structured-note-taking) - How decisions are
  tracked and injected
- **[Configuration Guide](./config/config.md)** - Comprehensive configuration options
- **[User Data Directories](./guides/user-data-directories.md)** - XDG/native storage paths, migration, permissions, and
  troubleshooting
- **[Status Line Configuration](./guides/status-line.md)** - Customize the inline prompt footer
- **[Responses API & Reasoning Models](./guides/responses-api-reasoning.md)** - Align reasoning-centric prompts with the
  OpenAI Responses API
- **[External Editor Configuration](./tools/editor_config.md)** - Setup and usage of the external editor (Ctrl+G) with
  your preferred editor

### For Developers

Contributing to VT Code? Understand the architecture and development processes:

- **[Architecture Overview](./architecture.md)** - System design and core components
- **[Development Guide](./development/README.md)** - Development environment setup
- **[Rust Toolchain and MSRV](./development/toolchain-updates.md)** - Pinned compiler, bump checklist, and gate fixes
- **[Tool Reference](./tools/tool_specs.md)** - Technical reference for built-in tools
- **[Computer Use Quick Reference](./development/computer-use-quick-reference.md)** - Config keys, verified matrix, route
  anatomy, resume contract, and release gates for the computer-use surface
- **[AI Tool Surface Migration](./development/ai-tool-surface-migration.md)** - Breaking-change notes for the
  Codex-style default tools
- **[Web Search Tool](./tools/web_search.md)** - Web search configuration and guard rails
- **[Code Standards](../AGENTS.md)** - Coding guidelines and best practices
- **[Rust Style Adoption Matrix](./development/rust-style-guide.md)** - Which style rules are enforced, adopted, or judgment-only
- **[Loop Engineering](./project/plan-loop-engineering.md)** - Design of the plan-driven execution loop substrate
- **[Memory Management](./guides/memory-management.md)** - Configure authored guidance, `.vtcode/rules/`, and
  per-repository persistent memory

### For Organizations

Deploying VT Code in production? Focus on enterprise features:

- **[Security Model](./security/security_model.md)** - Multi-layered security architecture
- **[Security Documentation Index](./security/security_documentation_index.md)** - Security document map and references
- **[Process Hardening](./development/process_hardening.md)** - Security controls and runtime hardening
- **[Performance Analysis](./benchmarks/README.md)** - Optimization and benchmarking
- **[Provider Guides](./providers/provider_guides.md)** - LLM provider integration guides
  - [OpenRouter Integration](./providers/openrouter.md)
  - [Vercel AI Gateway Integration](./providers/vercel-ai-gateway.md)
  - [Merge Gateway Integration](./providers/merge-gateway.md)
  - [Merge Gateway Quick Reference](./providers/merge-gateway-quick-reference.md)
  - [llama.cpp Provider Guide](./providers/llamacpp.md)

## Core Capabilities

### Context Engineering

- **Decision Ledger** - Persistent, compact history of key decisions and constraints
- **Error Recovery** - Intelligent error handling with pattern detection and context preservation
- **Smart Summarization (EXPERIMENTAL)** - Automatic conversation compression with importance scoring, semantic
  similarity detection, and advanced error analysis (disabled by default)
- **Conversation Summarization** - Automatic compression for long sessions with quality scoring
- **Context Compression** - Summarizes older turns while preserving ledger, errors, and recent activity
- **Tool Traces** - Tool inputs/outputs summarized and fed back for continuity

### LLM-Native Code Understanding

- **Semantic Analysis** - Deep code understanding across Rust, Python, JavaScript, TypeScript, Go, Java, and more
- **Bash Safety Parsing** - Tree-sitter-bash for critical shell command validation
- **Intelligent Search** - Ripgrep shell search through `exec_command.cmd` and focused literal `code_search` in the
  advanced profile
- **Fuzzy File Discovery** - Git-aware traversal using `ignore` with `nucleo-matcher` scoring
- **Symbol Analysis** - LLM-native function, class, and variable extraction
- **Dependency Mapping** - Import relationship analysis
- **Code Quality Assessment** - Complexity and maintainability scoring via AI analysis

### Comprehensive Tool Suite

- **Lean default surface** - Six model tools by default (`apply_patch`, `exec_command`, `write_stdin`,
  `search_tools`, `record_decision`, `message_user`); the advanced profile adds `code_search`. Internal file, PTY, and dispatch
  helpers stay behind `exec_command` / `apply_patch` instead of crowding the prompt
- **Progressive discovery** - Skills (`list_skills`), MCP servers (`mcp_*`), subagents, planning
  (`start_planning`, `task_tracker`), and web research (`web_search`, `web_fetch`) resolve through `search_tools`
- **File Operations** - Safe, validated file system operations
- **Terminal Integration** - Enhanced PTY support with color-coded tool/MCP status banners and interactive commands
- **Search & Analysis** - Fast shell search through `rg`, plus advanced bounded code search through `code_search`
- **Batch Processing** - Efficient multi-file operations
- **Configuration Management** - Dynamic TOML-based settings
- **GPU Pod Manager** - Remote model pod lifecycle management over SSH ([feature guide](./features/gpu_pod_manager.md))

### Safety & Security

VT Code implements a **multi-layered security model** to protect against prompt injection and argument injection
attacks:

- **Execution Policy** - Command allowlist with per-command argument validation (only 9 safe commands allowed)
- **Argument Injection Protection** - Explicit blocking of dangerous flags (e.g., `--pre`, `-exec`, `-e`)
- **Workspace Isolation** - All operations confined to workspace boundaries with symlink resolution
- **Sandbox Integration** - Optional Anthropic sandbox runtime for network commands
- **Human-in-the-Loop** - Three-tier approval system (once/session/permanent)
- **Path Validation** - Prevents access outside workspace with comprehensive traversal checks
- **Command Policies** - Allow/deny lists with pattern matching
- **Audit Trail** - Comprehensive logging of all command executions
- **File Size Limits** - Configurable resource constraints
- **API Key Security** - Secure credential management

**[Security Documentation Index](./security/security_documentation_index.md)** - Security docs at a glance
**[Security Model](./security/security_model.md)** - Complete security architecture
**[Security Web Fetch](./security/security_web_fetch.md)** - Web fetch security model and controls
**[Security Guide](./guides/security.md)** - Best practices and configuration
**[Tool Policies](./modules/vtcode_tools_policy.md)** - Command execution policies

## Quick Start Guide

### Quick Start for New Users

1. **[Installation](./installation/README.md)** - Get VT Code running in minutes
2. **[Basic Configuration](./config/config.md)** - Set up your environment
3. **[First Chat Session](../README.md#quick-start)** - Try interactive coding assistance

### Quick Start for Developers

1. **[Architecture Overview](./architecture.md)** - Understand the system design
2. **[Development Setup](./development/README.md)** - Configure development environment
3. **[Decision Ledger](./context/context_engineering.md#4-decision-ledger-structured-note-taking)** - Learn decision
   tracking and context engineering

### Quick Start for Organizations

1. **[Security Implementation](./development/process_hardening.md)** - Enterprise security features
2. **[Provider Integration](./providers/provider_guides.md)** - LLM provider setup (Gemini, OpenAI, Anthropic, Meta AI,
   OpenRouter, Merge Gateway)
3. **[Performance Tuning](./benchmarks/README.md)** - Optimization strategies

## Usage Patterns

### Usage Notes

**Trajectory Logs:** Logs for trajectory: check `.vtcode/logs/trajectory.jsonl`.

### Workspace-First Operations

- `WORKSPACE_DIR` always points to the active project root; treat it as the default scope for every command and edit.
- Use targeted indexing (directory walks, dependency introspection, metadata extraction) before large changes to stay
  aligned with the current codebase.
- Keep shell commands and scripts within the workspace unless the workflow explicitly requires external paths.
- Ask for confirmation before operating outside `WORKSPACE_DIR` or when interacting with untrusted downloads.
- Launch sessions against another repository with `vtcode /abs/path`; you can also pass `--workspace-dir` (alias:
  `--workspace`) to other commands when needed.

### Single-Agent Workflows

```bash
# Complex task execution with Decision Ledger
./run.sh chat "Implement user authentication system"

# Codebase analysis
./run.sh analyze
```

### Configuration Management

```bash
# Initialize project configuration
./run.sh init

# Generate complete configuration (preserves existing settings)
./run.sh config

# Generate configuration to custom file
./run.sh config --output my-config.toml

# Edit configuration interactively
./run.sh config --edit

# Validate configuration
./run.sh config --validate
```

**Smart Configuration Generation**: The `config` command implements two-way synchronization that reads your existing
`vtcode.toml` and generates a complete template while preserving all your customizations.

## Benchmarks & Performance

VT Code is evaluated on industry-standard benchmarks to measure code generation quality and performance:

### HumanEval Results

**Latest:** `gemini-3-flash-preview` achieves **61.6% pass@1** on the complete HumanEval dataset (164 tasks)

| Metric         | Value             |
| -------------- | ----------------- |
| Pass@1         | 61.6%             |
| Median Latency | 0.973s            |
| P90 Latency    | 1.363s            |
| Cost           | $0.00 (free tier) |

**[View Full Benchmark Results](./benchmarks/humaneval_2025-10-22.md)**
**[Model Comparison](./benchmarks/comparison.md)** **[Run Your Own Benchmarks](./benchmarks/README.md)**

### Running Benchmarks

```bash
# Run full HumanEval benchmark
make bench-humaneval PROVIDER=gemini MODEL='gemini-3-flash-preview'

# Compare multiple models
python3 scripts/compare_benchmarks.py reports/HE_*.json

# Generate visualizations
python3 scripts/generate_benchmark_chart.py reports/HE_*.json --png
```

## Testing & Quality Assurance

VT Code includes comprehensive testing infrastructure:

### Test Categories

- **Unit Tests** - Component-level testing with `cargo test`
- **Integration Tests** - End-to-end workflow validation
- **Performance Tests** - Benchmarking with `cargo bench`
- **Configuration Tests** - TOML validation and policy testing
- **Code Generation Benchmarks** - HumanEval and other standard benchmarks

### Quality Assurance

```bash
# Run full test suite
cargo test --workspace

# Run with coverage
cargo tarpaulin

# Performance benchmarking
cargo bench

# Code generation benchmarks
make bench-humaneval

# Linting and formatting
cargo clippy && cargo fmt
```

## Project Information

### Current Status & Roadmap

- **[Roadmap](./project/roadmap.md)** - Future development plans and milestones
- **[Changelog](../CHANGELOG.md)** - Version history and release notes

### Development Resources

- **[Contributing Guide](./CONTRIBUTING.md)** - How to contribute
- **[Code Standards](../AGENTS.md)** - Coding guidelines
- **[Architecture Decisions](./architecture.md)** - Design rationale

## Support & Community

### Getting Help

- **GitHub Issues** - Report bugs and request features
- **GitHub Discussions** - Community discussions and support
- **Community Wiki** - [VT Code Wiki](https://github.com/vinhnx/VTCode/wiki) - getting started, configuration,
  providers, local models, skills, MCP, automation, security, and FAQ
- **Documentation** - Comprehensive guides and tutorials

### Community Resources

- **[Community Wiki](https://github.com/vinhnx/VTCode/wiki)** - getting started, configuration, providers, local models,
  skills, MCP, automation, security, and FAQ
- **[Main README](../README.md)** - Project overview and quick reference
- **[GitHub Repository](https://github.com/vinhnx/vtcode)** - Source code and collaboration
- **[Discussions](https://github.com/vinhnx/vtcode/discussions)** - Community support

### Enterprise Support

- **Security Features** - Enterprise-grade security controls
- **Single-Agent Coordination** - Reliable workflow orchestration with Decision Ledger
- **Provider Integration** - Multiple LLM provider support
- **Performance Optimization** - Enterprise-scale performance tuning

## License & Attribution

This documentation is part of the VT Code project, licensed under **MIT OR Apache-2.0**. See the main
[README](../README.md) for details.

### Third-Party Attribution

VT Code builds upon key developments in AI agent technology:

- **OpenAI Codex** (Apache-2.0) — PTY process handling, MCP client architecture, Ollama and LM Studio provider
  integrations, tool handler patterns. See [THIRD-PARTY-NOTICES](../THIRD-PARTY-NOTICES) for details. Source:
  <https://github.com/openai/codex>
- **Anthropic's Agent Patterns** - Tool design and safety principles
- **Cognition's Context Engineering** - Long-running agent reliability and Decision Ledger
- **Single-Agent Architecture** - Reliable coordination patterns
- **Tree-Sitter Bash Grammar** - Critical shell command validation
- **Rust Community** - High-performance systems programming

---

**Documentation Version:** 3.1.0 **Last Updated:** June 28, 2026 **VT Code Version:** 0.133.21

**Ready to get started?** **[Installation Guide](../README.md#quick-start)**

## Documentation Version

This documentation reflects version 0.133.21 of VT Code, which includes significant enhancements including:

- GLM-5.3, GLM-5.2, Kimi K2.7, and GPT-5-Codex model support
- Byte-range file reading for large files
- Cross-platform process group management
- Signal handling architecture with emergency exit
- Decision Ledger system for transparent decision tracking
- Error recovery and resilience with intelligent pattern detection
- Conversation summarization for long-running sessions
- Enhanced Terminal User Interface (TUI) with improved mouse support and text selection
- `web_search` and `web_fetch` tools with TOML-driven network allowlist
- query-led `code_search` for definitions, syntactic usages, literal text, and matching paths in the advanced VT Code
  profile
- Post-tool recovery cycle tracking with cap checks and temporary file cleanup
- CLI `did you mean?` suggestions for unrecognized commands
- `/resume` picker (CLI: `vtcode --continue`) to resume archived sessions
- Loop detection improvements with blocked-streak fuse and read-extent awareness
- Colorized CLI suggestions and case-insensitive `StatusLineMode` deserialization
