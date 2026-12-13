---
name: pr-code-review
description: "Review a diff for consequential bugs with evidence, then fix confirmed issues. Use when the user asks to review a PR, triage bugs, or review and fix a branch."
metadata:
  slash_alias: "/pr-code-review"
  usage: "/pr-code-review [--branch <ref>|--last-diff|--file <path>|files...]"
  category: "review"
  agent: "pr-code-review"
---

# PR Code Review

Goal: a report of confirmed defects in the target diff, each with a concrete
failure mode and reachability evidence, plus surgical root-cause fixes for the
confirmed ones. A review that finds no confirmed defects says so explicitly.

## Diff target

Parse the argument string that follows `/pr-code-review`:

- No args or `--last-diff`: `git diff HEAD~1...HEAD` (last commit) or
  `git diff` (uncommitted).
- `--branch <ref>`: `git diff <ref>...HEAD`.
- `--file <path>` or positional files: only those files.

## Acceptance criteria

- Every reported bug names `file:line`, the failure mode (panic/overflow,
  leak, logic error, silent regression, missing error path, broken invariant,
  unsound `unsafe`), and why it is reachable despite existing guards.
  Candidates that tracing shows unreachable are dropped, not reported.
- Bugs rank critical/high/medium/low by impact and likelihood.
- Each applied fix addresses the root cause in the smallest change that does,
  and is verified by a named check (test, clippy, or build) whose result is
  reported. Fixes that need a paragraph-long comment to justify a workaround
  are a signal the approach is wrong; choose a different fix or defer with a
  stated reason.
- Work is bounded: one review pass, one fix pass, one verification pass.
  Anything still open after that is listed as deferred with its blocker
  instead of looping.

## Delegation (optional)

Review inline by default. Delegate to a sub-agent with diff-only context
when the diff is large or author/reviewer separation helps; give it the diff
target, the acceptance criteria above, and the bounded-pass limit.

## Trigger Phrases

- "Review this PR"
- "Code review this diff"
- "Find bugs in this PR"
- "Review and fix this branch"
- "Run code review fix loop"
