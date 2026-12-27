# Fuzzing Guide

This guide describes local fuzz testing for VT Code with `cargo-fuzz`.

## Scope

Current fuzz targets focus on security parser surfaces in `vtcode-safety` and `vtcode-commons`:

- `shell_parser`: `command_safety::shell_parser` parsing paths
- `dangerous_commands`: `command_safety::dangerous_commands` classification invariants
- `exec_policy_parser`: `exec_policy::PolicyParser` (simple/TOML/JSON)
- `exec_policy_command_validation`: `exec_policy::command_validation::validate_command`
- `unified_path_validation`: `vtcode_commons::paths::ensure_path_within_workspace_resolved` (the symlink-aware
  containment primitive composed by `tools/file_ops/path_policy.rs`)
- `untrusted_byte_streams`: the `vtcode_commons` parsers of streamed bytes from a process, terminal, or model
  (`utf8_stream::Utf8StreamDecoder`, `ansi::AnsiStripStream`, `sanitizer::StreamingSecretRedactor`, and
  `clipboard_5522::parse_read_packet`)

Stable-toolchain generative tests (no nightly required) live next to the code:

- `vtcode-diff`: `generative_small_docs_round_trip_across_algorithms_and_unified` cross-checks `Myers` vs `Patience` vs
  `Histogram` plus a unified format/parse round-trip on tiny swarmed inputs.
- `vtcode-commons`: `formatting/generative_tests.rs` checks the truncation and wrapping helpers against char-based
  oracles on swarmed ASCII + multi-byte alphabets (found a byte-vs-char overshoot in `truncate_path_middle`).

## Oracles

`no-panic` alone rarely finds logic bugs. Prefer differential oracles:

- `shell_parser`: lenient `parse_shell_commands` must equal strict `parse_shell_commands_tree_sitter` whenever the
  strict parse is non-empty; `parse_bash_lc_commands(["bash", "-lc", "--", script])` must equal
  `parse_shell_commands(script)` (`Ok -> Some`, `Err -> None`).
- `dangerous_commands`: classification is deterministic; encoded PowerShell is both dangerous and approval-gated; a
  dangerous parsed sub-command taints its `bash -c/-lc/-ilc` wrapper and unparseable inline scripts fail closed.
- `unified_path_validation`: the deepest existing ancestor of an `Ok` path must stay inside the canonicalized
  workspace root.
- `untrusted_byte_streams`: fed one byte or character at a time, each parser must return what it returns for the
  whole input in one call (`from_utf8_lossy`, `strip_ansi`, `redact_secrets`), so the result never depends on where a
  read landed. A release build aborts on the first panic, so these inputs must only ever produce output or an error.
  The redactor's bounds (a run or whitespace over 64 KiB, an open generic more than 32 look-aheads back) all lie
  beyond `MAX_INPUT_BYTES`, so equality is exact for every input the target accepts.
- `vtcode-diff`: applying hunks must reconstruct both sides across all algorithms, and `format -> from_unified` must
  preserve the applied result.

## Fuzzer-first fixes

When a pest dodges the fuzzers, treat it as a fuzzer bug first: extend the oracle or generator to catch it (plus a
minimized seed in `fuzz/corpus/<target>/`), and only then land the fix and unit test.

## Prerequisites

VT Code defaults to stable Rust. Fuzzing uses nightly explicitly.

```bash
# Install cargo-fuzz once
cargo install cargo-fuzz --locked

# Install nightly toolchain (keeps stable as default)
rustup toolchain install nightly
```

The nightly must be at least as new as the pinned stable toolchain: the fuzz crate builds the workspace crates as path
dependencies, and an older nightly's cargo rejects their manifest inheritance (`default-features = false cannot
override workspace's default-features`). If `cargo +nightly fuzz` fails that way, run `rustup update nightly` or pick
an installed dated nightly with `cargo +nightly-YYYY-MM-DD fuzz`.

## Fuzz script

`scripts/fuzz-test.sh` runs the property and unit suites. `--all` adds every `cargo-fuzz` target and `--cargo-fuzz`
runs only those. The targets are built once and run in parallel for `FUZZ_SECONDS` each (default 30), and new inputs
are not written to the tracked corpus. The script exits non-zero when any step fails. Set `FUZZ_TOOLCHAIN` when the
default `nightly` is older than the pinned toolchain:

```bash
FUZZ_TOOLCHAIN=nightly-YYYY-MM-DD ./scripts/fuzz-test.sh --all
```

## Basic Commands

Run from repository root:

```bash
# List available fuzz targets
cargo +nightly fuzz list

# Build a target
cargo +nightly fuzz build shell_parser

# Run for 60 seconds
cargo +nightly fuzz run shell_parser -- -max_total_time=60
```

Other targets:

```bash
cargo +nightly fuzz run exec_policy_parser -- -max_total_time=60
cargo +nightly fuzz run exec_policy_command_validation -- -max_total_time=60
cargo +nightly fuzz run unified_path_validation -- -max_total_time=60
cargo +nightly fuzz run untrusted_byte_streams -- -max_total_time=60
```

## Corpus and Artifacts

- Seed corpus: `fuzz/corpus/<target>/`
- Crash artifacts: `fuzz/artifacts/<target>/`
- Coverage outputs: `fuzz/coverage/<target>/`

## Reproducing a Crash

Given an artifact like `fuzz/artifacts/shell_parser/crash-...`:

```bash
cargo +nightly fuzz run shell_parser fuzz/artifacts/shell_parser/crash-...
```

## Coverage (Optional)

```bash
cargo +nightly fuzz coverage shell_parser
```

Then inspect `fuzz/coverage/shell_parser/coverage.profdata` with your preferred LLVM coverage tooling.
