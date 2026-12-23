<!-- markdownlint-disable MD013 -->

# vtcode-bash-runner maintainer notes

Detailed contracts and gotchas for `crates/codegen/vtcode-bash-runner/`, moved verbatim from its [AGENTS.md](../../../crates/codegen/vtcode-bash-runner/AGENTS.md). Read the section for the subsystem you are changing.

[Root AGENTS.md](../../../AGENTS.md) | Cross-platform command runner with workspace-safe operations.

## Modules

`executor` CommandExecutor trait + backends | `runner` BashRunner | `policy` CommandPolicy + WorkspaceGuardPolicy | `pipe` async process spawning | `process` handles and drain-preserving termination | `process_group` kill/cleanup | `process_owner` Unix native lifetime helper | `background` long-running tasks | `stream` utilities

## Rules

- `CommandExecutor` trait = primary abstraction for new backends. `CommandPolicy` trait = execution gate. `WorkspaceGuardPolicy` enforces boundaries. Preserve command shape through admission: direct argv executes without shell reconstruction; shell scripts require explicit validated syntax and never fall back from malformed argv. Feature flags: `dry-run`, `pure-rust`, `exec-events`, `serde-errors`. Every type reachable from a `serde-errors` payload must carry the same `cfg_attr` derive — a private helper field (for example `CommandForm` inside `CommandInvocation`) without it breaks `cargo check --all-features` while default-feature builds stay green. Unix `process_group` operations use safe `nix` wrappers (`Pid::from_raw`, `signal::killpg`); the pipe launcher's `posix_spawn` FFI is isolated in `pipe/native_spawn.rs` (see Pipe launch below); Windows FFI is isolated in `process_group/windows.rs` with documented ownership and RAII handles. Unsafe env mutation is centralized in `vtcode-commons::env_lock`, serialized by a process-wide mutex.

## Pipe launch

`pipe/launch.rs` describes each child once (`PreparedLaunch`: program, `argv[0]`, args, exact env, cwd, stdin) and starts it with one of two launchers that must stay behaviorally identical:

- `pipe/native_spawn.rs` (macOS, Linux glibc): `posix_spawn` with `POSIX_SPAWN_SETSID`, `addchdir_np`, and `SIGPIPE` reset plus an empty signal mask like std. The program must be absolute, resolved like `execvp` with the child's own `PATH` and cwd (`vtcode_commons::spawn_program`). On Linux `addchdir_np`/`addclosefrom_np` are found with `dlsym`, never referenced directly: the aarch64 release is cross-built against an older glibc, and a link-time reference would break that artifact.
- `tokio::process::Command` + `pre_exec(detach_from_tty)`: other platforms, and whenever the native launcher declines (`ENOEXEC` so shebang-less scripts keep `execvp`'s `/bin/sh` fallback, unresolvable bare names, no tokio signal driver, `SETSID` rejected, missing glibc file-action extension).

Why: any `pre_exec` makes std use `fork` + `exec`, whose cost grows with VT Code's address space (measured on macOS with a fragmented heap: about 11 ms per GiB, vs a flat 0.7 ms for `posix_spawn`). The same applies to `env_clear()` plus a bare program name anywhere in the workspace; build such commands with `vtcode_commons::spawn_program::command_for_spawn`. `pipe::launch::tests` pin session/group leadership, tty detachment, cwd/argv0/env exactness, stdin modes, cancellation-safe wait, reap-without-kill on drop, and the fallbacks.

PTY sessions on Linux glibc use the same module's terminal mode: `spawn_in_terminal` (exported from the crate root) starts the child with `POSIX_SPAWN_SETSID`, opens the PTY secondary on fd 0 (which makes it the controlling terminal) and dups it to 1 and 2, resets SIGCHLD/HUP/INT/QUIT/TERM/ALRM/PIPE, clears the signal mask, and closes inherited fds (`addclosefrom_np(3)` on glibc 2.34+, resolved at runtime so older cross-built binaries fall back to portable-pty), matching `portable-pty`'s `pre_exec`. `pty_spawn::spawn_in_pty` (feature `portable-pty`; used by core `PtyManager` and the desktop terminal panel) adapts `OwnedChild` to `portable_pty::Child` (kill: SIGHUP, five 50 ms checks, SIGKILL; detached killer: SIGHUP) and declines to `SlavePty::spawn_command` for the default login shell, a missing cwd, relative programs with a slash, or any native error.

macOS PTY sessions always use `portable-pty`, at the cost of its `fork`. The `open` action of macOS `posix_spawn` does not acquire a controlling terminal, so Ctrl-C, window-size signals, `/dev/tty`, and job control do not reach the child. `bash` acquires one by itself and hides the defect, and `/bin/sh` is `bash` there: probe with `dash` or `zsh`.

## Testing

`cargo nextest run -p vtcode-bash-runner` | pipe tests: `cargo nextest run -p vtcode-bash-runner -E 'binary(/pipe_tests/)'` | use `AllowAllPolicy` unless testing policy.

## Gotchas

- `BashRunner::new()` canonicalizes root — bails if missing. Authorization resolves paths freshly; never cache symlink targets across operations. OS sandboxing or bound filesystem handles remain necessary against concurrent replacement. Unsafe env mutation (`set_var`/`remove_var`) is centralized in `vtcode-commons::env_lock`, serialized by a process-wide mutex, single-threaded startup only. Pure-Rust recursive copy anchors both sides at canonical roots and rejects escaping descendant links; in-tree links keep copy-through behavior.
- PowerShell commands encode untrusted inputs as UTF-8 byte data and use literal path operations. Keep `create_parents` on the invocation so the pure-Rust executor does not infer it from script text.
- `policy` containment delegates to `vtcode_commons::paths::ensure_path_within_workspace` — `..`-traversal paths are rejected (intentionally stricter than the old `starts_with`).
- Pipe spooling opts into `SpawnedProcess::reliable_output_rx`, a bounded lossless stream; legacy broadcast subscribers must remain independent of that backpressure path.
- Pipe session termination kills the complete process group before final draining; `wait_with_output` still bounds post-exit draining even when a descendant inherits the pipe, and must never become an unbounded wait. `has_observed_exit` confirms only a successful direct-child wait, not descendant termination; `has_exited` also covers wait failures.
- Process-group cleanup treats `ESRCH` as already exited directly; do not rely on its `io::ErrorKind` mapping being `NotFound` on every host.
- Windows cleanup queries RAII-owned synchronization handles to distinguish exited processes from permission failures; capture helper output so cleanup cannot corrupt stdio protocols. Keep Windows-specific behavior in `process_group/windows.rs` and cross-check its tests when a Windows host is unavailable.
- Unix ownership wraps already-admitted argv and sandbox launchers; dispatch the native helper before agent environment hardening and threads. Fork-child watchdog paths must remain async-signal-safe and close stdio; only the watchdog signals its own pinned group. Keep command approval outside this helper. The helper closes all inherited fds above stdio before exec since ancestors may hold non-CLOEXEC descriptors; preserve that sweep and its drop-before-exec ordering.
