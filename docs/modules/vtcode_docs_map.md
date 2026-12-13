# VT Code Documentation Map

This document serves as an index of all VT Code documentation. When users ask questions about VT Code itself
(capabilities, features, configuration, etc.), this file provides the complete catalog of available documentation
sources.

## Quick Reference

**Core Questions**: Can VT Code do X? | How does VT Code Y work? | What's VT Code's Z feature?

**Documentation Retrieval**: When users ask about VT Code capabilities, fetch relevant sections from the files listed
below based on the topic area.

## Documentation Categories

### Configuration & Customization

- **File**: `docs/config/agent-memory.md`
  - **Content**: Agent Guidance, Memory, and Context
  - **Topics**: Instruction Guidance and Persistent Memory, Context compaction and session history, Participant system
  - **User Questions**: "What can you tell me about Agent Guidance, Memory, and Context?", "How does Instruction
    Guidance and Persistent Memory work?", "How does Context compaction and session history work?"

- **File**: `docs/config/config_field_reference.md`
  - **Content**: Config Field Reference
  - **User Questions**: "What can you tell me about Config Field Reference?"

- **File**: `docs/config/configuration_precedence.md`
  - **Content**: Configuration Precedence in VT Code
  - **Topics**: Resolution Order, Resetting a configuration layer, Live reload and invalid edits, Default Values,
    Validation
  - **User Questions**: "What can you tell me about Configuration Precedence in VT Code?", "How does Resolution Order
    work?", "How does Resetting a configuration layer work?"

- **File**: `docs/config/execution-security.md`
  - **Content**: Execution, Integrations, and Security
  - **Topics**: Execution environment, MCP integration, WebMCP browser bridge, Security and approvals
  - **User Questions**: "What can you tell me about Execution, Integrations, and Security?", "How does Execution
    environment work?", "How does MCP integration work?"

- **File**: `docs/config/interface.md`
  - **Content**: Interface and Session Settings
  - **Topics**: Settings palette and reset, Live reload, Feature flags, External editor, Fullscreen interaction
  - **User Questions**: "What can you tell me about Interface and Session Settings?", "How does Settings palette and
    reset work?", "How does Live reload work?"

- **File**: `docs/config/models.md`
  - **Content**: Model Selection and Providers
  - **Topics**: Model selection, Native Claude speed
  - **User Questions**: "What can you tell me about Model Selection and Providers?", "How does Model selection work?",
    "How does Native Claude speed work?"

- **File**: `docs/config/profiles-reference.md`
  - **Content**: Profiles, Operations, and Reference
  - **Topics**: Profiles and overrides, Observability and telemetry, Authentication and authorization, CLI
    Configuration, Configuration Validation and Troubleshooting
  - **User Questions**: "What can you tell me about Profiles, Operations, and Reference?", "How does Profiles and
    overrides work?", "How does Observability and telemetry work?"

- **File**: `docs/config/tools_config.md`
  - **Content**: Tools Configuration
  - **Topics**: Blocked-call limits and blocked handoffs
  - **User Questions**: "What can you tell me about Tools Configuration?", "How does Blocked-call limits and blocked
    handoffs work?"

- **File**: `docs/config/config.md`
  - **Content**: VT Code Configuration
  - **Topics**: Quick navigation
  - **User Questions**: "What can you tell me about VT Code Configuration?", "How does Quick navigation work?"

### Development & Testing

- **File**: `docs/development/asset-synchronization.md`
  - **Content**: **Asset Synchronization**
  - **Topics**: **Overview**, **Synchronized Assets**, **How It Works**, **Verification**, **Adding New Embedded
    Assets**
  - **User Questions**: "What can you tell me about **Asset Synchronization**?", "How does **Overview** work?", "How
    does **Synchronized Assets** work?"

- **File**: `docs/development/testing.md`
  - **Content**: **Testing Guide**
  - **Topics**: **Test Overview**, **Running Tests**, **Test Structure**, **Test Profiles & Groups**, **Test
    Categories**
  - **User Questions**: "What can you tell me about **Testing Guide**?", "How does **Test Overview** work?", "How does
    **Running Tests** work?"

- **File**: `docs/development/ai-tool-surface-eval-report.md`
  - **Content**: AI Tool Surface Eval Report
  - **Topics**: Scope, Baseline Data, Comparison Table, Result Format
  - **User Questions**: "What can you tell me about AI Tool Surface Eval Report?", "How does Scope work?", "How does
    Baseline Data work?"

- **File**: `docs/development/ai-tool-surface-migration.md`
  - **Content**: AI Tool Surface Migration
  - **Topics**: What Changed, Replacement Map, Short Examples, Advanced Profile, File Tool Finding
  - **User Questions**: "What can you tell me about AI Tool Surface Migration?", "How does What Changed work?", "How
    does Replacement Map work?"

- **File**: `docs/development/adding_models.md`
  - **Content**: Adding New Models to VT Code
  - **Topics**: Overview, Quick Checklist, Detailed Steps, Verification, Template for Copy-Paste
  - **User Questions**: "What can you tell me about Adding New Models to VT Code?", "How does Overview work?", "How does
    Quick Checklist work?"

- **File**: `docs/development/agent-text-audit.md`
  - **Content**: Agent Text Audit: Inventory, Conversion, and Ablation Eval
  - **Topics**: Inventory (bytes), Classification, Pre-registered ablation (fixed before any run), Scorecard
  - **User Questions**: "What can you tell me about Agent Text Audit: Inventory, Conversion, and Ablation Eval?", "How
    does Inventory (bytes) work?", "How does Classification work?"

- **File**: `docs/development/agent-mode-wording.md`
  - **Content**: Agent modes and permissions
  - **User Questions**: "What can you tell me about Agent modes and permissions?"

- **File**: `docs/development/allocator_memory.md`
  - **Content**: Allocator & Memory Behavior
  - **Topics**: The problem, Allocator selection, Desktop app, Cross-thread allocation cost, Memory-bounding caveats
  - **User Questions**: "What can you tell me about Allocator & Memory Behavior?", "How does The problem work?", "How
    does Allocator selection work?"

- **File**: `docs/development/append-only-history-projection.md`
  - **Content**: Append-Only Request History: Design Note
  - **Topics**: Problem, Design: a sealed request prefix, Behavior changes, Tests, Decisions
  - **User Questions**: "What can you tell me about Append-Only Request History: Design Note?", "How does Problem
    work?", "How does Design: a sealed request prefix work?"

- **File**: `docs/development/stdio-line-framing.md`
  - **Content**: Bounded subprocess line framing
  - **Topics**: Verification
  - **User Questions**: "What can you tell me about Bounded subprocess line framing?", "How does Verification work?"

- **File**: `docs/development/cpp_core_guidelines_adoption.md`
  - **Content**: C++ Core Guidelines Adoption
  - **Topics**: Scope, Mandatory C++ Rules, Review and Enforcement
  - **User Questions**: "What can you tell me about C++ Core Guidelines Adoption?", "How does Scope work?", "How does
    Mandatory C++ Rules work?"

- **File**: `docs/development/ci-cd.md`
  - **Content**: CI/CD and Code Quality
  - **Topics**: GitHub Actions Workflows, Code Quality Tools, Local Development, Best Practices, CI/CD Configuration
  - **User Questions**: "What can you tell me about CI/CD and Code Quality?", "How does GitHub Actions Workflows work?",
    "How does Code Quality Tools work?"

- **File**: `docs/development/changelog_generation.md`
  - **Content**: Changelog Generation with git-cliff
  - **Topics**: Configuration, Usage, Integration with Release Process, Commit Message Format, Excluded Commits
  - **User Questions**: "What can you tell me about Changelog Generation with git-cliff?", "How does Configuration
    work?", "How does Usage work?"

- **File**: `docs/development/filesnap-checkpoints.md`
  - **Content**: Checkpoints and combined rewind
  - **Topics**: Rewind in the terminal
  - **User Questions**: "What can you tell me about Checkpoints and combined rewind?", "How does Rewind in the terminal
    work?"

- **File**: `docs/development/code-mode-pilot.md`
  - **Content**: Code Mode Pilot (Experimental)
  - **Topics**: What it is, When to use it, How it works in VT Code, Snippet authoring, Approval model
  - **User Questions**: "What can you tell me about Code Mode Pilot (Experimental)?", "How does What it is work?", "How
    does When to use it work?"

- **File**: `docs/development/coderabbit.md`
  - **Content**: CodeRabbit Setup
  - **Topics**: What is configured today, Repository settings walkthrough, Verify (not configured), Local CLI review,
    Verifying the setup
  - **User Questions**: "What can you tell me about CodeRabbit Setup?", "How does What is configured today work?", "How
    does Repository settings walkthrough work?"

- **File**: `docs/development/compaction.md`
  - **Content**: Compaction Engine
  - **Topics**: Request history and local clearing, Headless staging and module ownership, Strategy dispatch, Live
    parent-prefix reuse, Compaction messages and cache health
  - **User Questions**: "What can you tell me about Compaction Engine?", "How does Request history and local clearing
    work?", "How does Headless staging and module ownership work?"

- **File**: `docs/development/computer-use-quick-reference.md`
  - **Content**: Computer Use Quick Reference
  - **Topics**: Config keys (`[computer_use]`), Route admission, Route anatomy, Resume contract, Events and redaction
  - **User Questions**: "What can you tell me about Computer Use Quick Reference?", "How does Config keys
    (`[computer_use]`) work?", "How does Route admission work?"

- **File**: `docs/development/computer-use-runloop-wiring.md`
  - **Content**: Computer-use run-loop wiring
  - **Topics**: Authority split (recap), Inbound: provider response to native calls, Approval, Execution, Outbound:
    results to the next request
  - **User Questions**: "What can you tell me about Computer-use run-loop wiring?", "How does Authority split (recap)
    work?", "How does Inbound: provider response to native calls work?"

- **File**: `docs/development/configuration-reload.md`
  - **Content**: Configuration reset and live reload
  - **Topics**: Loader and persistence ownership, Shared reset service, Runtime reload contract, Settings palette
    navigation, Verification
  - **User Questions**: "What can you tell me about Configuration reset and live reload?", "How does Loader and
    persistence ownership work?", "How does Shared reset service work?"

- **File**: `docs/development/copilot-runtime-ownership.md`
  - **Content**: Copilot runtime ownership
  - **User Questions**: "What can you tell me about Copilot runtime ownership?"

- **File**: `docs/development/cross-compilation.md`
  - **Content**: Cross-Compilation Configuration for VT Code
  - **Topics**: Overview, Configuration Details, Usage, Platform-Specific Notes, Integration with Release Process
  - **User Questions**: "What can you tell me about Cross-Compilation Configuration for VT Code?", "How does Overview
    work?", "How does Configuration Details work?"

- **File**: `docs/development/rust-macro-hygiene.md`
  - **Content**: Declarative Macro Hygiene — Reference Notes
  - **Topics**: Source (not vendored), Why this matters to VT Code, Applicable rules, Reviewing a macro, Current state
    (audit 2026-10-11)
  - **User Questions**: "What can you tell me about Declarative Macro Hygiene — Reference Notes?", "How does Source (not
    vendored) work?", "How does Why this matters to VT Code work?"

- **File**: `docs/development/deep-rust-analysis.md`
  - **Content**: Deep Rust Analysis with Charon
  - **Topics**: What Charon gives you, Design lessons VT Code adopts, Boundaries and non-goals
  - **User Questions**: "What can you tell me about Deep Rust Analysis with Charon?", "How does What Charon gives you
    work?", "How does Design lessons VT Code adopts work?"

- **File**: `docs/development/codex-reference-workflow.md`
  - **Content**: DeepWiki grounding and Codex reference workflow
  - **Topics**: Inspect and research, Compare and apply, Attribute and verify
  - **User Questions**: "What can you tell me about DeepWiki grounding and Codex reference workflow?", "How does Inspect
    and research work?", "How does Compare and apply work?"

- **File**: `docs/development/dependency-bloat-audit.md`
  - **Content**: Dependency Bloat Audit (2026-11-14)
  - **Topics**: Method note: Cargo.lock presence ≠ compiled, Baseline (2026-11-14, macOS aarch64, local), Applied
    changes (this audit), KEEP verdicts (verified, not bloat), DEFERRED — upstream-bound, with revisit triggers
  - **User Questions**: "What can you tell me about Dependency Bloat Audit (2026-11-14)?", "How does Method note:
    Cargo.lock presence ≠ compiled work?", "How does Baseline (2026-11-14, macOS aarch64, local) work?"

