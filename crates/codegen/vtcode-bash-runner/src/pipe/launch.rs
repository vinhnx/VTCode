//! Prepare and launch the child process behind a pipe session.
//!
//! Every launch is described once by [`PreparedLaunch`] (program, `argv[0]`,
//! arguments, the child's exact environment, cwd, stdin mode) and then started
//! by one of two launchers with identical semantics:
//!
//! - native `posix_spawn` with `POSIX_SPAWN_SETSID` (macOS, Linux glibc), whose
//!   cost does not grow with VT Code's memory;
//! - `tokio::process::Command` with `pre_exec(setsid)`, which forces
//!   `fork` + `exec`; used on other platforms and whenever the native launcher
//!   declines (see [`native_spawn::spawn`]).

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};

use anyhow::{Context, Result};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

use super::{PipeSpawnOptions, PipeStdinMode};
#[cfg(unix)]
use crate::process_group;

#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
use super::native_spawn;

/// Everything needed to start the child, independent of the launcher.
pub(super) struct PreparedLaunch {
    pub(super) program: OsString,
    #[cfg_attr(not(unix), expect(dead_code, reason = "argv[0] overrides are Unix-only"))]
    pub(super) argv0: OsString,
    pub(super) args: Vec<OsString>,
    /// The child's complete environment; nothing else is inherited.
    pub(super) env: Vec<(OsString, OsString)>,
    pub(super) cwd: PathBuf,
    pub(super) stdin_mode: PipeStdinMode,
}

impl PreparedLaunch {
    pub(super) fn from_options(opts: &PipeSpawnOptions) -> Result<Self> {
        let mut env: Vec<(OsString, OsString)> = match &opts.env {
            Some(env) => env.iter().map(|(key, value)| (key.into(), value.into())).collect(),
            None => std::env::vars_os().collect(),
        };
        // OSC 7577: pipe children (inherited or explicit env) never receive the
        // resume token, so they cannot register resume commands for this terminal.
        env.retain(|(key, _)| key != vtcode_commons::program_resume::RESUME_TOKEN_ENV);

        let program = OsString::from(&opts.program);
        let args: Vec<OsString> = opts.args.iter().map(OsString::from).collect();
        let argv0 = opts.arg0.as_ref().map_or_else(|| program.clone(), OsString::from);

        #[cfg(unix)]
        if let Some(owned) = crate::process_owner::OwnedCommand::from_environment(
            &program,
            &args,
            opts.arg0.as_deref().map(std::ffi::OsStr::new),
        )? {
            // Environment filtering remains authoritative; add only this private
            // lifetime endpoint after applying the admitted command's environment.
            let owner_key = std::ffi::OsStr::new(crate::process_owner::OWNER_SOCKET_ENV);
            env.retain(|(key, _)| key != owner_key);
            env.push((owner_key.to_owned(), owned.owner_socket.into_os_string()));
            let executable = owned.executable.into_os_string();
            return Ok(Self {
                argv0: executable.clone(),
                program: executable,
                args: owned.arguments,
                env,
                cwd: opts.cwd.clone(),
                stdin_mode: opts.stdin_mode,
            });
        }

        Ok(Self {
            program,
            argv0,
            args,
            env,
            cwd: opts.cwd.clone(),
            stdin_mode: opts.stdin_mode,
        })
    }
}

/// A launched pipe child and the parent ends of its standard streams.
pub(super) struct LaunchedChild {
    pub(super) child: PipeChild,
    pub(super) stdin: Option<ChildStdin>,
    pub(super) stdout: Option<ChildStdout>,
    pub(super) stderr: Option<ChildStderr>,
}

/// The direct child, however it was launched.
pub(super) enum PipeChild {
    Tokio(Child),
    #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
    Native(native_spawn::NativeChild),
}

impl PipeChild {
    pub(super) fn id(&self) -> Option<u32> {
        match self {
            Self::Tokio(child) => child.id(),
            #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
            Self::Native(child) => child.id(),
        }
    }

    pub(super) async fn wait(&mut self) -> io::Result<ExitStatus> {
        match self {
            Self::Tokio(child) => child.wait().await,
            #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
            Self::Native(child) => child.wait().await,
        }
    }
}

/// Start the prepared child, preferring native `posix_spawn`.
pub(super) fn launch(prepared: &PreparedLaunch) -> Result<LaunchedChild> {
    #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
    if let Some(program) = native_program(prepared)
        && let Some((child, stdio)) = native_spawn::spawn(&program, prepared).context("failed to spawn pipe process")?
    {
        return Ok(LaunchedChild {
            child: PipeChild::Native(child),
            stdin: stdio.stdin,
            stdout: Some(stdio.stdout),
            stderr: Some(stdio.stderr),
        });
    }
    launch_with_command(prepared)
}

/// The absolute executable the child would run, resolved like `execvp` with
/// the child's own `PATH` and working directory. `None` (for example a bare
/// name with no `PATH` in the child environment) keeps the `fork` launcher,
/// which resolves through `execvp` itself.
#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
fn native_program(prepared: &PreparedLaunch) -> Option<PathBuf> {
    use vtcode_commons::spawn_program::{ChildPath, resolve_spawn_program};

    let program = std::path::Path::new(&prepared.program);
    if program.is_absolute() {
        return Some(program.to_path_buf());
    }
    let child_path = ChildPath::from_exact_env(prepared.env.iter().map(|(key, value)| (key, value)));
    resolve_spawn_program(&prepared.program, child_path, Some(&prepared.cwd))
}

fn launch_with_command(prepared: &PreparedLaunch) -> Result<LaunchedChild> {
    let mut command = Command::new(&prepared.program);
    #[cfg(unix)]
    {
        let _ = command.arg0(&prepared.argv0);
        #[expect(
            unsafe_code,
            reason = "detach_from_tty only calls setsid/setpgid via safe nix wrappers to detach the child from the controlling terminal; it is a pure process-group operation with no undefined behavior"
        )]
        // SAFETY: `pre_exec` runs the closure in the forked child before `exec`,
        // so only async-signal-safe operations are permitted. `detach_from_tty`
        // calls `setsid()` (falling back to `setpgid(0, 0)` on EPERM) through safe
        // `nix` wrappers -- both are async-signal-safe POSIX calls that perform no
        // allocation, no locking, and no mutable aliasing of process memory.
        unsafe {
            let _ = command.pre_exec(process_group::detach_from_tty);
        }
    }
    let _ = command
        .args(&prepared.args)
        .current_dir(&prepared.cwd)
        .env_clear()
        .envs(prepared.env.iter().map(|(key, value)| (key, value)))
        .stdin(match prepared.stdin_mode {
            PipeStdinMode::Piped => Stdio::piped(),
            PipeStdinMode::Null => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = command.spawn().context("failed to spawn pipe process")?;
    Ok(LaunchedChild {
        stdin: child.stdin.take(),
        stdout: child.stdout.take(),
        stderr: child.stderr.take(),
        child: PipeChild::Tokio(child),
    })
}

#[cfg(all(test, any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
mod tests;
