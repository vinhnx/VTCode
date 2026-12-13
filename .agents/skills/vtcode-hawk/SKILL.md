---
name: vtcode-hawk
description: Run hawk analysis on the workspace to find dead public code and unnecessary visibility.
---

# vtcode-hawk

Run `./scripts/hawk.sh` (add `--deny` to fail on findings, `--fix` for safe
visibility fixes, `--json` for a report). Configuration lives in
`hawk.toml`: `[[production]]` shipped binaries, `[[feature-profile]]`
matrix, `[[override]]` intentional findings with `allow`/`expect` + reason.
The script pins the hawk release and toolchain; do not install hawk by hand.

Triage order:

1. `hawk::unnecessary_public` / `hawk::unnecessary_restricted_visibility`:
   apply the safe visibility fix now.
2. `hawk::dead_public`: remove the item, or record an `[[override]]` with
   `level = "expect"` and a reason when removal needs a follow-up.
3. Re-run `./scripts/hawk.sh` until clean.

Baseline numbers rot immediately; the script output is the current truth.