- **File**: `docs/development/desire_paths.md`
  - **Content**: Desire Paths in VT Code
  - **Topics**: Philosophy, Current Paved Paths, Desire Paths to Implement, How to Report Friction, Implementation
    Checklist
  - **User Questions**: "What can you tell me about Desire Paths in VT Code?", "How does Philosophy work?", "How does
    Current Paved Paths work?"

- **File**: `docs/development/desktop-design-system.md`
  - **Content**: Desktop Design System
  - **Topics**: Start from the spine, Transcript disclosure rows, Change-summary cards, Typography, Icons and actions
  - **User Questions**: "What can you tell me about Desktop Design System?", "How does Start from the spine work?", "How
    does Transcript disclosure rows work?"

- **File**: `docs/development/desktop-terminal.md`
  - **Content**: Desktop Embedded Terminal Guide
  - **Topics**: Open, close, resize, Input and paste, Selection and copy, Scrollback, Type
  - **User Questions**: "What can you tell me about Desktop Embedded Terminal Guide?", "How does Open, close, resize
    work?", "How does Input and paste work?"

- **File**: `docs/development/desktop-terminal-quick-reference.md`
  - **Content**: Desktop Embedded Terminal Quick Reference
  - **User Questions**: "What can you tell me about Desktop Embedded Terminal Quick Reference?"

- **File**: `docs/development/desktop-component-review.md`
  - **Content**: Desktop component review
  - **User Questions**: "What can you tell me about Desktop component review?"

- **File**: `docs/development/desktop-shell-and-icons.md`
  - **Content**: Desktop shell and app icon
  - **Topics**: Concept workspace layout
  - **User Questions**: "What can you tell me about Desktop shell and app icon?", "How does Concept workspace layout
    work?"

- **File**: `docs/development/desktop-shortcut-parity.md`
  - **Content**: Desktop⇄CLI Shortcut Parity Matrix
  - **Topics**: Dispatch rules (verified against vendored source), Kit-native input keys (macOS, `Input` context),
    Parity matrix, Shipped in this increment, Remaining gaps (ranked)
  - **User Questions**: "What can you tell me about Desktop⇄CLI Shortcut Parity Matrix?", "How does Dispatch rules
    (verified against vendored source) work?", "How does Kit-native input keys (macOS, `Input` context) work?"

- **File**: `docs/development/README.md`
  - **Content**: Development Guide
  - **Topics**: Getting Started, Security and Execution, Performance and Reliability, Model Management, Maintenance
    Workflows
  - **User Questions**: "What can you tell me about Development Guide?", "How does Getting Started work?", "How does
    Security and Execution work?"

- **File**: `docs/development/development_setup.md`
  - **Content**: Development Setup
  - **Topics**: macOS Toolchain, Windows Source Builds, Linux Source Builds, Dev Container (Optional), One-Time Setup
  - **User Questions**: "What can you tell me about Development Setup?", "How does macOS Toolchain work?", "How does
    Windows Source Builds work?"

- **File**: `docs/development/diff-preview.md`
  - **Content**: Diff Preview Architecture
  - **Topics**: Turn aggregation, event fields, and themes, Readability: wrap and expand
  - **User Questions**: "What can you tell me about Diff Preview Architecture?", "How does Turn aggregation, event
    fields, and themes work?", "How does Readability: wrap and expand work?"

- **File**: `docs/development/web-search.md`
  - **Content**: DuckDuckGo web search integration
  - **User Questions**: "What can you tell me about DuckDuckGo web search integration?"

- **File**: `docs/development/matrix-orchestration.md`
  - **Content**: Durable local matrix orchestration
  - **Topics**: Define and control a matrix, Resource reservations and workspace access, Execution and final
    verification, Restart reconciliation and retries, Development verification
  - **User Questions**: "What can you tell me about Durable local matrix orchestration?", "How does Define and control a
    matrix work?", "How does Resource reservations and workspace access work?"

- **File**: `docs/development/elicitation-selection.md`
  - **Content**: Elicitation selection controls
  - **Topics**: Quick reference
  - **User Questions**: "What can you tell me about Elicitation selection controls?", "How does Quick reference work?"

- **File**: `docs/development/execution-explanations.md`
  - **Content**: Execution explanations
  - **Topics**: Canonical contract, Queries and reports, Validation
  - **User Questions**: "What can you tell me about Execution explanations?", "How does Canonical contract work?", "How
    does Queries and reports work?"

- **File**: `docs/development/execution-policy-matching.md`
  - **Content**: Execution-policy matching analysis
  - **Topics**: References and applicability, Contracts and compatibility, Validation and measurement
  - **User Questions**: "What can you tell me about Execution-policy matching analysis?", "How does References and
    applicability work?", "How does Contracts and compatibility work?"

- **File**: `docs/development/decisions-probe.md`
  - **Content**: Experimental Decisions Probe
  - **Topics**: Implementation Boundaries, Validation, Labeled Comparison
  - **User Questions**: "What can you tell me about Experimental Decisions Probe?", "How does Implementation Boundaries
    work?", "How does Validation work?"

- **File**: `docs/development/extension_boundaries.md`
  - **Content**: Extension Boundaries in VT Code
  - **Topics**: Why This Exists, Default Extension Order, What Counts As Internal, What Counts As External, Review
    Checklist
  - **User Questions**: "What can you tell me about Extension Boundaries in VT Code?", "How does Why This Exists work?",
    "How does Default Extension Order work?"

- **File**: `docs/development/fast-mode.md`
  - **Content**: Fast mode
  - **Topics**: Implementation reference, Verification
  - **User Questions**: "What can you tell me about Fast mode?", "How does Implementation reference work?", "How does
    Verification work?"

- **File**: `docs/development/completion-verification.md`
  - **Content**: Fresh verification before successful completion
  - **Topics**: Implementation boundaries, Research provenance, External evidence and terminal completion
  - **User Questions**: "What can you tell me about Fresh verification before successful completion?", "How does
    Implementation boundaries work?", "How does Research provenance work?"

- **File**: `docs/development/fuzzing.md`
  - **Content**: Fuzzing Guide
  - **Topics**: Scope, Oracles, Fuzzer-first fixes, Basic Commands, Corpus and Artifacts
  - **User Questions**: "What can you tell me about Fuzzing Guide?", "How does Scope work?", "How does Oracles work?"

- **File**: `docs/development/desktop-gpui-kit-review.md`
  - **Content**: GPUI Kit desktop guide review
  - **Topics**: Scope and method, Confirmed findings and changes, Guide coverage and application decisions, Component
    catalog review, Verification boundaries
  - **User Questions**: "What can you tell me about GPUI Kit desktop guide review?", "How does Scope and method work?",
    "How does Confirmed findings and changes work?"

- **File**: `docs/development/desktop-git-review.md`
  - **Content**: Git Working-Tree Review
  - **User Questions**: "What can you tell me about Git Working-Tree Review?"

- **File**: `docs/development/hypothesis-revision-validation.md`
  - **Content**: Hypothesis revision validation
  - **Topics**: Acceptance, Deterministic checks, Live replay pilot
  - **User Questions**: "What can you tell me about Hypothesis revision validation?", "How does Acceptance work?", "How
    does Deterministic checks work?"

- **File**: `docs/development/markdown-quality.md`
  - **Content**: Markdown Quality
  - **Topics**: File naming and location
  - **User Questions**: "What can you tell me about Markdown Quality?", "How does File naming and location work?"

- **File**: `docs/development/model_addition_checklist.md`
  - **Content**: Model Addition Checklist
  - **Topics**: Pre-Flight, Phase 1: Constants & Metadata (Database Layer), Phase 2: Model ID Resolution (Core Layer),
    Phase 3: Capabilities & Collections (Runtime Layer), Phase 4: Compilation & Verification
  - **User Questions**: "What can you tell me about Model Addition Checklist?", "How does Pre-Flight work?", "How does
    Phase 1: Constants & Metadata (Database Layer) work?"

- **File**: `docs/development/model_addition_workflow.md`
  - **Content**: Model Addition Workflow Summary
  - **Topics**: Why This Workflow?, The 10-Step Process, Automation Level: 60% (Guided, Not Fully Automated), Typical
    Workflow, File Dependency Graph
  - **User Questions**: "What can you tell me about Model Addition Workflow Summary?", "How does Why This Workflow?
    work?", "How does The 10-Step Process work?"

- **File**: `docs/development/model-profiles.md`
  - **Content**: Model Profiles and Provider APIs
  - **User Questions**: "What can you tell me about Model Profiles and Provider APIs?"

- **File**: `docs/development/modularity-audit-refactoring-plan.md`
  - **Content**: Modularity Audit and Phased Refactoring Plan
  - **Topics**: Method and baseline measurements, Findings, prioritized, Phased plan, Sequencing and dependencies, Risks
  - **User Questions**: "What can you tell me about Modularity Audit and Phased Refactoring Plan?", "How does Method and
    baseline measurements work?", "How does Findings, prioritized work?"

- **File**: `docs/development/performance-hasher-policy.md`
  - **Content**: Performance Hasher Policy
  - **Topics**: Default, When `rustc_hash` Is Allowed, When It Is Not Allowed, Migration Gate
  - **User Questions**: "What can you tell me about Performance Hasher Policy?", "How does Default work?", "How does
    When `rustc_hash` Is Allowed work?"

- **File**: `docs/development/performance.md`
  - **Content**: Performance Optimization
  - **Topics**: Goals, Performance & Simplicity Rules, Local Workflow, TUI hotpath profiling, TUI frame metrics
  - **User Questions**: "What can you tell me about Performance Optimization?", "How does Goals work?", "How does
    Performance & Simplicity Rules work?"

- **File**: `docs/development/planning-recovery.md`
  - **Content**: Planning recovery contract
  - **Topics**: Admission and persistence, Input and model choice, Verification scope
  - **User Questions**: "What can you tell me about Planning recovery contract?", "How does Admission and persistence
    work?", "How does Input and model choice work?"

- **File**: `docs/development/planning-validation.md`
  - **Content**: Planning validation
  - **User Questions**: "What can you tell me about Planning validation?"

- **File**: `docs/development/preview-budget-blocked-replan.md`
  - **Content**: Preview Budget, Blocked Turns, and Replans
  - **User Questions**: "What can you tell me about Preview Budget, Blocked Turns, and Replans?"

- **File**: `docs/development/privacy-boundaries.md`
  - **Content**: Privacy Boundaries
  - **Topics**: Redaction helpers (use these), Local persistence (all plaintext JSON/JSONL, 0600 files / 0700 dirs on
    Unix), Transmission (explicit by design, no per-request gate), Consent and least privilege, Residual risks (accepted
    or follow-up)
  - **User Questions**: "What can you tell me about Privacy Boundaries?", "How does Redaction helpers (use these)
    work?", "How does Local persistence (all plaintext JSON/JSONL, 0600 files / 0700 dirs on Unix) work?"

- **File**: `docs/development/process_hardening.md`
  - **Content**: Process Hardening
  - **Topics**: Architecture, Security Measures, Implementation Details, Testing, Security Philosophy
  - **User Questions**: "What can you tell me about Process Hardening?", "How does Architecture work?", "How does
    Security Measures work?"

- **File**: `docs/development/prompt-and-dependency-simplification.md`
  - **Content**: Prompt and Dependency Simplification Audit
  - **Topics**: Summary, Result, 1. System prompt — REPLACE, 2. Tree-sitter — KEEP, 3. ast-grep — REPLACE (prune +
    native clippy equivalents)
  - **User Questions**: "What can you tell me about Prompt and Dependency Simplification Audit?", "How does Summary
    work?", "How does Result work?"

- **File**: `docs/development/prompt-model-evaluation.md`
  - **Content**: Prompt and Model Evaluation
  - **Topics**: Comparison procedure, Outcomes and measurements, Settings and tradeoffs, References
  - **User Questions**: "What can you tell me about Prompt and Model Evaluation?", "How does Comparison procedure
    work?", "How does Outcomes and measurements work?"

- **File**: `docs/development/prompt-cache-measurement.md`
  - **Content**: Prompt-cache measurement
  - **Topics**: Available observations, Read-only report, Harness-tax attribution, Compare policies after paid testing
    is authorized, Prefix ordering contract
  - **User Questions**: "What can you tell me about Prompt-cache measurement?", "How does Available observations work?",
    "How does Read-only report work?"

