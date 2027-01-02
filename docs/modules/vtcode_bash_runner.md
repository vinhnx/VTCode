# `vtcode-bash-runner`

`vtcode-bash-runner` starts child processes for VT Code and owns their lifetime. Callers decide what may run: command
policy, approval, sandboxing, and workspace containment all happen before a command reaches this crate.

## Core concepts

- **`PipeSpawnOptions`** describes one child: program, arguments, exact environment, working directory, and stdin mode.
  `spawn_pipe_process_with_options` starts it.
- **`SpawnedProcess` / `ProcessHandle`** is the one handle type for pipe and PTY children: input, output streams, exit
  status, and termination.
- **Process groups**: each child leads its own group, and termination signals the whole group so descendants do not
  survive their parent.
- **Process owner** (Unix): a small helper process that stops the children when VT Code itself goes away.

## Launch paths

On macOS and Linux glibc, pipe children start through `posix_spawn`, which avoids the cost of `fork` in a large process.
Other platforms, and the cases that the native launcher declines, use `tokio::process::Command`. Both paths behave the
same. The `portable-pty` feature adds the same launcher for PTY children on Linux.

See the [maintainer notes](../development/maintainer-notes/vtcode-bash-runner.md) for the launch contracts.
