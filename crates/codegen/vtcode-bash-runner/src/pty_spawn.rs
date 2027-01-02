//! Start PTY children with native `posix_spawn` instead of `fork`.
//!
//! `portable-pty` launches every child through `pre_exec`, which forces
//! `fork` + `exec`; that cost grows with VT Code's address space (about 11 ms
//! per GiB of fragmented heap on macOS). When the launch can be reproduced
//! exactly, [`spawn_in_pty`] uses `spawn_in_terminal`
//! (new session, PTY as controlling terminal, the same signal resets, no
//! inherited descriptors). Anything else, and any native launch error, uses
//! `SlavePty::spawn_command` unchanged, so its behavior and messages remain the
//! reference. Enabled by the `portable-pty` feature; used by VT Code's agent
//! PTY sessions and the desktop terminal panel.
//!
//! macOS always uses `portable-pty`: its `posix_spawn` cannot give the child a
//! controlling terminal, without which Ctrl-C, resizes, and job control fail.

use anyhow::Result;
use portable_pty::{Child, ChildKiller, CommandBuilder, ExitStatus, PtyPair};
use std::io;
use vtcode_commons::owned_processes::OwnedProcessGroup;

/// Spawn `builder` on `pair`'s terminal, preferring the native launcher.
///
/// # Errors
/// Returns `SlavePty::spawn_command`'s error when the fallback launch fails.
pub fn spawn_in_pty(pair: &PtyPair, builder: CommandBuilder) -> Result<Box<dyn Child + Send + Sync>> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if let Some(child) = native::spawn(pair, &builder) {
        return Ok(OwnedPtyChild::new(Box::new(child)));
    }
    Ok(OwnedPtyChild::new(pair.slave.spawn_command(builder)?))
}

/// A PTY child tracked as an owned process group until it is reaped. Both
/// launchers make the child a session leader, so its pid names its group.
#[derive(Debug)]
struct OwnedPtyChild {
    /// Before the child, so an unreaped group is killed while its id is ours.
    group: Option<OwnedProcessGroup>,
    child: Box<dyn Child + Send + Sync>,
}

impl OwnedPtyChild {
    #[expect(clippy::new_ret_no_self, reason = "callers only need the portable-pty trait object")]
    fn new(child: Box<dyn Child + Send + Sync>) -> Box<dyn Child + Send + Sync> {
        let group = child.process_id().and_then(OwnedProcessGroup::register);
        Box::new(Self { group, child })
    }

    fn release_group(&mut self) {
        if let Some(group) = self.group.take() {
            group.reaped();
        }
    }
}

impl ChildKiller for OwnedPtyChild {
    fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        self.child.clone_killer()
    }
}

