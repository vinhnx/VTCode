---
name: audit-module-agents
description: Audit and update per-module AGENTS.md files when making significant changes to a crate. Use after adding new modules, changing conventions, discovering gotchas, or modifying public APIs.
---

# Audit Module AGENTS.md

Use this skill after significant changes to a crate that has a per-module `AGENTS.md`.

## When to Trigger

- New module or public API added
- Convention change (new pattern, renamed module, moved code)
- Gotcha discovered (non-obvious behavior, unsafe requirement, feature flag dependency)
- Architecture change (new trait, new backend, removed module)
- Testing pattern change (new test command or harness)

## Per-Module Files

One `AGENTS.md` beside each crate's `Cargo.toml` (the binary's is
`src/AGENTS.md`). List them with `git ls-files '*AGENTS.md'`; the tree is
the truth, so no crate table lives here to rot.

## Instructions

1. Identify which crate(s) were modified.
2. Read the corresponding `AGENTS.md`.
3. Check if the change affects:
   - **Rules** — new convention or constraint
   - **Gotchas** — non-obvious behavior worth flagging
   - **Adding X workflow** — steps changed
   - **Testing** — new test command or pattern
4. If affected, edit the file. Keep it to about 30 short lines (none over 600 characters; `scripts/check_docs_links.py`
   enforces this and the root-plus-module instruction budget) and only what's
   unique to that crate; put longer contracts and incident detail in
   `docs/development/maintainer-notes/<crate>.md`, linked from the file.
5. If the change spans multiple crates, update each affected file.
6. If no `AGENTS.md` exists and the change is significant, create one using the header/section format below.

## Format

```markdown
# <crate-name>

[Root AGENTS.md](../../../AGENTS.md) | <one-line scope>   <!-- `../AGENTS.md` from `src/` -->

## <Section>

<content — bullet points, short tables, no prose>

## Gotchas

- <non-obvious constraint or behavior>
```