- **File**: `docs/development/release-changelog-ownership.md`
  - **Content**: Release changelog ownership
  - **User Questions**: "What can you tell me about Release changelog ownership?"

- **File**: `docs/development/response-progress.md`
  - **Content**: Response progress and latency
  - **Topics**: Measurements, Checkpoint preparation, Cancellation and exit
  - **User Questions**: "What can you tell me about Response progress and latency?", "How does Measurements work?", "How
    does Checkpoint preparation work?"

- **File**: `docs/development/responses-websocket-streaming.md`
  - **Content**: Responses WebSocket streaming
  - **Topics**: Inline file inputs, Lifecycle and cancellation, Continuation, Fallback and service tiers, Request
    builder ownership
  - **User Questions**: "What can you tell me about Responses WebSocket streaming?", "How does Inline file inputs
    work?", "How does Lifecycle and cancellation work?"

- **File**: `docs/development/runtime-guidance.md`
  - **Content**: Runtime Guidance and Project Instructions
  - **Topics**: Planning contract ownership, User-facing progress contract, Continuity and long-running work, Targeted
    inspection before edits
  - **User Questions**: "What can you tell me about Runtime Guidance and Project Instructions?", "How does Planning
    contract ownership work?", "How does User-facing progress contract work?"

- **File**: `docs/development/diagnostics.md`
  - **Content**: Runtime diagnostics
  - **Topics**: Transcript presentation, Producer review
  - **User Questions**: "What can you tell me about Runtime diagnostics?", "How does Transcript presentation work?",
    "How does Producer review work?"

- **File**: `docs/development/rust-error-handling-reference.md`
  - **Content**: Rust Error Handling — Reference Notes
  - **Topics**: Source (not vendored), Why this matters to VT Code, Distilled principles (in our own words), How VT Code
    applies this, Regression guard
  - **User Questions**: "What can you tell me about Rust Error Handling — Reference Notes?", "How does Source (not
    vendored) work?", "How does Why this matters to VT Code work?"

- **File**: `docs/development/rust-style-guide.md`
  - **Content**: Rust Style Guide Adoption
  - **Topics**: Adoption matrix, File length budgets, Rust API migration notes, Audit scope and verification
  - **User Questions**: "What can you tell me about Rust Style Guide Adoption?", "How does Adoption matrix work?", "How
    does File length budgets work?"

- **File**: `docs/development/toolchain-updates.md`
  - **Content**: Rust Toolchain and MSRV
  - **Topics**: Policy, Pin map, Bump checklist, Compiler and Clippy fallout, Auxiliary compiler pins
  - **User Questions**: "What can you tell me about Rust Toolchain and MSRV?", "How does Policy work?", "How does Pin
    map work?"

- **File**: `docs/development/rust-performance-principles.md`
  - **Content**: Rust-Specific Performance Principles for VT Code
  - **Topics**: Core Insight: Rust Is Not Faster Than C/C++ — It Is _Safer While Being Equally Fast_, Destructive Move
    Semantics, Aliasing Guarantees (`noalias`), Immutable by Default & `const` Semantics, Bounds Checking & Iterator
    Elision
  - **User Questions**: "What can you tell me about Rust-Specific Performance Principles for VT Code?", "How does Core
    Insight: Rust Is Not Faster Than C/C++ — It Is _Safer While Being Equally Fast_ work?", "How does Destructive Move
    Semantics work?"

- **File**: `docs/development/sandboxing-basics-reference.md`
  - **Content**: Sandboxing Basics — Reference Notes
  - **Topics**: Source (not vendored), Why this matters to VT Code, Distilled principles (in our own words), Short
    attributed quotations, How VT Code applies it
  - **User Questions**: "What can you tell me about Sandboxing Basics — Reference Notes?", "How does Source (not
    vendored) work?", "How does Why this matters to VT Code work?"

- **File**: `docs/development/session-persistence.md`
  - **Content**: Session Event Persistence
  - **Topics**: Concurrent sessions, Peer-session messaging, Memory-envelope file replacement, Audit packs
  - **User Questions**: "What can you tell me about Session Event Persistence?", "How does Concurrent sessions work?",
    "How does Peer-session messaging work?"

- **File**: `docs/development/session-orchestration-ownership.md`
  - **Content**: Session orchestration ownership
  - **User Questions**: "What can you tell me about Session orchestration ownership?"

- **File**: `docs/development/ui-message-protocol.md`
  - **Content**: Shared inline message and control commands
  - **Topics**: Common control forwarding, Verification, Interactive protocol fixture, Operational diagnostics
  - **User Questions**: "What can you tell me about Shared inline message and control commands?", "How does Common
    control forwarding work?", "How does Verification work?"

- **File**: `docs/development/source-inspection.md`
  - **Content**: Source inspection before editing
  - **Topics**: Workflow and quick reference, Shell commands and host integrations, Validation, Literal matching and
    mismatch recovery
  - **User Questions**: "What can you tell me about Source inspection before editing?", "How does Workflow and quick
    reference work?", "How does Shell commands and host integrations work?"

- **File**: `docs/development/string-conventions.md`
  - **Content**: String conventions: typed identity over raw literals
  - **Topics**: When to centralize, Canonical homes (as of 2026-11-20), Rust mechanics that bite when centralizing,
    Verification
  - **User Questions**: "What can you tell me about String conventions: typed identity over raw literals?", "How does
    When to centralize work?", "How does Canonical homes (as of 2026-11-20) work?"

- **File**: `docs/development/tui-design-system.md`
  - **Content**: TUI design system
  - **Topics**: Modules, Row contract, Code surface, Interaction contract, Accessibility
  - **User Questions**: "What can you tell me about TUI design system?", "How does Modules work?", "How does Row
    contract work?"

- **File**: `docs/development/tui-list-search.md`
  - **Content**: TUI list search
  - **Topics**: Surfaces, interactive_list keys, Config option keywords
  - **User Questions**: "What can you tell me about TUI list search?", "How does Surfaces work?", "How does
    interactive_list keys work?"

- **File**: `docs/development/tui_only_refactoring.md`
  - **Content**: TUI-Only Tool Permission Refactoring
  - **Topics**: Overview, Problem Statement, Solution, Usage, Backward Compatibility
  - **User Questions**: "What can you tell me about TUI-Only Tool Permission Refactoring?", "How does Overview work?",
    "How does Problem Statement work?"

- **File**: `docs/development/terminal-program-resume.md`
  - **Content**: Terminal program resume
  - **Topics**: Adoption and existing telemetry, Lifecycle, Terminal trust, Ownership and privacy, Verification
  - **User Questions**: "What can you tell me about Terminal program resume?", "How does Adoption and existing telemetry
    work?", "How does Lifecycle work?"

- **File**: `docs/development/terminal-program-status.md`
  - **Content**: Terminal program status
  - **Topics**: Adoption and existing telemetry, Terminal pane icons (Rex/Ghostty), iTerm2 session status (OSC 21337),
    Tab progress (OSC 9;4), Lifecycle
  - **User Questions**: "What can you tell me about Terminal program status?", "How does Adoption and existing telemetry
    work?", "How does Terminal pane icons (Rex/Ghostty) work?"

- **File**: `docs/development/grep-tool-guide.md`
  - **Content**: Text Search Guide
  - **Topics**: Overview, Architecture, Basic Usage, Flag Reference, Common Patterns
  - **User Questions**: "What can you tell me about Text Search Guide?", "How does Overview work?", "How does
    Architecture work?"

- **File**: `docs/development/tool-summary-display.md`
  - **Content**: Tool Summary Display
  - **Topics**: Desktop parity, Live activity shimmer, Exec-session calls (`write_stdin` and the session readers),
    Model-visible tool output budget, Guardrails quick reference
  - **User Questions**: "What can you tell me about Tool Summary Display?", "How does Desktop parity work?", "How does
    Live activity shimmer work?"

- **File**: `docs/development/tool-execution-pipeline.md`
  - **Content**: Tool execution pipeline ownership
  - **User Questions**: "What can you tell me about Tool execution pipeline ownership?"

- **File**: `docs/development/tool-reentrancy.md`
  - **Content**: Tool reentrancy guard
  - **User Questions**: "What can you tell me about Tool reentrancy guard?"

- **File**: `docs/development/planning-provider-audit.md`
  - **Content**: Tool-free planning provider audit
  - **User Questions**: "What can you tell me about Tool-free planning provider audit?"

- **File**: `docs/development/async-performance-audit.md`
  - **Content**: VT Code Async Performance Audit
  - **Topics**: Audit Rubric, Findings (Prioritized), Implemented Batch (Runtime-Critical), Validation, Next Batch
    (Recommended)
  - **User Questions**: "What can you tell me about VT Code Async Performance Audit?", "How does Audit Rubric work?",
    "How does Findings (Prioritized) work?"

- **File**: `docs/development/command_security_model.md`
  - **Content**: VT Code Command Security Model
  - **Topics**: Additional permission normalization, Overview, Design Philosophy, Architecture, Safe Commands (Enabled
    by Default)
  - **User Questions**: "What can you tell me about VT Code Command Security Model?", "How does Additional permission
    normalization work?", "How does Overview work?"

- **File**: `docs/development/vtcode-companion.md`
  - **Content**: VT Code Companion private pilot
  - **Topics**: Local distribution milestone (2026-10-17), Local connection, ChatGPT Desktop: tool attachment and
    partial planning evidence, Optional remote transport (deferred), Task contract
  - **User Questions**: "What can you tell me about VT Code Companion private pilot?", "How does Local distribution
    milestone (2026-10-17) work?", "How does Local connection work?"

- **File**: `docs/development/vtcode-companion-submission.md`
  - **Content**: VT Code Companion submission preparation
  - **Topics**: Can this be submitted now?, Practical GitHub and GitHub Pages preparation, Observed validation on
    2026-10-17, Listing draft, Draft review cases
  - **User Questions**: "What can you tell me about VT Code Companion submission preparation?", "How does Can this be
    submitted now? work?", "How does Practical GitHub and GitHub Pages preparation work?"

- **File**: `docs/development/desktop-workspace.md`
  - **Content**: VT Code Desktop Workspace
  - **Topics**: System requirements, Download a release build, Build and launch, Runtime and session behavior, UI quick
    reference
  - **User Questions**: "What can you tell me about VT Code Desktop Workspace?", "How does System requirements work?",
    "How does Download a release build work?"

- **File**: `docs/development/execution_policy.md`
  - **Content**: VT Code Execution Policy
  - **Topics**: Summary, Auto-Allowed Commands, Tool Policies, Key Safety Features, Dangerous Operations (Blocked)
  - **User Questions**: "What can you tell me about VT Code Execution Policy?", "How does Summary work?", "How does
    Auto-Allowed Commands work?"

- **File**: `docs/development/webmcp.md`
  - **Content**: WebMCP bridge development guide
  - **Topics**: Execution explanations, Published deployments and exact origins, Boundaries, WebMCP API versus the VT
    Code bridge, Browser tool contracts and evals
  - **User Questions**: "What can you tell me about WebMCP bridge development guide?", "How does Execution explanations
    work?", "How does Published deployments and exact origins work?"

- **File**: `docs/development/grep-quick-reference.md`
  - **Content**: rg Text Search Quick Reference Card
  - **Topics**: Essential Commands, Common Search Patterns, Smart Patterns by Language, Performance Tips, Output Example
  - **User Questions**: "What can you tell me about rg Text Search Quick Reference Card?", "How does Essential Commands
    work?", "How does Common Search Patterns work?"

- **File**: `docs/development/vtcode-binary-gotchas.md`
  - **Content**: vtcode Binary Gotchas
  - **Topics**: Startup, updates, and allocation, Tool-budget and recovery contracts, WebMCP bridge boundary, Request
    assembly and planning, Startup benchmark guidance
  - **User Questions**: "What can you tell me about vtcode Binary Gotchas?", "How does Startup, updates, and allocation
    work?", "How does Tool-budget and recovery contracts work?"

### Editor Integrations

- **File**: `docs/ide/downloads.md`
  - **Content**: VT Code Downloads
  - **Topics**: What is VT Code?, Install the CLI, Support and Documentation
  - **User Questions**: "What can you tell me about VT Code Downloads?", "How does What is VT Code? work?", "How does
    Install the CLI work?"