impl Child for OwnedPtyChild {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.release_group();
        }
        Ok(status)
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait()?;
        self.release_group();
        Ok(status)
    }

    fn process_id(&self) -> Option<u32> {
        self.child.process_id()
    }

    #[cfg(windows)]
    fn as_raw_handle(&self) -> Option<std::os::windows::io::RawHandle> {
        self.child.as_raw_handle()
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod native {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use crate::pipe::native_spawn::OwnedChild;
    use crate::{TerminalLaunch, spawn_in_terminal};
    use hashbrown::HashSet;
    use portable_pty::{Child, ChildKiller, CommandBuilder, ExitStatus, PtyPair};
    use vtcode_commons::spawn_program::{ChildPath, resolve_spawn_program};

    /// A natively spawned PTY child with `portable-pty`'s `Child` contract.
    #[derive(Debug)]
    pub(super) struct NativePtyChild(OwnedChild);

    /// Launch natively when `portable-pty`'s `as_command` result is fully
    /// reproducible from `builder`; `None` means use `spawn_command`.
    ///
    /// Not reproduced, so declined: the default login-shell program, no
    /// controlling terminal, a missing working directory (portable-pty falls
    /// back to `$HOME`), and relative programs other than bare names. A
    /// configured `umask` is not observable through `CommandBuilder` and VT Code
    /// never sets one.
    pub(super) fn spawn(pair: &PtyPair, builder: &CommandBuilder) -> Option<NativePtyChild> {
        if builder.is_default_prog() || !builder.get_controlling_tty() {
            return None;
        }
        let terminal = pair.master.tty_name()?;
        let cwd = builder.get_cwd().map(PathBuf::from).filter(|cwd| cwd.is_dir())?;
        let (program, args) = builder.get_argv().split_first()?;
        let env = exact_environment(builder)?;
        let resolved = resolve_program(program, &env, &cwd)?;

        let launch = TerminalLaunch {
            program: &resolved,
            argv0: program,
            args,
            env: &env,
            cwd: &cwd,
            terminal: &terminal,
        };
        // A native error falls back too: `spawn_command` then reports the
        // failure with portable-pty's own diagnostics.
        spawn_in_terminal(&launch).ok().flatten().map(NativePtyChild)
    }

    /// The environment `CommandBuilder::as_command` gives the child: its env
    /// map and `SHELL` unless the map sets it.
    ///
    /// `CommandBuilder` lists its entries only as UTF-8, so keys come from the
    /// parent environment plus that listing and each value is read per key
    /// (non-UTF-8 values of those keys survive). An entry outside both, such
    /// as `builder.env("WORKSPACE_DIR", <non-UTF-8 path>)` with the variable
    /// unset in VT Code, cannot be enumerated: `None` then, so the launch
    /// falls back to `spawn_command` instead of silently dropping it.
    fn exact_environment(builder: &CommandBuilder) -> Option<Vec<(OsString, OsString)>> {
        let mut keys: Vec<OsString> = std::env::vars_os().map(|(key, _)| key).collect();
        keys.extend(builder.iter_full_env_as_str().map(|(key, _)| OsString::from(key)));
        let mut seen = HashSet::with_capacity(keys.len());
        let mut unlisted = builder.clone();
        let mut env = Vec::with_capacity(keys.len() + 1);
        for key in keys {
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(value) = builder.get_env(&key) {
                env.push((key.clone(), value.to_os_string()));
            }
            unlisted.env_remove(&key);
        }
        // `env_remove` deletes the entry, so `unlisted` equals a cleared copy
        // exactly when every entry was enumerated above.
        let mut cleared = builder.clone();
        cleared.env_clear();
        if unlisted != cleared {
            return None;
        }
        if builder.get_env("SHELL").is_none() {
            env.push((OsString::from("SHELL"), OsString::from(builder.get_shell())));
        }
        Some(env)
    }

    /// Absolute programs as-is; bare names through the child's `PATH` from its
    /// working directory, like `portable-pty`'s search. Other relative forms
    /// differ between that search and `execvp`, so they are declined.
    fn resolve_program(program: &OsStr, env: &[(OsString, OsString)], cwd: &Path) -> Option<PathBuf> {
        let path = Path::new(program);
        if path.is_absolute() {
            return Some(path.to_path_buf());
        }
        if program.as_encoded_bytes().contains(&b'/') {
            return None;
        }
        resolve_spawn_program(program, ChildPath::from_exact_env(env.iter().map(|(k, v)| (k, v))), Some(cwd))
    }

    impl Child for NativePtyChild {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.0.try_wait().map(|status| status.map(Into::into))
        }

        fn wait(&mut self) -> io::Result<ExitStatus> {
            self.0.wait_blocking().map(Into::into)
        }

        fn process_id(&self) -> Option<u32> {
            self.0.id()
        }
    }

    impl ChildKiller for NativePtyChild {
        /// `portable-pty`'s contract: SIGHUP, up to five 50 ms checks for
        /// exit, then SIGKILL.
        fn kill(&mut self) -> io::Result<()> {
            self.0.signal(libc::SIGHUP)?;
            for attempt in 0..5 {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(50));
                }
                if let Ok(Some(_)) = self.0.try_wait() {
                    return Ok(());
                }
            }
            self.0.signal(libc::SIGKILL)
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(HangupKiller(self.0.id()))
        }
    }

    /// Detached killer matching `portable-pty`'s: SIGHUP to the PID.
    #[derive(Debug)]
    struct HangupKiller(Option<u32>);

    impl ChildKiller for HangupKiller {
        fn kill(&mut self) -> io::Result<()> {
            let Some(pid) = self.0.and_then(|pid| i32::try_from(pid).ok()) else {
                return Ok(());
            };
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), nix::sys::signal::Signal::SIGHUP)
                .map_err(io::Error::from)
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(Self(self.0))
        }
    }
}

#[cfg(all(test, any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
mod tests;
