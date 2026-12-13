---
name: rust-skills
description: Rust coding rules for VT Code, enforced by clippy, rustfmt, and repo gates rather than prose. Use when writing, reviewing, or refactoring Rust code and a rule has no lint behind it.
---

# Rust rules: gates first, judgement second

The 193-rule prose corpus that used to live here restated enforced checks.
It was deleted after a blinded ablation showed the full text set did not
beat the pruned set. The executable replacements are the source of truth:

- Naming, docs, complexity, perf lints: `clippy.toml` + `[workspace.lints]`
  in the root `Cargo.toml` (run `cargo clippy --locked -- -D warnings`).
- No `unwrap`/`expect`/panic in prod: `scripts/check_no_unwrap_expect_prod.py`
  and `scripts/check_no_panic_in_result_fn.py` (zen gates in `scripts/check.sh`).
- `unsafe` needs `// SAFETY:`: `scripts/check_unsafe_docs.py`.
- Formatting: `cargo fmt` (rustfmt.toml). File/function size budgets:
  `scripts/check_rust_file_length.py` + `too-many-lines-threshold` in
  `clippy.toml`.
- Errors: `anyhow::Result` + `.with_context()` at app/binary boundaries,
  typed errors in libraries; the panic policy above enforces the floor.

Judgement with no lint behind it (keep in your head, not in prose files):
parse-don't-validate at boundaries, typestate for multi-step invariants,
sealed traits for closed extension points, and profile-before-optimizing.
When a recurring review comment names a mechanical rule, add a lint or a
gate test instead of re-adding a rule file.