- **File**: `docs/ide/troubleshooting.md`
  - **Content**: VT Code Troubleshooting Guide
  - **Topics**: Extension Not Working, AI Provider Not Working, Slow Performance, Configuration Issues, VS
    Code-Compatible Editors
  - **User Questions**: "What can you tell me about VT Code Troubleshooting Guide?", "How does Extension Not Working
    work?", "How does AI Provider Not Working work?"

### Getting Started & Overview

- **File**: `docs/user-guide/agent-plugins.md`
  - **Content**: Agent Plugins
  - **Topics**: What a plugin gives you, Install a plugin, Manage plugins, Use plugin skills and MCP, Example:
    vtcode-plugins
  - **User Questions**: "What can you tell me about Agent Plugins?", "How does What a plugin gives you work?", "How does
    Install a plugin work?"

- **File**: `docs/user-guide/computer-use.md`
  - **Content**: Computer Use
  - **Topics**: What it is, Enabling it, Privacy properties, Limits and troubleshooting
  - **User Questions**: "What can you tell me about Computer Use?", "How does What it is work?", "How does Enabling it
    work?"

- **File**: `docs/user-guide/exec-mode.md`
  - **Content**: Exec Mode Automation
  - **Topics**: Launching exec mode, Dry-run mode, Continuation and verification, Structured event stream, Resuming
    sessions
  - **User Questions**: "What can you tell me about Exec Mode Automation?", "How does Launching exec mode work?", "How
    does Dry-run mode work?"

- **File**: `docs/user-guide/getting-started.md`
  - **Content**: Getting Started with VT Code
  - **Topics**: What Makes VT Code Special, Enhanced Terminal Interface, Configuration, Usage Examples, Understanding
    the Agents
  - **User Questions**: "What can you tell me about Getting Started with VT Code?", "How does What Makes VT Code Special
    work?", "How does Enhanced Terminal Interface work?"

- **File**: `docs/user-guide/keyboard-shortcuts.md`
  - **Content**: Keyboard Shortcuts
  - **Topics**: Composer submit and queue, Composer line editing, Readline and word editing, Agent and mode switching,
    Overlays, palettes, and lists
  - **User Questions**: "What can you tell me about Keyboard Shortcuts?", "How does Composer submit and queue work?",
    "How does Composer line editing work?"

- **File**: `docs/loop-engineering.md`
  - **Content**: Loop Engineering in vtcode
  - **Topics**: The Five Primitives, Reconcile Flow, Configuration, Feature Flags
  - **User Questions**: "What can you tell me about Loop Engineering in vtcode?", "How does The Five Primitives work?",
    "How does Reconcile Flow work?"

- **File**: `docs/user-guide/scheduled-tasks.md`
  - **Content**: Scheduled Tasks
  - **Topics**: Session-scoped scheduling, Durable scheduling, Config and disable flags, Security model
  - **User Questions**: "What can you tell me about Scheduled Tasks?", "How does Session-scoped scheduling work?", "How
    does Durable scheduling work?"

- **File**: `docs/SECURITY.md`
  - **Content**: Security Policy
  - **Topics**: Reporting a Vulnerability, Security Best Practices for Users, Supported Versions, Security Features,
    CI/CD Security Controls
  - **User Questions**: "What can you tell me about Security Policy?", "How does Reporting a Vulnerability work?", "How
    does Security Best Practices for Users work?"

- **File**: `docs/signal_handling.md`
  - **Content**: Signal Handling Architecture
  - **Topics**: Priority Guarantees, Signal Handling Components, Interaction Loop Exit Check, Process Group Management,
    Emergency Terminal Cleanup
  - **User Questions**: "What can you tell me about Signal Handling Architecture?", "How does Priority Guarantees
    work?", "How does Signal Handling Components work?"

- **File**: `docs/user-guide/subagents.md`
  - **Content**: Subagents
  - **Topics**: Built-in primary agents, Matrix quick reference, Built-in subagents, Summary, Facts
  - **User Questions**: "What can you tell me about Subagents?", "How does Built-in primary agents work?", "How does
    Matrix quick reference work?"

- **File**: `docs/user-guide/tree-sitter-integration.md`
  - **Content**: Tree-sitter Integration
  - **Topics**: Overview, Shell Safety Parsing, Architecture, Technical Details, Configuration
  - **User Questions**: "What can you tell me about Tree-sitter Integration?", "How does Overview work?", "How does
    Shell Safety Parsing work?"

- **File**: `docs/architecture.md`
  - **Content**: VT Code Architecture Guide
  - **Topics**: Overview, Model + Harness, Core Architecture, Tool Implementations, Design Principles
  - **User Questions**: "What can you tell me about VT Code Architecture Guide?", "How does Overview work?", "How does
    Model + Harness work?"

- **File**: `docs/user-guide/vtcode-companion.md`
  - **Content**: VT Code Companion (experimental)
  - **Topics**: Current support, Install VT Code and prepare Companion, Prepare your local plugin, Install in Codex,
    First read-only workflow
  - **User Questions**: "What can you tell me about VT Code Companion (experimental)?", "How does Current support
    work?", "How does Install VT Code and prepare Companion work?"

- **File**: `docs/compatibility.md`
  - **Content**: VT Code Platform Compatibility Matrix
  - **Topics**: Quick Reference, Minimum Supported Rust Version (MSRV), Platform-Specific Features, LLM Provider
    Compatibility, Feature Flags Matrix
  - **User Questions**: "What can you tell me about VT Code Platform Compatibility Matrix?", "How does Quick Reference
    work?", "How does Minimum Supported Rust Version (MSRV) work?"

- **File**: `docs/user-guide/webmcp.md`
  - **Content**: WebMCP Browser Bridge User Guide
  - **Topics**: Execution explanations, Two integration paths, Evaluate the browser tool surface, Run the WebMCP app
    without a bridge, Connect to a real workspace
  - **User Questions**: "What can you tell me about WebMCP Browser Bridge User Guide?", "How does Execution explanations
    work?", "How does Two integration paths work?"

### Integrations & Tooling

- **File**: `docs/guides/agent-capability-composition.md`
  - **Content**: Agent Capability as a Composed System
  - **Topics**: The seven components, The three environmental constraints, The progress invariant, How the pieces
    reinforce each other
  - **User Questions**: "What can you tell me about Agent Capability as a Composed System?", "How does The seven
    components work?", "How does The three environmental constraints work?"

- **File**: `docs/guides/agent-loop-contract.md`
  - **Content**: Agent Loop Contract
  - **Topics**: Message and Event Mapping, Terminal Thread Result, Canonical event persistence, Compaction Boundary,
    Fresh Plan Execution Context
  - **User Questions**: "What can you tell me about Agent Loop Contract?", "How does Message and Event Mapping work?",
    "How does Terminal Thread Result work?"

- **File**: `docs/guides/agent-plugins.md`
  - **Content**: Agent Plugins
  - **Topics**: Directory layout, Manifest, Discovery roots, Example usage, Skills
  - **User Questions**: "What can you tell me about Agent Plugins?", "How does Directory layout work?", "How does
    Manifest work?"

- **File**: `docs/guides/cohesivity-mcp.md`
  - **Content**: Cohesivity MCP
  - **Topics**: Configure the provider, Verify and use, Troubleshooting and removal
  - **User Questions**: "What can you tell me about Cohesivity MCP?", "How does Configure the provider work?", "How does
    Verify and use work?"

- **File**: `docs/guides/status-line.md`
  - **Content**: Configuring the inline status line
  - **Topics**: Available modes, Command payload structure, Example script
  - **User Questions**: "What can you tell me about Configuring the inline status line?", "How does Available modes
    work?", "How does Command payload structure work?"

- **File**: `docs/guides/decisions-probe.md`
  - **Content**: Decisions Probe Usage Guide
  - **Topics**: What It Does, How the Decisions API Works, Eligibility, Probe Lifecycle, Enablement
  - **User Questions**: "What can you tell me about Decisions Probe Usage Guide?", "How does What It Does work?", "How
    does How the Decisions API Works work?"

- **File**: `docs/guides/eval.md`
  - **Content**: Eval framework guide
  - **Topics**: One-command usage, What `--format json` emits, Authoring suites, Measured results, Related
  - **User Questions**: "What can you tell me about Eval framework guide?", "How does One-command usage work?", "How
    does What `--format json` emits work?"

- **File**: `docs/guides/full-automation.md`
  - **Content**: Full Automation
  - **Topics**: Activation Checklist, Runtime Behaviour, Experimental Decisions Probe, Customising The Allow-List,
    Propose/Verify Sub-agent
  - **User Questions**: "What can you tell me about Full Automation?", "How does Activation Checklist work?", "How does
    Runtime Behaviour work?"

- **File**: `docs/guides/permissions.md`
  - **Content**: Granular Permissions
  - **Topics**: Agent Permission Schema, Global Rules, Classifier Review Settings, Rule Grammar, Path Matching
  - **User Questions**: "What can you tell me about Granular Permissions?", "How does Agent Permission Schema work?",
    "How does Global Rules work?"

- **File**: `docs/guides/memory-management.md`
  - **Content**: Guidance and Persistent Memory for VT Code
  - **Topics**: Authored Guidance, Persistent Memory, Interactive Controls, `/init` and Scaffolding, Recommended
    Practices
  - **User Questions**: "What can you tell me about Guidance and Persistent Memory for VT Code?", "How does Authored
    Guidance work?", "How does Persistent Memory work?"

- **File**: `docs/guides/lifecycle-hooks.md`
  - **Content**: Lifecycle Hooks
  - **Topics**: Configuration Overview, Matchers, Hook Execution Model, Event Reference, Interpreting Hook Results
  - **User Questions**: "What can you tell me about Lifecycle Hooks?", "How does Configuration Overview work?", "How
    does Matchers work?"

- **File**: `docs/guides/local-models.md`
  - **Content**: Local Models: Ollama, LM Studio & llama.cpp
  - **Topics**: Local vs Remote, Current local model catalog, Hardware & model sizing, Getting reliable results, Backend
    notes
  - **User Questions**: "What can you tell me about Local Models: Ollama, LM Studio & llama.cpp?", "How does Local vs
    Remote work?", "How does Current local model catalog work?"

- **File**: `docs/guides/mcp-integration.md`
  - **Content**: MCP Integration Guide
  - **Topics**: MCP Specification Map, Tool result boundary, Configuring MCP Providers, Security and validation,
    Allowlist Behaviour
  - **User Questions**: "What can you tell me about MCP Integration Guide?", "How does MCP Specification Map work?",
    "How does Tool result boundary work?"

- **File**: `docs/mcp/mcp_integration_guide.md`
  - **Content**: MCP Integration Guide for VT Code
  - **Topics**: Overview, Architecture, Configuration, Transport Types, Security
  - **User Questions**: "What can you tell me about MCP Integration Guide for VT Code?", "How does Overview work?", "How
    does Architecture work?"

- **File**: `docs/guides/mcp-interop.md`
  - **Content**: MCP Interop for Client and Server Maintainers
  - **Topics**: What VT Code implements, Server maintainers: register your MCP server in VT Code, Client maintainers:
    connect your MCP client to VT Code, Interop conventions VT Code follows, Where to look in the source
  - **User Questions**: "What can you tell me about MCP Interop for Client and Server Maintainers?", "How does What VT
    Code implements work?", "How does Server maintainers: register your MCP server in VT Code work?"

- **File**: `docs/guides/memcode-mcp.md`
  - **Content**: Memcode MCP
  - **Topics**: 1. Register VT Code as an OAuth client, 2. Configure the provider, 3. Sign in and verify, Recommended
    agent policy, Disconnect
  - **User Questions**: "What can you tell me about Memcode MCP?", "How does 1. Register VT Code as an OAuth client
    work?", "How does 2. Configure the provider work?"

- **File**: `docs/guides/oauth-authentication.md`
  - **Content**: OAuth Authentication Guide
  - **Topics**: Overview, Supported Providers, Security Model, CLI Usage, Token Lifecycle
  - **User Questions**: "What can you tell me about OAuth Authentication Guide?", "How does Overview work?", "How does
    Supported Providers work?"

- **File**: `docs/guides/pty-integration-testing.md`
  - **Content**: PTY Integration Testing Guide
  - **Topics**: Automated Verification, Manual TUI Walkthrough, Troubleshooting
  - **User Questions**: "What can you tell me about PTY Integration Testing Guide?", "How does Automated Verification
    work?", "How does Manual TUI Walkthrough work?"

