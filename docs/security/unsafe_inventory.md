# Unsafe Code Inventory

This is the maintainer inventory for VT Code's intentional unsafe Rust and FFI boundaries. It complements the compiler
and Clippy lint families in the root `Cargo.toml` (`unsafe_code`, `undocumented_unsafe_blocks`,
`multiple_unsafe_ops_per_block`).

## Snapshot: 2026-08-10

The external audit reported 44 textual `unsafe` occurrences. That count also includes prose, diagnostics, and test
descriptions. The current source inventory below contains 39 syntactic unsafe sites: unsafe operations,
`unsafe extern "C"` ABI declarations, the two allocator link attributes, and test-only FFI callbacks.

| Source | Sites | Boundary and invariant |
| --- | ---: | --- |
| [`src/allocator.rs`](../../src/allocator.rs) | 3 | `MallocConfPtr` shares an immutable, process-lifetime byte array; the exported jemalloc symbols use the platform ABI names and are only compiled for the matching allocator/platform configuration. |
| [`crates/common/vtcode-commons/src/env_lock.rs`](../../crates/common/vtcode-commons/src/env_lock.rs) | 2 | `set_var` and `remove_var` are called only while `EnvGuard` owns the process-wide mutex, serializing all in-process environment mutation. |
| [`crates/common/vtcode-commons/src/memory.rs`](../../crates/common/vtcode-commons/src/memory.rs) | 4 | macOS Mach calls use a zeroed ABI struct, the current task port, valid output pointers, and the expected count; Linux `sysconf` receives a compile-time selector. |
| [`crates/common/vtcode-commons/src/spawn_program.rs`](../../crates/common/vtcode-commons/src/spawn_program.rs) | 1 | `faccessat(AT_EACCESS)` reads a live NUL-terminated path to check execute permission the way `execve` would while resolving a program like `execvp`. |
| [`crates/codegen/vtcode-bash-runner/src/pipe/launch.rs`](../../crates/codegen/vtcode-bash-runner/src/pipe/launch.rs) | 1 | Fallback launcher only: the Unix `pre_exec` hook calls only the async-signal-safe `nix` session/process-group wrapper before `exec`. |
| [`crates/codegen/vtcode-bash-runner/src/pipe/native_spawn.rs`](../../crates/codegen/vtcode-bash-runner/src/pipe/native_spawn.rs) | 26 | Native `posix_spawn` with `POSIX_SPAWN_SETSID` (macOS, Linux glibc) for pipe and PTY children: attribute and file-action objects are initialized before use and destroyed by RAII; `argv`/`envp`/paths are live NUL-terminated `CString`s for the call; child pipe ends are `F_DUPFD_CLOEXEC` copies above stdio; terminal mode (Linux glibc only) opens the PTY after `SETSID` (controlling terminal), resets signals, clears the mask, and closes inherited fds (`addclosefrom_np`, resolved via `dlsym` with the result cast to a typed function pointer only when non-null); an `OwnedChild` owns its PID until `waitpid` reaps it (cached status, `ECHILD` relinquishes), never signals after reaping, and `Drop` hands an unreaped PID to a reaper thread. Covered by `pipe::launch::tests` and `pty_spawn::tests`. |
| [`crates/common/vtcode-commons/src/process_exit.rs`](../../crates/common/vtcode-commons/src/process_exit.rs) | 2 | `libc::_exit` terminates a child thread without running exit handlers; the test-only `atexit` registration is a non-unwinding `extern "C"` callback whose body uses safe `std::fs::write`. |
| [`crates/codegen/vtcode-safety/src/sandboxing/mxc/launcher.rs`](../../crates/codegen/vtcode-safety/src/sandboxing/mxc/launcher.rs) | 4 | Windows only: one job object per launcher, created with default security, owned by `OwnedHandle`, given limits from a live struct of the matching type and size, and assigned a live child handle. Covered by `tests/mxc_sandbox_integration.rs`. |
| **Total** | **43** | |

## Change rule

Before adding an unsafe site:

1. Prefer a safe standard-library or crate wrapper.
2. Keep the smallest possible unsafe block and add a nearby `SAFETY:` comment stating the invariant, not merely that the
   operation is "trusted."
3. Add or update the corresponding row here.
4. Add a focused regression test for the invariant and run the relevant safety crate tests plus Clippy with
   `-D warnings`.

Unsafe code is not a substitute for command or sandbox policy; the command/sandbox boundary remains governed by `vtcode-safety` and `vtcode-bash-runner`.
