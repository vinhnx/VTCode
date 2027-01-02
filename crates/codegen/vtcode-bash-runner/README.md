# vtcode-bash-runner

Process launch and lifetime helpers for VT Code.

<!-- cargo-rdme start -->

Process launch and lifetime helpers for VT Code: pipe and PTY children with one handle type, started without `fork`
where the platform allows it, and killed as a whole process group.

## Modules

- `pipe` - Async pipe-based process spawning with unified handles
- `process` - Process handle types for PTY and pipe backends
- `process_group` - Process group management for reliable cleanup
- `process_owner` - Unix helper that ties child lifetimes to their owner
- `pty_spawn` - `portable-pty` children through the native launcher (feature `portable-pty`)

<!-- cargo-rdme end -->

## Public entrypoints

| Export                                         | Description                                            |
| ---------------------------------------------- | ------------------------------------------------------ |
| `PipeSpawnOptions`, `PipeStdinMode`            | Describe one child: program, args, exact env, cwd, stdin |
| `spawn_pipe_process_with_options`              | Start the child and return a `SpawnedProcess`          |
| `ProcessHandle`, `SpawnedProcess`              | Input, output streams, exit status, and termination    |
| `collect_output_until_exit`                    | Collect output within a bounded wait                   |
| `graceful_kill_process_group_default`          | Signal the group, wait, then kill                      |

## API reference

<https://docs.rs/vtcode-bash-runner>