- **File**: `docs/guides/parallel-search-mcp.md`
  - **Content**: Parallel Search MCP
  - **Topics**: Configure the provider, Verify and use, Troubleshooting and removal
  - **User Questions**: "What can you tell me about Parallel Search MCP?", "How does Configure the provider work?", "How
    does Verify and use work?"

- **File**: `docs/guides/planning-workflow.md`
  - **Content**: Planning Workflow
  - **Topics**: Overview, Bounded blocked-call recovery, Usage, Plan Output Format, Summary
  - **User Questions**: "What can you tell me about Planning Workflow?", "How does Overview work?", "How does Bounded
    blocked-call recovery work?"

- **File**: `docs/guides/responses-api-reasoning.md`
  - **Content**: Responses API & Reasoning Models
  - **Topics**: Key Concepts, VT Code configuration guidance, Reasoning item removal across requests, Example workflow,
    Taking it further
  - **User Questions**: "What can you tell me about Responses API & Reasoning Models?", "How does Key Concepts work?",
    "How does VT Code configuration guidance work?"

- **File**: `docs/guides/security.md`
  - **Content**: Security Guide
  - **Topics**: Overview, Security Architecture, Threat Model, Configuration, Best Practices
  - **User Questions**: "What can you tell me about Security Guide?", "How does Overview work?", "How does Security
    Architecture work?"

- **File**: `docs/guides/sem-mcp.md`
  - **Content**: Sem local code discovery
  - **Topics**: Setup, Try a bounded review, Execution and privacy, Troubleshooting and removal
  - **User Questions**: "What can you tell me about Sem local code discovery?", "How does Setup work?", "How does Try a
    bounded review work?"

- **File**: `docs/guides/color_guidelines.md`
  - **Content**: Terminal Color Guidelines
  - **Topics**: Standards Implemented, Configuration Reference, Light/Dark Mode Detection, Bold-is-Bright Compatibility,
    Available Themes
  - **User Questions**: "What can you tell me about Terminal Color Guidelines?", "How does Standards Implemented work?",
    "How does Configuration Reference work?"

- **File**: `docs/guides/terminal-rendering-best-practices.md`
  - **Content**: Terminal Rendering Best Practices for VT Code
  - **Topics**: Core Principle: Single Draw Per Frame, Viewport Management, Layout Computation, Rendering Widgets,
    Reflow and Text Wrapping
  - **User Questions**: "What can you tell me about Terminal Rendering Best Practices for VT Code?", "How does Core
    Principle: Single Draw Per Frame work?", "How does Viewport Management work?"

- **File**: `docs/guides/tool_registry.md`
  - **Content**: Tool Registry Guide
  - **Topics**: Registry architecture, Shell prompt profiles, Adding a new tool, Safety guidelines, Testing checklist
  - **User Questions**: "What can you tell me about Tool Registry Guide?", "How does Registry architecture work?", "How
    does Shell prompt profiles work?"

- **File**: `docs/guides/async-architecture.md`
  - **Content**: VT Code Async Architecture Guide
  - **Topics**: When Should VT Code Use Async?, Architecture: Async vs. Synchronous Paths, Key Async Patterns in VT
    Code, Anti-Patterns to Avoid, Task Extent, Error Propagation, and Cancel-Safety
  - **User Questions**: "What can you tell me about VT Code Async Architecture Guide?", "How does When Should VT Code
    Use Async? work?", "How does Architecture: Async vs. Synchronous Paths work?"

- **File**: `docs/guides/code-organization-patterns.md`
  - **Content**: VT Code Code Organization Patterns
  - **Topics**: Scope Rules, Shared Ownership Rules, FFI and Process-Handle Field Lifetimes, Background Task Lifecycle,
    Channel Boundaries
  - **User Questions**: "What can you tell me about VT Code Code Organization Patterns?", "How does Scope Rules work?",
    "How does Shared Ownership Rules work?"

- **File**: `docs/guides/hooks-guide.md`
  - **Content**: VT Code Hooks System Documentation
  - **Topics**: Overview, Configuration, Hook Events, Hook Matching, Hook Scripts
  - **User Questions**: "What can you tell me about VT Code Hooks System Documentation?", "How does Overview work?",
    "How does Configuration work?"

- **File**: `docs/guides/tui-event-handling.md`
  - **Content**: VT Code TUI Event Handling Guide
  - **Topics**: Overview, Key Implementation Details, Event Types, Configuration, Integration with VT Code
  - **User Questions**: "What can you tell me about VT Code TUI Event Handling Guide?", "How does Overview work?", "How
    does Key Implementation Details work?"

- **File**: `docs/guides/update_system.md`
  - **Content**: VT Code Update System Guide
  - **Topics**: Overview, Release Channels, Version Pinning, Configuration File, CLI Reference
  - **User Questions**: "What can you tell me about VT Code Update System Guide?", "How does Overview work?", "How does
    Release Channels work?"

- **File**: `docs/guides/user-data-directories.md`
  - **Content**: VT Code user data directories
  - **Topics**: Find the active paths, Directory categories, Environment variables, Configuration precedence, Migration
    from `~/.vtcode`
  - **User Questions**: "What can you tell me about VT Code user data directories?", "How does Find the active paths
    work?", "How does Directory categories work?"

- **File**: `docs/guides/zed-acp.md`
  - **Content**: Zed Agent Client Protocol Integration
  - **Topics**: Setup overview, Build VT Code, Configure VT Code for ACP, Manual smoke test, Register VT Code in Zed
  - **User Questions**: "What can you tell me about Zed Agent Client Protocol Integration?", "How does Setup overview
    work?", "How does Build VT Code work?"

- **File**: `docs/guides/deedpage-mcp.md`
  - **Content**: deed.page MCP
  - **Topics**: Configure the provider, Verify and use, Troubleshooting and removal
  - **User Questions**: "What can you tell me about deed.page MCP?", "How does Configure the provider work?", "How does
    Verify and use work?"

### LLM Providers & Models

- **File**: `docs/providers/atlascloud.md`
  - **Content**: Atlas Cloud Integration Guide
  - **Topics**: Quickstart, Why This Works, Model Selection Notes, Validated 50-model pool, CLI Examples
  - **User Questions**: "What can you tell me about Atlas Cloud Integration Guide?", "How does Quickstart work?", "How
    does Why This Works work?"

- **File**: `docs/providers/copilot.md`
  - **Content**: GitHub Copilot Managed Auth
  - **Topics**: What You Need, If `copilot` Is Missing, If `gh` Is Missing, Troubleshooting
  - **User Questions**: "What can you tell me about GitHub Copilot Managed Auth?", "How does What You Need work?", "How
    does If `copilot` Is Missing work?"

- **File**: `docs/providers/lmstudio.md`
  - **Content**: LM Studio Provider Guide
  - **Topics**: Setup, Configuration, Current curated models, API surfaces, Tool calling and reasoning
  - **User Questions**: "What can you tell me about LM Studio Provider Guide?", "How does Setup work?", "How does
    Configuration work?"

- **File**: `docs/providers/local-servers.md`
  - **Content**: Local Inference Servers
  - **Topics**: Supported Providers, Running Ollama, Running LM Studio, Running llama.cpp, Command Reference
  - **User Questions**: "What can you tell me about Local Inference Servers?", "How does Supported Providers work?",
    "How does Running Ollama work?"

- **File**: `docs/providers/merge-gateway.md`
  - **Content**: Merge Gateway Integration
  - **Topics**: Setup, Curated models, Configuration examples, Responses and catalog behavior, Troubleshooting
  - **User Questions**: "What can you tell me about Merge Gateway Integration?", "How does Setup work?", "How does
    Curated models work?"

- **File**: `docs/providers/merge-gateway-quick-reference.md`
  - **Content**: Merge Gateway Quick Reference
  - **Topics**: Minimal setup
  - **User Questions**: "What can you tell me about Merge Gateway Quick Reference?", "How does Minimal setup work?"

- **File**: `docs/providers/meta.md`
  - **Content**: Meta AI Integration Guide
  - **Topics**: Quickstart, Curated models, Troubleshooting
  - **User Questions**: "What can you tell me about Meta AI Integration Guide?", "How does Quickstart work?", "How does
    Curated models work?"

- **File**: `docs/providers/nvidia.md`
  - **Content**: NVIDIA NIM Provider Guide
  - **Topics**: Setup, Curated models, Reasoning and tools, References
  - **User Questions**: "What can you tell me about NVIDIA NIM Provider Guide?", "How does Setup work?", "How does
    Curated models work?"

- **File**: `docs/providers/ollama_index.md`
  - **Content**: Ollama Integration Documentation Index
  - **Topics**: Runtime modules, Verification, References
  - **User Questions**: "What can you tell me about Ollama Integration Documentation Index?", "How does Runtime modules
    work?", "How does Verification work?"

- **File**: `docs/providers/ollama.md`
  - **Content**: Ollama Provider Guide
  - **Topics**: Setup, Configuration, Current curated local models, Thinking and capability discovery, Tools and
    structured output
  - **User Questions**: "What can you tell me about Ollama Provider Guide?", "How does Setup work?", "How does
    Configuration work?"

- **File**: `docs/providers/ollama-quick-reference.md`
  - **Content**: Ollama Provider Quick Reference
  - **Topics**: Runtime surface, Endpoints, Request controls, Response fields, Verification
  - **User Questions**: "What can you tell me about Ollama Provider Quick Reference?", "How does Runtime surface work?",
    "How does Endpoints work?"

- **File**: `docs/providers/omniroute.md`
  - **Content**: OmniRoute Integration Guide
  - **Topics**: Configuration, Model Selection, Protocol Behavior, Remote and Container Setups, Troubleshooting
  - **User Questions**: "What can you tell me about OmniRoute Integration Guide?", "How does Configuration work?", "How
    does Model Selection work?"

- **File**: `docs/providers/openllm.md`
  - **Content**: OpenLLM Integration Guide
  - **Topics**: Configuration, Model Selection, Cloud Origin, Protocol Behavior, Troubleshooting
  - **User Questions**: "What can you tell me about OpenLLM Integration Guide?", "How does Configuration work?", "How
    does Model Selection work?"

- **File**: `docs/providers/openrouter.md`
  - **Content**: OpenRouter Integration Guide
  - **Topics**: Quickstart, Meta Muse models, Persisting configuration, Runtime behaviour, App attribution (opt-in)
  - **User Questions**: "What can you tell me about OpenRouter Integration Guide?", "How does Quickstart work?", "How
    does Meta Muse models work?"

- **File**: `docs/providers/provider_guides.md`
  - **Content**: Provider Guides
  - **Topics**: Provider whitelisting, Custom providers, Collapsed tool-result disclosure, Google Gemini, OpenAI
  - **User Questions**: "What can you tell me about Provider Guides?", "How does Provider whitelisting work?", "How does
    Custom providers work?"

- **File**: `docs/providers/vercel-ai-gateway.md`
  - **Content**: Vercel AI Gateway Integration
  - **Topics**: Setup, Curated models, Persisting configuration, Shared model IDs and provider precedence, Runtime
    behaviour
  - **User Questions**: "What can you tell me about Vercel AI Gateway Integration?", "How does Setup work?", "How does
    Curated models work?"

- **File**: `docs/providers/vercel-ai-gateway-quick-reference.md`
  - **Content**: Vercel AI Gateway Quick Reference
  - **User Questions**: "What can you tell me about Vercel AI Gateway Quick Reference?"

- **File**: `docs/providers/zai.md`
  - **Content**: Z.AI Provider Guide
  - **Topics**: Quickstart, Model API — GLM-5.3 Flash, Curated models, Vision-driven workflows (Flash), GLM Coding Plan
  - **User Questions**: "What can you tell me about Z.AI Provider Guide?", "How does Quickstart work?", "How does Model
    API — GLM-5.3 Flash work?"

- **File**: `docs/providers/zai-quick-reference.md`
  - **Content**: Z.AI Quick Reference
  - **User Questions**: "What can you tell me about Z.AI Quick Reference?"

- **File**: `docs/providers/llamacpp.md`
  - **Content**: llama.cpp Provider Guide
  - **Topics**: What VT Code manages, Managed startup, Authentication, Multi-model router mode, Configuration
  - **User Questions**: "What can you tell me about llama.cpp Provider Guide?", "How does What VT Code manages work?",
    "How does Managed startup work?"

