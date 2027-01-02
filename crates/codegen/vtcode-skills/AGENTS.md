<!-- Compact maintainer rules retain the repository instruction line budget. -->
<!-- markdownlint-disable MD013 -->
# vtcode-skills

[Root AGENTS.md](../../../AGENTS.md) | Skill types, discovery, loading, validation. Partial extraction from vtcode-core.

## Architecture Notes

- **Partial extraction** — vtcode-core's `skills/mod.rs` re-exports this crate plus keeps local sub-modules. `src/skills/assets/samples/` has embedded samples.

## Coding Conventions

`anyhow::Result`, `serde`, `tracing`. Manifest parsing uses `serde-saphyr` for YAML frontmatter. Reference extraction excludes Markdown delimiters and external URLs, deduplicates normalized paths, and sorts diagnostics. Static regex literals live in `LazyLock`/`OnceLock` statics (CI-enforced by the `no-per-call-regex-literal` ast-grep rule); `clippy::expect_used` is crate-allowed for those infallible compile-time-constant initializers, and runtime patterns must be memoized, not recompiled per call.

## Gotchas

- `system.rs` installs only to absolute homes (relative refused) inside VT Code's own data dir; `~/.codex` is a read-only grandfather probe, never a write target; installs gate on `vtcode_config::consent`.
- Skill instructions are bounded untrusted resource content, not policy. Registry capability metadata remains authoritative, and out-of-workspace permissions require an explicit human approval token.
- `trust.rs` `render_untrusted_skill_instructions_with_context` adds `Skill directory:` + capped `<skill_resources>`; use it for activation so relative refs resolve without bulk-loading. `prompt_integration.rs` `Full` adds `[compat:]`/`[tools:]`; `Lean` stays default catalog.
