---
name: evaluate-crate
description: Evaluate whether a Rust crate, library, or external resource is useful for the vtcode project. Use when the user shares a crate URL, article, or reference and asks "can we use this to improve vtcode".
---

# Evaluate Crate / Dependency

Use this skill when the user shares a URL to a Rust crate (crates.io, lib.rs, GitHub) or a technical article and asks
whether it could benefit the vtcode project.

## Procedure

1. **Fetch the resource.** Use `web_fetch` on the provided URL to read the crate docs, README, or article content. For
   version lists, fetch the sparse index (`https://index.crates.io/<prefix>/<crate>`) instead of the crates.io API:
   from 2027-02-01 `GET /api/v1/crates/{name}` no longer embeds versions/keywords/categories (they return `null`) and
   `GET /crates/{name}/versions` paginates at 10 per page unless the client follows `meta.next_page`.
2. **Scan the vtcode codebase.** Use `code_search` and `read_file` to check if vtcode already uses the crate, has
   similar functionality, or has a pain point the crate addresses.
3. **Evaluate relevance.** For each potential benefit, check:
   - Does vtcode already solve this? (Avoid redundant deps)
   - Is the crate maintained and well-adopted? (Check stars, last update, MSRV)
   - Does it introduce unacceptable risk? (License, dependency chain, stability)
   - Would the migration cost outweigh the benefit?
4. **Make a recommendation.** Output a structured verdict.

## Output Format

```markdown
### <Crate Name> Evaluation

**Verdict**: YES / NO / CONDITIONAL

**What it does**: <one-line summary>

**Relevance to vtcode**:
- <specific area of vtcode it could improve>
- <or: why it doesn't apply>

**Current state**: vtcode <already uses X> / <has custom Y> / <doesn't address this>

**Recommendation**: <actionable next step or explanation of why not>

**Risk**: LOW / MEDIUM / HIGH (<brief reason>)
```

## When to Use

- User pastes a crates.io, lib.rs, or GitHub URL and asks "can we use this"
- User shares an article about a Rust technique or crate
- User asks "should we use X to improve vtcode"

## Trigger Phrases

- "can we use this to improve vtcode"
- "should we use this crate"
- "what do you think about adding X"
- "can we use this [URL]"