- **File**: `docs/models.json`
  - **Content**: models.json Metadata
  - **Topics**: Model Specifications, Capabilities, Context Limits
  - **User Questions**: "What can you tell me about models.json Metadata?", "How does Model Specifications work?", "How
    does Capabilities work?"

### Modules & Implementation

- **File**: `docs/modules/vtcode_config_migration.md`
  - **Content**: Migrating to the `vtcode-config` Crate
  - **Topics**: Migration Checklist, Rolling Adoption Strategy, Additional Resources
  - **User Questions**: "What can you tell me about Migrating to the `vtcode-config` Crate?", "How does Migration
    Checklist work?", "How does Rolling Adoption Strategy work?"

- **File**: `docs/modules/vtcode_commons_reference.md`
  - **Content**: Reference Implementations for `vtcode-commons`
  - **Topics**: Workspace Paths, Telemetry, Error Reporting, Putting It Together
  - **User Questions**: "What can you tell me about Reference Implementations for `vtcode-commons`?", "How does
    Workspace Paths work?", "How does Telemetry work?"

- **File**: `docs/modules/vtcode_tools_policy.md`
  - **Content**: Tool Policy
  - **Topics**: vtcode-tools Policy Customization Guide (Historical)
  - **User Questions**: "What can you tell me about Tool Policy?", "How does vtcode-tools Policy Customization Guide
    (Historical) work?"

- **File**: `docs/modules/vtcode_indexer.md`
  - **Content**: VT Code Indexer
  - **Topics**: Core concepts, Customizing persistence, Snapshot hydration and unchanged-file screening, Tailoring
    traversal, End-to-end example
  - **User Questions**: "What can you tell me about VT Code Indexer?", "How does Core concepts work?", "How does
    Customizing persistence work?"

- **File**: `docs/modules/vtcode_bash_runner.md`
  - **Content**: `vtcode-bash-runner`
  - **Topics**: Core Concepts, Shell Selection and Portability, Policy Hooks, Dry-Run and Testing Example, Pure-Rust
    Execution
  - **User Questions**: "What can you tell me about `vtcode-bash-runner`?", "How does Core Concepts work?", "How does
    Shell Selection and Portability work?"

- **File**: `docs/modules/vtcode_exec_events.md`
  - **Content**: `vtcode-exec-events`
  - **Topics**: Event taxonomy, Versioning and compatibility, Feature flags, Integrating with VT Code runtimes, Examples
  - **User Questions**: "What can you tell me about `vtcode-exec-events`?", "How does Event taxonomy work?", "How does
    Versioning and compatibility work?"

- **File**: `docs/modules/vtcode_a2a.md`
  - **Content**: vtcode-a2a
  - **Topics**: Overview, Module Groups, Key Concepts, Feature Flags, Rules
  - **User Questions**: "What can you tell me about vtcode-a2a?", "How does Overview work?", "How does Module Groups
    work?"

- **File**: `docs/modules/vtcode_agent_plugins.md`
  - **Content**: vtcode-agent-plugins
  - **Topics**: Overview, Module Groups, Key Components, Runtime Integration, See Also
  - **User Questions**: "What can you tell me about vtcode-agent-plugins?", "How does Overview work?", "How does Module
    Groups work?"

- **File**: `docs/modules/vtcode_llm.md`
  - **Content**: vtcode-llm
  - **Topics**: Overview, Key Modules, Supported Providers, Architecture Notes, Dependencies
  - **User Questions**: "What can you tell me about vtcode-llm?", "How does Overview work?", "How does Key Modules
    work?"

- **File**: `docs/modules/vtcode_mcp.md`
  - **Content**: vtcode-mcp
  - **Topics**: Overview, Module Groups, Key Components, Architecture Notes, Configuration
  - **User Questions**: "What can you tell me about vtcode-mcp?", "How does Overview work?", "How does Module Groups
    work?"

- **File**: `docs/modules/vtcode_safety.md`
  - **Content**: vtcode-safety
  - **Topics**: Overview, Module Groups, Command Safety, Execution Policy, Sandboxing
  - **User Questions**: "What can you tell me about vtcode-safety?", "How does Overview work?", "How does Module Groups
    work?"

- **File**: `docs/modules/vtcode_skills.md`
  - **Content**: vtcode-skills
  - **Topics**: Overview, Key Modules, Skill Lifecycle, Architecture Notes, Dependencies
  - **User Questions**: "What can you tell me about vtcode-skills?", "How does Overview work?", "How does Key Modules
    work?"

- **File**: `docs/modules/vtcode_ui.md`
  - **Content**: vtcode-ui
  - **Topics**: Overview, Architecture, Key Components, Usage, Notes
  - **User Questions**: "What can you tell me about vtcode-ui?", "How does Overview work?", "How does Architecture
    work?"

### Other

- **File**: `docs/acp/acp_integration.md`
  - **Content**: ACP (Agent Client Protocol) Integration
  - **Topics**: VT Code Lifecycle Extensions
  - **User Questions**: "What can you tell me about ACP (Agent Client Protocol) Integration?", "How does VT Code
    Lifecycle Extensions work?"

- **File**: `docs/reference/README.md`
  - **Content**: ANSI Escape Sequences Documentation Index
  - **Topics**: WebMCP, Overview, Documents, Quick Navigation, Code Examples
  - **User Questions**: "What can you tell me about ANSI Escape Sequences Documentation Index?", "How does WebMCP
    work?", "How does Overview work?"

- **File**: `docs/reference/ansi-escape-sequences.md`
  - **Content**: ANSI Escape Sequences Reference
  - **Topics**: Sequences, General ASCII Codes, Cursor Controls, Erase Functions, Colors / Graphics Mode
  - **User Questions**: "What can you tell me about ANSI Escape Sequences Reference?", "How does Sequences work?", "How
    does General ASCII Codes work?"

- **File**: `docs/reference/ansi-in-vtcode.md`
  - **Content**: ANSI Escape Sequences in VT Code
  - **Topics**: Overview, Key Modules, ANSI Sequences Used in VT Code, PTY Output Processing, TUI Rendering
  - **User Questions**: "What can you tell me about ANSI Escape Sequences in VT Code?", "How does Overview work?", "How
    does Key Modules work?"

- **File**: `docs/reference/ansi-quick-reference.md`
  - **Content**: ANSI Quick Reference for VT Code Development
  - **Topics**: Diagnostics, Most Common Sequences, VT Code Usage Examples, Regex Patterns, Program Status Protocol
  - **User Questions**: "What can you tell me about ANSI Quick Reference for VT Code Development?", "How does
    Diagnostics work?", "How does Most Common Sequences work?"

- **File**: `docs/harness/agent_legibility_guide.md`
  - **Content**: Agent Legibility Guide
  - **Topics**: Core Rules, Examples, Why It Matters, Active Monitoring, Grounding & Uncertainty
  - **User Questions**: "What can you tell me about Agent Legibility Guide?", "How does Core Rules work?", "How does
    Examples work?"

- **File**: `docs/project/agent-platform-2027-gap-analysis.md`
  - **Content**: Agent Platform 2027: Gap Analysis and Roadmap
  - **Topics**: Summary, 1. Separation of session and conversation, 2. Agents as actors, 3. Environments and computers
    (N agents to M computers), 4. RBAC-ed filesystem and VCS
  - **User Questions**: "What can you tell me about Agent Platform 2027: Gap Analysis and Roadmap?", "How does Summary
    work?", "How does 1. Separation of session and conversation work?"

- **File**: `docs/skills/skills_guide.md`
  - **Content**: Agent Skills Guide
  - **Topics**: Discovery, Skill Structure, SKILL.md, Prompting Behavior, Activation Context
  - **User Questions**: "What can you tell me about Agent Skills Guide?", "How does Discovery work?", "How does Skill
    Structure work?"

- **File**: `docs/a2a/README.md`
  - **Content**: Agent2Agent (A2A) Protocol Support
  - **Topics**: Overview, Architecture, Usage, JSON-RPC API Reference, Error Handling
  - **User Questions**: "What can you tell me about Agent2Agent (A2A) Protocol Support?", "How does Overview work?",
    "How does Architecture work?"

- **File**: `docs/styling/anstyle-crates-research.md`
  - **Content**: Anstyle Git/LS Crates Research & Vtcode Styling Improvements
  - **Topics**: Overview, Crate Analysis, Current Vtcode Styling Architecture, Recommended Improvements, Implementation
    Priority
  - **User Questions**: "What can you tell me about Anstyle Git/LS Crates Research & Vtcode Styling Improvements?", "How
    does Overview work?", "How does Crate Analysis work?"

- **File**: `docs/harness/architectural_invariants.md`
  - **Content**: Architectural Invariants
  - **Topics**: 1. Layer Dependency Rules, 2. File Size Limits, 3. Naming Conventions, 4. Structured Logging, 5. No
    `unwrap()`
  - **User Questions**: "What can you tell me about Architectural Invariants?", "How does 1. Layer Dependency Rules
    work?", "How does 2. File Size Limits work?"

- **File**: `docs/styling/architecture.md`
  - **Content**: Architecture: Anstyle Integration in Vtcode
  - **Topics**: System Architecture Diagram, Data Flow: Style Parsing and Application, Module Dependencies, Effect
    Support Matrix, InlineTextStyle Evolution
  - **User Questions**: "What can you tell me about Architecture: Anstyle Integration in Vtcode?", "How does System
    Architecture Diagram work?", "How does Data Flow: Style Parsing and Application work?"

- **File**: `docs/examples/background-subagent-demo.md`
  - **Content**: Background Subagent Demo
  - **User Questions**: "What can you tell me about Background Subagent Demo?"

- **File**: `docs/project/code-review-action-plan.md`
  - **Content**: Code Review Action Plan
  - **Topics**: MEDIUM SEVERITY, LOW SEVERITY, STYLE / QUALITY (bulk fixes), PRIORITY ORDER
  - **User Questions**: "What can you tell me about Code Review Action Plan?", "How does MEDIUM SEVERITY work?", "How
    does LOW SEVERITY work?"

- **File**: `docs/context/context_engineering.md`
  - **Content**: Context Engineering in VT Code
  - **Topics**: Overview, Context Engineering vs Prompt Engineering, VT Code's Three Context Primitives, Accuracy
    Optimization Loop, Core Principles
  - **User Questions**: "What can you tell me about Context Engineering in VT Code?", "How does Overview work?", "How
    does Context Engineering vs Prompt Engineering work?"

- **File**: `docs/harness/core_beliefs.md`
  - **Content**: Core Beliefs
  - **Topics**: 1. Humans Steer, Agents Execute, 2. Repository as System of Record, 3. Progressive Disclosure, 4. Agent
    Legibility Over Human Aesthetics, 5. Enforce Invariants, Not Implementations
  - **User Questions**: "What can you tell me about Core Beliefs?", "How does 1. Humans Steer, Agents Execute work?",
    "How does 2. Repository as System of Record work?"

- **File**: `docs/harness/exec_plans.md`
  - **Content**: Execution Plans
  - **Topics**: Why Exec Plans?, Exec Plans vs Planning Workflow, Directory Structure, Mandatory Sections, Template
  - **User Questions**: "What can you tell me about Execution Plans?", "How does Why Exec Plans? work?", "How does Exec
    Plans vs Planning Workflow work?"

- **File**: `docs/acp/external-agents.md`
  - **Content**: External ACP Agents
  - **Topics**: Presets, Setup, Configuration, Sessions, Limitations
  - **User Questions**: "What can you tell me about External ACP Agents?", "How does Presets work?", "How does Setup
    work?"

- **File**: `docs/project/external-acp-agents-plan.md`
  - **Content**: External ACP Agents: Gemini CLI and Antigravity
  - **Topics**: 1. Decision, 2. Legal constraints (hard requirements), 3. Architecture, 4. Configuration, 5.
    Authentication
  - **User Questions**: "What can you tell me about External ACP Agents: Gemini CLI and Antigravity?", "How does 1.
    Decision work?", "How does 2. Legal constraints (hard requirements) work?"

- **File**: `docs/features/gpu_pod_manager.md`
  - **Content**: GPU Pod Manager
  - **Topics**: Overview, Commands, Behavior Notes, Testing
  - **User Questions**: "What can you tell me about GPU Pod Manager?", "How does Overview work?", "How does Commands
    work?"

- **File**: `docs/harness/index.md`
  - **Content**: Harness Engineering Knowledge Base
  - **Topics**: Purpose, File Index, Cross-References, Navigation, Maintaining Freshness
  - **User Questions**: "What can you tell me about Harness Engineering Knowledge Base?", "How does Purpose work?", "How
    does File Index work?"

