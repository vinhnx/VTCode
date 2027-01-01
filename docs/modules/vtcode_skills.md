# vtcode-skills

Skill types, discovery, loading, and validation for VT Code.

## Overview

Provides the core skill system including skill manifests, validation, and template rendering. Integration-point modules remain in `vtcode-core`.

## Key Modules

| Module                    | Purpose                                                            |
| ------------------------- | ------------------------------------------------------------------ |
| `types.rs`                | Core types: `Skill`, `SkillManifest`, `SkillContext`, `SkillScope` |
| `manifest.rs`             | SKILL.md parsing, `SkillYaml`, template generation                 |
| `authoring.rs`            | Skill authoring, frontmatter parsing, validation                   |
| `container_validation.rs` | Container skills compatibility validation                          |
| `validation.rs`           | Skill validation rules and reports                                 |
| `enhanced_validator.rs`   | Comprehensive skill validator                                      |
| `system.rs`               | System skills embedding and installation                           |
| `locations.rs`            | Discovery depth, directory budget, and skip-list bounds            |
| `prompt_integration.rs`   | Skills prompt rendering modes                                      |

## Skill Lifecycle

1. **Discovery** — Skills are discovered from filesystem locations and embedded system skills
2. **Loading** — Skill metadata is loaded; full instructions load on demand
3. **Validation** — Skills are validated against manifest rules and compatibility checks
4. **Rendering** — Skill metadata is rendered into the system prompt
5. **Execution** — Skills are executed by the skill executor in vtcode-core

## Architecture Notes

- Partial extraction from vtcode-core; vtcode-core's `skills/mod.rs` re-exports everything from this crate
- `src/skills/assets/samples/` contains embedded system skill samples
- `SkillManifest` uses `serde-saphyr` for YAML frontmatter parsing

## Dependencies

- `vtcode-commons` — filesystem, SHA256, paths
- `vtcode-config` — skill configuration, `PromptFormat`

## Coding Conventions

- Use `anyhow::Result` for fallible operations
- Use `serde` for serialization/deserialization
- Use `tracing` for logging

## See Also

- [Skills Documentation](../skills/) — user-facing skill guides
- [Contributing](../CONTRIBUTING.md) — how to create custom skills
