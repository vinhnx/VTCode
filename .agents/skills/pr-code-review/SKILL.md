---
name: pr-code-review
description: "Spin up a PR code review sub-agent. Ranks bugs critical/high/medium/low, eliminates false positives, writes consolidated report, applies KISS/DRY fixes (main logic only, skip tests), re-reviews after every change, loops until done. Use when the user asks to review a PR, triage bugs, or run a code review fix loop."
metadata:
  slash_alias: "/pr-code-review"
  usage: "/pr-code-review [--branch <ref>|--last-diff|--file <path>|files...]"
  category: "review"
  agent: "pr-code-review"
---

# PR Code Review

Spin up the `pr-code-review` sub-agent to perform a full PR bug review and fix loop.

## Instructions

1. Parse the user input as the argument string that follows `/pr-code-review`.
2. Resolve the diff target:
   - No args or `--last-diff`: use `git diff HEAD~1...HEAD` (last commit) or `git diff` (uncommitted).
   - `--branch <ref>`: use `git diff <ref>...HEAD`.
   - `--file <path>` or positional files: review only those files.
3. Launch the `pr-code-review` agent via the Task tool with the resolved diff target.
4. The agent will: scan -> triage -> eliminate false positives -> report -> fix loop -> re-review -> repeat.

## Adversarial Review Methodology

The reviewer is a separate context from the author and gets **only the diff** —
never the author's reasoning. Instruct the agent to:

- Assume the change is wrong until proven otherwise; enumerate concrete failure
  modes (panic/overflow, memory leak, use-after-free, double-free, logic error,
  silent regression, missing error path, broken invariant, unsound `unsafe`).
- Eliminate false positives by tracing reachability and existing guards.
- **Reject fixes that require a paragraph-long comment to justify a workaround** —
  that is a signal the code is wrong; fix the root cause instead.

This split-context adversarial loop is how large LLM-authored changes are merged
with confidence: 1 author, 2+ reviewers, reviewer sees only the diff.

## Agent Delegation

Use the Task tool to delegate to the `pr-code-review` agent:

```text
Task tool:
  subagent_type: pr-code-review
      prompt: "Adopt the adversarial reviewer mindset: you did NOT write this code, you see only the diff, and you assume the change is wrong. Enumerate concrete failure modes (panic, leak, UB, logic/regression, missing error path, unsound unsafe). Eliminate false positives by tracing reachability and guards. Reject fixes that need a paragraph-long comment to justify a workaround — fix the root cause. Rank bugs critical/high/medium/low. Write consolidated report with file:line refs. Apply KISS/DRY fixes to main logic only (skip tests). Re-review after every change. Loop until done."
```

## Trigger Phrases

- "Review this PR"
- "Code review this diff"
- "Find bugs in this PR"
- "Review and fix this branch"
- "Run code review fix loop"