- **File**: `docs/huggingface/index.md`
  - **Content**: Hugging Face Inference Providers Integrations
  - **Topics**: Featured Integrations, About This Directory, Overview, Configuration, Resources
  - **User Questions**: "What can you tell me about Hugging Face Inference Providers Integrations?", "How does Featured
    Integrations work?", "How does About This Directory work?"

- **File**: `docs/installation/README.md`
  - **Content**: Installation Guide
  - **Topics**: Quick Install, Desktop App (macOS 15+), Supported AI Providers, Troubleshooting, Uninstall
  - **User Questions**: "What can you tell me about Installation Guide?", "How does Quick Install work?", "How does
    Desktop App (macOS 15+) work?"

- **File**: `docs/installation/developers.md`
  - **Content**: Installer Development Guide
  - **Topics**: Overview, Platform Detection, Release Binaries, GitHub Releases Setup, Testing Installers
  - **User Questions**: "What can you tell me about Installer Development Guide?", "How does Overview work?", "How does
    Platform Detection work?"

- **File**: `docs/protocols/language_support.md`
  - **Content**: Language Support in VT Code
  - **Topics**: Semantic Understanding, Tree-sitter Security Parsing (Bash), Syntax Highlighting
  - **User Questions**: "What can you tell me about Language Support in VT Code?", "How does Semantic Understanding
    work?", "How does Tree-sitter Security Parsing (Bash) work?"

- **File**: `docs/installation/native_installers.md`
  - **Content**: Native Installers
  - **Topics**: macOS & Linux (Shell), Windows (PowerShell)
  - **User Questions**: "What can you tell me about Native Installers?", "How does macOS & Linux (Shell) work?", "How
    does Windows (PowerShell) work?"

- **File**: `docs/skills/native_plugin_implementation.md`
  - **Content**: Native Plugin System Implementation Summary
  - **Topics**: Overview, What Was Implemented, How to Use, Testing, Build Verification
  - **User Questions**: "What can you tell me about Native Plugin System Implementation Summary?", "How does Overview
    work?", "How does What Was Implemented work?"

- **File**: `docs/skills/native_plugin_guide.md`
  - **Content**: Native Plugin System for VT Code
  - **Topics**: Overview, What are Native Plugins?, Plugin Architecture, Plugin ABI, Creating a Plugin
  - **User Questions**: "What can you tell me about Native Plugin System for VT Code?", "How does Overview work?", "How
    does What are Native Plugins? work?"

- **File**: `docs/protocols/open_responses.md`
  - **Content**: Open Responses Specification Conformance
  - **Topics**: Conformance Overview, What is Open Responses?, Implementation Details, Conformance Levels, Response
    Object Structure
  - **User Questions**: "What can you tell me about Open Responses Specification Conformance?", "How does Conformance
    Overview work?", "How does What is Open Responses? work?"

- **File**: `docs/project/plan-loop-engineering.md`
  - **Content**: PLAN Loop Engineering
  - **Topics**: Principles, Lifecycle, Evidence-bounded replanning, Cross-references
  - **User Questions**: "What can you tell me about PLAN Loop Engineering?", "How does Principles work?", "How does
    Lifecycle work?"

- **File**: `docs/harness/prompt-architecture.md`
  - **Content**: Prompt Architecture
  - **Topics**: Cache-stable segments, Assembly order, Prompt style, Few-shot management (Section 18.3.3), Tool
    description contract (Section 18.3.4)
  - **User Questions**: "What can you tell me about Prompt Architecture?", "How does Cache-stable segments work?", "How
    does Assembly order work?"

- **File**: `docs/harness/quality_score.md`
  - **Content**: Quality Score
  - **Topics**: Snapshot, Dimensions, Scoring Method, LLM System, Tool System
  - **User Questions**: "What can you tell me about Quality Score?", "How does Snapshot work?", "How does Dimensions
    work?"

- **File**: `docs/installation/quick_reference.md`
  - **Content**: Quick Reference
  - **Topics**: Install, Desktop App (macOS 15+), Uninstall, Verify, Post-quantum TLS
  - **User Questions**: "What can you tell me about Quick Reference?", "How does Install work?", "How does Desktop App
    (macOS 15+) work?"

- **File**: `docs/styling/quick-reference.md`
  - **Content**: Quick Reference: Anstyle Crates
  - **Topics**: anstyle-git Syntax, anstyle-ls Syntax, Git Config Color Syntax, Vtcode Integration Points, Cheat Sheet:
    Common Patterns
  - **User Questions**: "What can you tell me about Quick Reference: Anstyle Crates?", "How does anstyle-git Syntax
    work?", "How does anstyle-ls Syntax work?"

- **File**: `docs/development/maintainer-notes/root.md`
  - **Content**: Root AGENTS.md maintainer notes
  - **Topics**: Purpose, Core Workflow, Rules, Build & Verification, Testing
  - **User Questions**: "What can you tell me about Root AGENTS.md maintainer notes?", "How does Purpose work?", "How
    does Core Workflow work?"

- **File**: `docs/harness/session_log_review.md`
  - **Content**: Session Log Review
  - **Topics**: 2026-11-18 | Approved-plan tracker handoff leaked bracket syntax into required verifiers, 2026-11-01 |
    Terminal plan rejection hid the draft in desktop and retry never rearmed, 2026-10-11 | Semantic operation identity
    bounds repeated preflight rejections across turns, 2026-10-11 | Per-item bracket `verify:` list terminally rejected
    a valid README plan, 2026-09-19 | Post-merge review: inspection verify allowlist tightening
  - **User Questions**: "What can you tell me about Session Log Review?", "How does 2026-11-18 | Approved-plan tracker
    handoff leaked bracket syntax into required verifiers work?", "How does 2026-11-01 | Terminal plan rejection hid the
    draft in desktop and retry never rearmed work?"

- **File**: `docs/styling/styling_integration.md`
  - **Content**: Styling Integration: anstyle-crossterm
  - **Topics**: Overview, Architecture, Components, Usage Examples, Benefits
  - **User Questions**: "What can you tell me about Styling Integration: anstyle-crossterm?", "How does Overview work?",
    "How does Architecture work?"

- **File**: `docs/styling/styling_quick_start.md`
  - **Content**: Styling Quick Start Guide
  - **Topics**: For CLI Output, For TUI Widgets, Unified Theme, Color Reference, Common Patterns
  - **User Questions**: "What can you tell me about Styling Quick Start Guide?", "How does For CLI Output work?", "How
    does For TUI Widgets work?"

- **File**: `docs/harness/tech_debt_tracker.md`
  - **Content**: Tech Debt Tracker
  - **Topics**: Priority Levels, Status Values, Debt Items, How to Add a New Item, How to Resolve an Item
  - **User Questions**: "What can you tell me about Tech Debt Tracker?", "How does Priority Levels work?", "How does
    Status Values work?"

- **File**: `docs/huggingface/vtcode.md`
  - **Content**: VT Code
  - **Topics**: Overview, Configuration, Supported Models, Features with HF Integration, Common Use Cases
  - **User Questions**: "What can you tell me about VT Code?", "How does Overview work?", "How does Configuration work?"

- **File**: `docs/environment/allowed_commands_reference.md`
  - **Content**: VT Code Allowed Commands Reference
  - **Topics**: Overview, Command Categories, Blocked Commands (Dangerous Operations), Environment Variables Preserved,
    Configuration
  - **User Questions**: "What can you tell me about VT Code Allowed Commands Reference?", "How does Overview work?",
    "How does Command Categories work?"

- **File**: `docs/styling/index.md`
  - **Content**: VT Code Styling System - Complete Documentation Index
  - **Topics**: Quick Navigation, Implementation Status, Document Guide, Quick Reference, Key Crates
  - **User Questions**: "What can you tell me about VT Code Styling System - Complete Documentation Index?", "How does
    Quick Navigation work?", "How does Implementation Status work?"

- **File**: `docs/protocols/xdg_directory_specification.md`
  - **Content**: VT Code user directories
  - **Topics**: Directory categories, Platform roots, Legacy migration and rollback, Compatibility boundaries,
    References
  - **User Questions**: "What can you tell me about VT Code user directories?", "How does Directory categories work?",
    "How does Platform roots work?"

- **File**: `docs/styling/README.md`
  - **Content**: Vtcode Styling System Documentation
  - **Topics**: Files, Quick Summary, Architecture Overview, Dependencies, Related Code Locations
  - **User Questions**: "What can you tell me about Vtcode Styling System Documentation?", "How does Files work?", "How
    does Quick Summary work?"

- **File**: `docs/reference/webmcp.md`
  - **Content**: WebMCP deployment reference
  - **Topics**: Select a deployment, Pair either published page, Origin trial and browser support, Verification
    checklist
  - **User Questions**: "What can you tell me about WebMCP deployment reference?", "How does Select a deployment work?",
    "How does Pair either published page work?"

- **File**: `docs/harness/zen_alignment.md`
  - **Content**: Zen Alignment for VT Code
  - **Topics**: Scope, Full Principle Mapping (All 19), Baseline Metrics (2026-03-03), Hard-Ceiling Metrics
    (2026-10-29), Rollout
  - **User Questions**: "What can you tell me about Zen Alignment for VT Code?", "How does Scope work?", "How does Full
    Principle Mapping (All 19) work?"

- **File**: `docs/project/roadmap.md`
  - **Content**: vtcode Development Roadmap
  - **Topics**: **Recently Completed - Major Breakthroughs**, **High Priority - SWE-bench Performance Optimization**,
    Medium Priority, Low Priority, Implementation Notes
  - **User Questions**: "What can you tell me about vtcode Development Roadmap?", "How does **Recently Completed - Major
    Breakthroughs** work?", "How does **High Priority - SWE-bench Performance Optimization** work?"

- **File**: `docs/development/maintainer-notes/vtcode-acp.md`
  - **Content**: vtcode-acp maintainer notes
  - **Topics**: Modules, Rules, Gotchas
  - **User Questions**: "What can you tell me about vtcode-acp maintainer notes?", "How does Modules work?", "How does
    Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-auth.md`
  - **Content**: vtcode-auth maintainer notes
  - **Topics**: Modules, Rules, Gotchas
  - **User Questions**: "What can you tell me about vtcode-auth maintainer notes?", "How does Modules work?", "How does
    Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-bash-runner.md`
  - **Content**: vtcode-bash-runner maintainer notes
  - **Topics**: Modules, Rules, Pipe launch, Testing, Gotchas
  - **User Questions**: "What can you tell me about vtcode-bash-runner maintainer notes?", "How does Modules work?",
    "How does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-binary.md`
  - **Content**: vtcode-binary maintainer notes
  - **Topics**: Modules (active bridge: `agent/runloop/unified/webmcp.rs`), Rules, Gotchas, External ACP agents
  - **User Questions**: "What can you tell me about vtcode-binary maintainer notes?", "How does Modules (active bridge:
    `agent/runloop/unified/webmcp.rs`) work?", "How does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-commons.md`
  - **Content**: vtcode-commons maintainer notes
  - **Topics**: Module Groups, Rules, Gotchas, Shape-only verification diagnostics
  - **User Questions**: "What can you tell me about vtcode-commons maintainer notes?", "How does Module Groups work?",
    "How does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-config.md`
  - **Content**: vtcode-config maintainer notes
  - **Topics**: Modules, Rules, Adding a Model — **OpenRouter** (code-generated): edit `ModelId`, `Provider::OpenRouter`
    match, and `docs/models.json`; the build script handles the rest. **Non-OpenRouter** (manual): add the constant,
    `ModelId` variant and match arms, defaults if needed, preset, optional resolver update, and `docs/models.json`;
    gateway providers may intentionally accept explicit catalog-missing route IDs. See `adding-llm-providers` skill for
    the checklist, Gotchas
  - **User Questions**: "What can you tell me about vtcode-config maintainer notes?", "How does Modules work?", "How
    does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-core.md`
  - **Content**: vtcode-core maintainer notes
  - **Topics**: Module map, Rules, Workflows, Gotchas, Verification failure signal
  - **User Questions**: "What can you tell me about vtcode-core maintainer notes?", "How does Module map work?", "How
    does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-desktop.md`
  - **Content**: vtcode-desktop maintainer notes
  - **Topics**: Hard rules, Best practice, Button roles, Typography & accessibility, Gotchas
  - **User Questions**: "What can you tell me about vtcode-desktop maintainer notes?", "How does Hard rules work?", "How
    does Best practice work?"

