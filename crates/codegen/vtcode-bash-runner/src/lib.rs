#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
#![cfg_attr(
    unix,
    expect(
        unused_results,
        reason = "Unix launch code configures commands through builder APIs."
    )
)]
#![expect(
    clippy::let_underscore_must_use,
    reason = "Process wrappers intentionally detach best-effort tasks and configure commands through bounded builder APIs."
)]
//! Cross-platform command runner modeled after VT Code's original bash
//! wrapper. The crate exposes a trait-based executor so downstream
//! applications can swap the underlying process strategy (system shell,
//! pure-Rust emulation, or dry-run logging) while reusing the higher-level
//! helpers for workspace-safe filesystem manipulation.
//!
//! ## Modules
//!
//! - [`executor`] - Command execution strategies (process, dry-run, pure-rust)
//! - [`runner`] - High-level `BashRunner` for workspace-safe operations
//! - [`pipe`] - Async pipe-based process spawning with unified handles
//! - [`process`] - Process handle types for PTY and pipe backends
//! - [`process_group`] - Process group management for reliable cleanup

pub mod pipe;
pub mod process;
pub mod process_group;
#[cfg(unix)]
pub mod process_owner;

// Pipe-based process spawning (codex-rs compatible)
pub use pipe::{PipeSpawnOptions, PipeStdinMode, spawn_process_with_options as spawn_pipe_process_with_options};

// Native posix_spawn launch on a terminal device (PTY sessions without fork)
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub use pipe::native_spawn::{TerminalLaunch, spawn_in_terminal};

// portable-pty children through the native launcher where it is exact
#[cfg(feature = "portable-pty")]
pub mod pty_spawn;

// Process handle types (unified interface for PTY and pipe)
pub use process::{ChildTerminator, ProcessHandle, PtyHandle, PtyHandles, SpawnedProcess, collect_output_until_exit};

// Process group utilities
pub use process_group::{
    GracefulTerminationResult, KillSignal, graceful_kill_process_group_default,
    graceful_kill_process_group_default_async, kill_process_group, kill_process_group_by_pid,
    kill_process_group_with_signal,
};
