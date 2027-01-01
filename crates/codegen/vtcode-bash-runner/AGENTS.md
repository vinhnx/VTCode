# vtcode-bash-runner

[Root AGENTS.md](../../../AGENTS.md) | Process launch and lifetime helpers (pipe, PTY, process groups).

## Rules

- Policy, approval, and workspace containment belong to the callers; this crate starts exactly what it is given.
- Preserve command shape: direct argv never becomes a shell string.
- Unix process groups use safe `nix` wrappers; `posix_spawn` FFI stays in `pipe/native_spawn.rs`,
  Windows FFI in `process_group/windows.rs`, both RAII. No `pre_exec` on hot spawns (forces fork).
- Env mutation goes through `vtcode-commons::env_lock`, at single-threaded startup only.

## Testing

`cargo nextest run -p vtcode-bash-runner` | pipe tests: `-E 'binary(/pipe_tests/)'`

## Gotchas

- Termination kills the whole process group before draining; `wait_with_output` stays bounded.
- `has_observed_exit` proves only the direct child exited, not its descendants.
- Treat `ESRCH` as already exited; do not rely on its `io::ErrorKind` mapping.
- `process_owner` closes inherited fds above stdio before exec; fork-child paths stay async-signal-safe.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-bash-runner.md) — read before changing a
subsystem.