- **File**: `docs/development/maintainer-notes/vtcode-eval.md`
  - **Content**: vtcode-eval maintainer notes
  - **Topics**: Module Groups, Rules, Gotchas
  - **User Questions**: "What can you tell me about vtcode-eval maintainer notes?", "How does Module Groups work?", "How
    does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-exec-events.md`
  - **Content**: vtcode-exec-events maintainer notes
  - **Topics**: Key Types, ThreadEvent Variants, Rules, Gotchas
  - **User Questions**: "What can you tell me about vtcode-exec-events maintainer notes?", "How does Key Types work?",
    "How does ThreadEvent Variants work?"

- **File**: `docs/development/maintainer-notes/vtcode-indexer.md`
  - **Content**: vtcode-indexer maintainer notes
  - **Topics**: Key Types, Rules, Testing, Gotchas
  - **User Questions**: "What can you tell me about vtcode-indexer maintainer notes?", "How does Key Types work?", "How
    does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-llm.md`
  - **Content**: vtcode-llm maintainer notes
  - **Topics**: Key Modules, Architecture Notes, Dependencies, Coding Conventions, OpenAI-Compatible Providers
  - **User Questions**: "What can you tell me about vtcode-llm maintainer notes?", "How does Key Modules work?", "How
    does Architecture Notes work?"

- **File**: `docs/development/maintainer-notes/vtcode-memory.md`
  - **Content**: vtcode-memory maintainer notes
  - **Topics**: Conventions, Dependencies, Testing
  - **User Questions**: "What can you tell me about vtcode-memory maintainer notes?", "How does Conventions work?", "How
    does Dependencies work?"

- **File**: `docs/development/maintainer-notes/vtcode-safety.md`
  - **Content**: vtcode-safety maintainer notes
  - **Topics**: Module Groups, Rules, Gotchas
  - **User Questions**: "What can you tell me about vtcode-safety maintainer notes?", "How does Module Groups work?",
    "How does Rules work?"

- **File**: `docs/development/maintainer-notes/vtcode-ui.md`
  - **Content**: vtcode-ui maintainer notes
  - **Topics**: Modules, Rules, Gotchas, Elicitation selection, Subagent transcript viewer
  - **User Questions**: "What can you tell me about vtcode-ui maintainer notes?", "How does Modules work?", "How does
    Rules work?"

### Performance & Optimization

- **File**: `docs/benchmarks/comparison.md`
  - **Content**: Benchmark Comparison
  - **Topics**: Current Results, Planned Comparisons, Expected Performance Ranges, How to Add New Results, Analysis
    Framework
  - **User Questions**: "What can you tell me about Benchmark Comparison?", "How does Current Results work?", "How does
    Planned Comparisons work?"

- **File**: `docs/benchmarks/summary.md`
  - **Content**: Benchmark Summary
  - **Topics**: Quick Reference, Latest Results, How to Run, Visualization, Files
  - **User Questions**: "What can you tell me about Benchmark Summary?", "How does Quick Reference work?", "How does
    Latest Results work?"

- **File**: `docs/benchmarks/visualization.md`
  - **Content**: Benchmark Visualization Guide
  - **Topics**: Chart Components, Generating Charts, Chart Interpretation, Example Charts, Comparing Multiple Models
  - **User Questions**: "What can you tell me about Benchmark Visualization Guide?", "How does Chart Components work?",
    "How does Generating Charts work?"

- **File**: `docs/benchmarks/humaneval_2025-10-22.md`
  - **Content**: HumanEval Benchmark Results - October 22, 2025
  - **Topics**: Executive Summary, Configuration, Results, Methodology, Analysis
  - **User Questions**: "What can you tell me about HumanEval Benchmark Results - October 22, 2025?", "How does
    Executive Summary work?", "How does Configuration work?"

- **File**: `docs/benchmarks/README.md`
  - **Content**: VT Code Benchmarks
  - **Topics**: Overview, Next.js AI Agent Evaluations, HumanEval Benchmark, Contributing, References
  - **User Questions**: "What can you tell me about VT Code Benchmarks?", "How does Overview work?", "How does Next.js
    AI Agent Evaluations work?"

- **File**: `docs/benchmarks/performance_benchmarks.md`
  - **Content**: VT Code Performance Benchmarks
  - **Topics**: Overview, Benchmark Methodology, Performance Results, Memory Profile, Clone Operation Audit
  - **User Questions**: "What can you tell me about VT Code Performance Benchmarks?", "How does Overview work?", "How
    does Benchmark Methodology work?"

- **File**: `docs/benchmarks/benchmark_comparison.md`
  - **Content**: Which Benchmark Should You Use?
  - **Topics**: Quick Answer, Detailed Comparison, HumanEval, MBPP (Mostly Basic Python Problems), SWE-bench (Software
    Engineering Benchmark)
  - **User Questions**: "What can you tell me about Which Benchmark Should You Use??", "How does Quick Answer work?",
    "How does Detailed Comparison work?"

### Security & Safety

- **File**: `docs/security/security_documentation_index.md`
  - **Content**: Security Documentation Index
  - **Topics**: Core Documentation, Security Features by Layer, Configuration, Reporting Security Issues
  - **User Questions**: "What can you tell me about Security Documentation Index?", "How does Core Documentation work?",
    "How does Security Features by Layer work?"

- **File**: `docs/security/unsafe_inventory.md`
  - **Content**: Unsafe Code Inventory
  - **Topics**: Snapshot: 2026-08-10, Native-plugin site breakdown, Change rule
  - **User Questions**: "What can you tell me about Unsafe Code Inventory?", "How does Snapshot: 2026-08-10 work?", "How
    does Native-plugin site breakdown work?"

- **File**: `docs/security/security_model.md`
  - **Content**: VT Code Security Model
  - **Topics**: Overview, Security Architecture Diagram, Security Layers, Threat Model, Attack Scenarios
  - **User Questions**: "What can you tell me about VT Code Security Model?", "How does Overview work?", "How does
    Security Architecture Diagram work?"

- **File**: `docs/security/security_web_fetch.md`
  - **Content**: Web Fetch Security & Malicious URL Prevention
  - **Topics**: Overview, Security Layers, Error Messages, Implementation Details, Testing
  - **User Questions**: "What can you tell me about Web Fetch Security & Malicious URL Prevention?", "How does Overview
    work?", "How does Security Layers work?"

### Tools & Functionality

- **File**: `docs/tools/editor_config.md`
  - **Content**: External Editor Configuration
  - **Topics**: Overview, Configuration, Editor Detection Order, Usage Examples, Setting Your Preferred Editor
  - **User Questions**: "What can you tell me about External Editor Configuration?", "How does Overview work?", "How
    does Configuration work?"

- **File**: `docs/tools/git_command_execution.md`
  - **Content**: Git Command Execution Policy
  - **Topics**: Overview, Supported Operations, Usage Examples, Flags and Parameters, Security Model
  - **User Questions**: "What can you tell me about Git Command Execution Policy?", "How does Overview work?", "How does
    Supported Operations work?"

- **File**: `docs/tools/prompt_caching_guide.md`
  - **Content**: Prompt Caching Guide
  - **Topics**: Global Settings, Provider Overrides, Prefix Stability Rules, Usage Telemetry, Validation & Testing
  - **User Questions**: "What can you tell me about Prompt Caching Guide?", "How does Global Settings work?", "How does
    Provider Overrides work?"

- **File**: `docs/tools/tool_specs.md`
  - **Content**: VT Code Tool Specifications
  - **Topics**: Public Profiles, Default Tools, Web Research, Advanced Code Search, File Inspection
  - **User Questions**: "What can you tell me about VT Code Tool Specifications?", "How does Public Profiles work?",
    "How does Default Tools work?"

- **File**: `docs/tools/web_search.md`
  - **Content**: Web Search Tool
  - **Topics**: Usage, Output, Configuration, Guard Rails, Related Tools
  - **User Questions**: "What can you tell me about Web Search Tool?", "How does Usage work?", "How does Output work?"

### User Workflows & Commands

- **File**: `docs/user-guide/commands.md`
  - **Content**: Command Reference
  - **Topics**: Core command reference, Fast mode, Goal loop (`/goal`), Execution explanations, Headless / CI
  - **User Questions**: "What can you tell me about Command Reference?", "How does Core command reference work?", "How
    does Fast mode work?"

- **File**: `docs/user-guide/interactive-mode.md`
  - **Content**: Interactive Mode Reference
  - **Topics**: Response progress, Keyboard Shortcuts, Execution Explanations, Terminal Title, Reduced Motion
  - **User Questions**: "What can you tell me about Interactive Mode Reference?", "How does Response progress work?",
    "How does Keyboard Shortcuts work?"

## Enhanced Trigger Questions

### Core Capabilities & Features

- "What can VT Code do?"
- "What are VT Code's main features?"
- "How does VT Code compare to other AI coding tools?"
- "What makes VT Code unique?"
- "Can VT Code handle multiple programming languages?"
- "Does VT Code support real-time collaboration?"
- "How does VT Code handle large codebases efficiently?"
- "What are the different system prompt modes (minimal, lightweight, etc.)?"
- "How can I reduce token usage with tool documentation modes?"

### Workflows & Agent Behavior

- "How do I use the planning workflow?"
- "How do I use the @ symbol to reference files in my messages?"
- "How do I use the /files slash command to browse my workspace?"
- "What is the Decision Ledger and how does it help with coherence?"
- "How does the agent handle long-running conversations?"

### Security & Reliability

- "What security layers does VT Code implement?"
- "How does VT Code ensure shell command safety?"
- "What is the 5-layer security model in VT Code?"
- "How do tool policies and human-in-the-loop approvals work?"
- "How does the circuit breaker prevent cascading failures?"
- "Is my code and data safe with VT Code?"

### Integrations & Protocols

- "How do I use VT Code inside the Zed editor?"
- "What is the Agent Client Protocol (ACP) and how is it used?"
- "What is the Agent2Agent (A2A) protocol?"
- "How does VT Code conform to the Open Responses specification?"
- "How do I configure Model Context Protocol (MCP) servers?"
- "What are lifecycle hooks and how do I configure them?"

### Local Models & Providers

- "Can I use VT Code with local models via Ollama?"
- "How do I integrate VT Code with LM Studio?"
- "Which AI providers are supported (OpenAI, Anthropic, Gemini, etc.)?"
- "How do I set up OpenRouter with VT Code?"
- "How can I use Hugging Face Inference Providers?"

### Getting Started & Setup

- "How do I install VT Code?"
- "How do I get started with VT Code?"
- "How do I set up VT Code for the first time?"
- "What do I need to get started?"
- "How do I configure API keys?"
- "Which LLM provider should I choose?"
- "How do I configure VT Code for my workflow?"
- "What are the most common keyboard shortcuts?"

### Development & Maintenance

- "How do I build VT Code from source?"
- "How do I run the test suite?"
- "How do I add a new tool to VT Code?"
- "How do I debug agent behavior or tool execution?"
- "How do I run the performance benchmarks?"
- "How do I update the self-documentation map?"
- "How do I contribute to the VT Code project?"
- "What is the release process for VT Code?"
- "How do I manage multi-crate dependencies in this workspace?"

## VT Code Feature Categories

### Core Capabilities

- **Multi-LLM Provider Support**: OpenAI, Anthropic, Google, DeepSeek, xAI, OpenRouter, Moonshot AI, Ollama, LM Studio
- **Terminal Interface**: Modern TUI with mouse support, text selection, and streaming output
- **Workspace Management**: Automatic project indexing, fuzzy file discovery, and context curation
- **Tool System**: Modular, extensible tool architecture with 53+ specialized tools
- **Security**: Enterprise-grade safety with tree-sitter-bash validation, sandboxing, and policy controls
- **Agent Protocols**: Support for ACP, A2A, and Open Responses for cross-tool interoperability

## Additional Resources

### External Documentation

- **Repository**: <https://github.com/vinhnx/vtcode>
- **Crate**: <https://crates.io/crates/vtcode>
- **VS Code Extension**: Open VSX and VS Code Marketplace

---

**Note**: This enhanced documentation map is designed for VT Code's self-documentation system. When users ask questions
about VT Code itself, the system should fetch this document and use it to provide accurate, up-to-date information about
VT Code's capabilities and features.
