//! Native `posix_spawn` launch for pipe- and terminal-backed processes.
//!
//! Both kinds of child must start in a new session. Doing that with
//! `pre_exec(setsid)` (ours, or `portable-pty`'s) forces `fork` + `exec`,
//! whose cost grows with the parent's address space. `POSIX_SPAWN_SETSID`
//! performs the same `setsid` inside `posix_spawn`, so launch cost stays flat
//! as VT Code's memory grows.
//!
//! Adapted from `codex-rs/rmcp-client/src/macos_stdio.rs`
//! (<https://github.com/openai/codex>, commit
//! ea7e0714daeee7ebad9a0061ed44483a8c2a50e8, Apache-2.0, Copyright 2025 OpenAI).
//! VT Code changes: `POSIX_SPAWN_SETSID` instead of a new process group,
//! Linux glibc support, `/dev/null` stdin, a terminal mode matching
//! `portable-pty`'s child setup, an explicit working directory and
//! environment, and `Drop` reaps without killing (termination is owned by the
//! callers' process-group helpers). On Linux the optional glibc file-action
//! extensions are resolved with `dlsym`; when they are absent (older libc in
//! cross-compiled release binaries) the launcher declines and the caller uses
//! its `fork` path, so no link-time dependency on new glibc symbols is created.
#![allow(
    unsafe_code,
    reason = "posix_spawn, its attribute/file-action objects, and waitpid have no safe std or nix wrapper with POSIX_SPAWN_SETSID and addchdir"
)]

use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::ptr;

use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::signal::unix::{Signal, SignalKind, signal};

use super::launch::PreparedLaunch;
use crate::pipe::PipeStdinMode;

/// `<sys/spawn.h>` value; available since macOS 10.15, not exported by `libc`.
#[cfg(target_vendor = "apple")]
const POSIX_SPAWN_SETSID: libc::c_int = 0x0400;
#[cfg(target_os = "linux")]
const POSIX_SPAWN_SETSID: libc::c_int = libc::POSIX_SPAWN_SETSID as libc::c_int; // c_short in libc

/// Signatures of the two glibc `posix_spawn` file-action extensions that are
/// missing from the older libc used by cross-compiled release binaries.
#[cfg(target_os = "linux")]
type AddChdirFn = unsafe extern "C" fn(*mut libc::posix_spawn_file_actions_t, *const libc::c_char) -> libc::c_int;
#[cfg(target_os = "linux")]
type AddCloseFromFn = unsafe extern "C" fn(*mut libc::posix_spawn_file_actions_t, libc::c_int) -> libc::c_int;

/// Look up an optional libc symbol at runtime instead of referencing it
/// directly: a direct reference would fail to link against older libc even
/// when this launcher declines and never calls it. `None` means the running
/// libc predates the extension, so the caller must use its fallback launcher.
#[cfg(target_os = "linux")]
fn libc_symbol(name: &CStr) -> Option<*mut libc::c_void> {
    // glibc defines `RTLD_DEFAULT` as `((void *) 0)`; libc does not export the
    // constant on Linux. A null handle makes `dlsym` search the global scope.
    const RTLD_DEFAULT: *mut libc::c_void = ptr::null_mut();
    // SAFETY: `name` is a live NUL-terminated C string for the whole call.
    let symbol = unsafe { libc::dlsym(RTLD_DEFAULT, name.as_ptr()) };
    (!symbol.is_null()).then_some(symbol)
}

/// Signals `portable-pty` resets to their default disposition in PTY
/// children, plus `SIGPIPE`, which std resets for every child.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const TERMINAL_DEFAULT_SIGNALS: [libc::c_int; 7] = [
    libc::SIGCHLD,
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGALRM,
    libc::SIGPIPE,
];

/// Parent ends of a pipe child's standard streams.
pub(super) struct NativeStdio {
    pub(super) stdin: Option<ChildStdin>,
    pub(super) stdout: ChildStdout,
    pub(super) stderr: ChildStderr,
}

/// Spawn `launch` with `posix_spawn` running the absolute `program`.
///
/// Returns `Ok(None)` when this launcher cannot reproduce the `fork` path's
/// behavior, so the caller uses it instead: no signal driver for reaping,
/// `ENOEXEC` (`execvp` runs shebang-less scripts with `/bin/sh`), or a libc
/// that rejects `POSIX_SPAWN_SETSID` (glibc before 2.26).
pub(super) fn spawn(program: &Path, launch: &PreparedLaunch) -> io::Result<Option<(NativeChild, NativeStdio)>> {
    let image = CommandImage::new(program, &launch.program, &launch.args, &launch.env, &launch.cwd)?;

    // Subscribe before spawning so a child that exits immediately is not missed.
    let Ok(sigchld) = signal(SignalKind::child()) else {
        return Ok(None);
    };
    let stdin_pipe = match launch.stdin_mode {
        PipeStdinMode::Piped => Some(io::pipe()?),
        PipeStdinMode::Null => None,
    };
    let (stdout_read, stdout_write) = io::pipe()?;
    let (stderr_read, stderr_write) = io::pipe()?;
    let (stdin_child, stdin_parent) = match stdin_pipe {
        Some((read, write)) => (Some(above_stdio(read.into())?), Some(write)),
        None => (None, None),
    };
    let stdout_child = above_stdio(stdout_write.into())?;
    let stderr_child = above_stdio(stderr_write.into())?;

    let mut actions = FileActions::new()?;
    match &stdin_child {
        Some(fd) => actions.dup2(fd.as_raw_fd(), libc::STDIN_FILENO)?,
        None => actions.open(libc::STDIN_FILENO, c"/dev/null", libc::O_RDONLY)?,
    }
    actions.dup2(stdout_child.as_raw_fd(), libc::STDOUT_FILENO)?;
    actions.dup2(stderr_child.as_raw_fd(), libc::STDERR_FILENO)?;
    // Older libc has no chdir file action; decline so the caller's `fork`
    // launcher applies the working directory instead.
    if !actions.chdir(&image.cwd)? {
        return Ok(None);
    }
    let mut attrs = Attributes::new()?;
    attrs.set_signal_defaults(&[libc::SIGPIPE])?;
    // Like std (both its `posix_spawn` and `fork` paths), start with no
    // blocked signals instead of inheriting the spawning thread's mask.
    attrs.clear_signal_mask()?;
    // Honor FD_CLOEXEC like std (no POSIX_SPAWN_CLOEXEC_DEFAULT): VT Code's
    // descriptors are close-on-exec and the duplicated stdio targets are not.
    if !attrs.set_session_flags(libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETSIGMASK)? {
        return Ok(None);
    }

    let Some(pid) = image.spawn(&actions, &attrs)? else {
        return Ok(None);
    };
    // The child holds its own copies now; close the parent's child-side ends
    // so EOF propagates when the child exits.
    drop((stdin_child, stdout_child, stderr_child));

    let child = NativeChild { child: OwnedChild::new(pid), sigchld };
    let stdio = NativeStdio {
        stdin: stdin_parent
            .map(|write| ChildStdin::from_std(std::process::ChildStdin::from(OwnedFd::from(write))))
            .transpose()?,
        stdout: ChildStdout::from_std(std::process::ChildStdout::from(OwnedFd::from(stdout_read)))?,
        stderr: ChildStderr::from_std(std::process::ChildStderr::from(OwnedFd::from(stderr_read)))?,
    };
    Ok(Some((child, stdio)))
}

/// A program to run on a terminal device (the secondary side of a PTY).
///
/// Linux only. The `open` file action of macOS `posix_spawn` never acquires a
/// controlling terminal, so signals from the keyboard, resizes, and job control
/// would not reach the child.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[derive(Debug, Clone, Copy)]
pub struct TerminalLaunch<'a> {
    /// Absolute path of the executable.
    pub program: &'a Path,
    /// `argv[0]` as the program sees it.
    pub argv0: &'a OsStr,
    /// Remaining arguments.
    pub args: &'a [OsString],
    /// The child's complete environment; nothing else is inherited.
    pub env: &'a [(OsString, OsString)],
    /// Working directory.
    pub cwd: &'a Path,
    /// Terminal device that becomes the child's stdio and controlling terminal.
    pub terminal: &'a Path,
}

/// Spawn `launch` in a new session whose controlling terminal is
/// `launch.terminal`, matching `portable-pty`'s child setup without `fork`:
/// default dispositions for job-control and termination signals, an empty
/// signal mask, and no inherited descriptors besides stdio.
///
/// Returns `Ok(None)` when the native launcher declines (see the internal
/// `spawn` launcher), so the caller can use its `fork`-based launcher instead.
///
/// # Errors
/// Returns launch failures such as a missing program or terminal device.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn spawn_in_terminal(launch: &TerminalLaunch<'_>) -> io::Result<Option<OwnedChild>> {
    let image = CommandImage::new(launch.program, launch.argv0, launch.args, launch.env, launch.cwd)?;
    let terminal = c_string(launch.terminal.as_os_str())?;

    let mut actions = FileActions::new()?;
    // A session leader without a controlling terminal acquires the first
    // terminal it opens, so this open (after SETSID) attaches the PTY.
    actions.open(libc::STDIN_FILENO, &terminal, libc::O_RDWR)?;
    actions.dup2(libc::STDIN_FILENO, libc::STDOUT_FILENO)?;
    actions.dup2(libc::STDIN_FILENO, libc::STDERR_FILENO)?;
    if !actions.chdir(&image.cwd)? {
        return Ok(None);
    }
    // Without `addclosefrom_np` the child would inherit the parent's other
    // descriptors, unlike portable-pty's launcher; decline instead.
    if !actions.close_from(3)? {
        return Ok(None);
    }
    let mut attrs = Attributes::new()?;
    attrs.set_signal_defaults(&TERMINAL_DEFAULT_SIGNALS)?;
    attrs.clear_signal_mask()?;
    let flags = libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETSIGMASK;
    if !attrs.set_session_flags(flags)? {
        return Ok(None);
    }
    Ok(image.spawn(&actions, &attrs)?.map(OwnedChild::new))
}

/// A child that owns its PID until reaped, so no wait (cancelled or not) can
/// lose the exit status and no signal can reach a reused PID.
#[derive(Debug)]
pub struct OwnedChild {
    pid: Option<libc::pid_t>,
    status: Option<ExitStatus>,
}

impl OwnedChild {
    fn new(pid: libc::pid_t) -> Self {
        Self { pid: Some(pid), status: None }
    }

    /// The process ID, or `None` once reaped.
    #[must_use]
    pub(crate) fn id(&self) -> Option<u32> {
        self.pid.and_then(|pid| u32::try_from(pid).ok())
    }

    /// Poll once, caching the status and relinquishing the PID once reaped.
    /// `ECHILD` also relinquishes it so the PID is never used after reuse.
    ///
    /// # Errors
    /// Returns the `waitpid` error.
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.wait_with(libc::WNOHANG)
    }

    fn wait_with(&mut self, options: libc::c_int) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.status {
            return Ok(Some(status));
        }
        let pid = self.pid.ok_or_else(|| io::Error::from_raw_os_error(libc::ECHILD))?;
        let mut raw_status = 0;
        // SAFETY: `pid` is our unreaped child and `raw_status` is writable.
        match unsafe { libc::waitpid(pid, &mut raw_status, options) } {
            0 => Ok(None),
            -1 => {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ECHILD) {
                    self.pid = None;
                }
                Err(error)
            }
            _ => {
                self.pid = None;
                let status = ExitStatus::from_raw(raw_status);
                self.status = Some(status);
                Ok(Some(status))
            }
        }
    }
}

/// PTY sessions wait and signal synchronously; only the glibc launcher starts them.
#[cfg(all(target_os = "linux", target_env = "gnu", feature = "portable-pty"))]
impl OwnedChild {
    /// Block until the child exits.
    ///
    /// # Errors
    /// Returns the `waitpid` error.
    pub(crate) fn wait_blocking(&mut self) -> io::Result<ExitStatus> {
        loop {
            match self.wait_with(0) {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Send `signal` to the child; a no-op once it has been reaped.
    ///
    /// # Errors
    /// Returns the `kill` error, except `ESRCH` (already exited).
    pub(crate) fn signal(&self, signal: libc::c_int) -> io::Result<()> {
        let Some(pid) = self.pid else {
            return Ok(());
        };
        // SAFETY: an unreaped child keeps its PID, so it cannot have been reused.
        if unsafe { libc::kill(pid, signal) } == -1 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for OwnedChild {
    /// Reap a still-running child without killing it, like an orphaned
    /// `tokio::process::Child` without `kill_on_drop`. Reaping blocks, and drop
    /// may run during runtime shutdown, so it happens on a separate thread.
    fn drop(&mut self) {
        let _ = self.try_wait();
        let Some(pid) = self.pid.take() else {
            return;
        };
        if std::thread::Builder::new()
            .name("vtcode-child-reaper".into())
            .spawn(move || reap(pid))
            .is_err()
        {
            // Without a thread the child would become a zombie; block instead.
            reap(pid);
        }
    }
}

/// A pipe child with an async, cancellation-safe wait driven by `SIGCHLD`.
pub(super) struct NativeChild {
    child: OwnedChild,
    sigchld: Signal,
}

impl NativeChild {
    pub(super) fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// Wait for exit. Cancellation-safe: dropping the future keeps ownership
    /// here, and a later call resumes waiting.
    pub(super) async fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
            self.sigchld
                .recv()
                .await
                .ok_or_else(|| io::Error::other("SIGCHLD stream closed"))?;
        }
    }
}

/// Block until `pid` is reaped. The caller transferred exclusive ownership.
fn reap(pid: libc::pid_t) {
    loop {
        // SAFETY: the caller owns this unreaped child PID; a null status
        // pointer is permitted by `waitpid`.
        if unsafe { libc::waitpid(pid, ptr::null_mut(), 0) } != -1
            || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
        {
            return;
        }
    }
}

/// The NUL-terminated strings `posix_spawn` reads, owned for the call.
struct CommandImage {
    program: CString,
    argv: Vec<CString>,
    env: Vec<CString>,
    cwd: CString,
}

impl CommandImage {
    fn new(
        program: &Path,
        argv0: &OsStr,
        args: &[OsString],
        env: &[(OsString, OsString)],
        cwd: &Path,
    ) -> io::Result<Self> {
        Ok(Self {
            program: c_string(program.as_os_str())?,
            argv: std::iter::once(argv0)
                .chain(args.iter().map(OsString::as_os_str))
                .map(c_string)
                .collect::<io::Result<_>>()?,
            env: env
                .iter()
                .map(|(key, value)| {
                    let mut entry = Vec::with_capacity(key.len() + value.len() + 1);
                    entry.extend_from_slice(key.as_bytes());
                    entry.push(b'=');
                    entry.extend_from_slice(value.as_bytes());
                    CString::new(entry).map_err(nul_error)
                })
                .collect::<io::Result<_>>()?,
            cwd: c_string(cwd.as_os_str())?,
        })
    }

    /// Returns `Ok(None)` on `ENOEXEC`, leaving `execvp`'s shell fallback to
    /// the caller's `fork`-based launcher.
    fn spawn(&self, actions: &FileActions, attrs: &Attributes) -> io::Result<Option<libc::pid_t>> {
        let argv = null_terminated(&self.argv);
        let envp = null_terminated(&self.env);
        let mut pid: libc::pid_t = 0;
        // SAFETY: every pointer refers to a live, NUL-terminated C string or a
        // NULL-terminated array of them (`argv`, `envp`) borrowed for this call;
        // `actions` and `attrs` were initialized by their `new` constructors.
        let result = unsafe {
            libc::posix_spawn(&mut pid, self.program.as_ptr(), &actions.0, &attrs.0, argv.as_ptr(), envp.as_ptr())
        };
        if result == libc::ENOEXEC {
            return Ok(None);
        }
        cvt(result)?;
        Ok(Some(pid))
    }
}

/// Owned `posix_spawn_file_actions_t`. Moving it after `_init` is sound on the
/// supported targets: Apple's is an opaque heap pointer and glibc's struct
/// holds a heap pointer plus counters, neither self-referential.
struct FileActions(libc::posix_spawn_file_actions_t);

impl FileActions {
    fn new() -> io::Result<Self> {
        // SAFETY: zeroed storage is valid input for `_init`, which fully
        // initializes it before any other use (and `Drop` destroys it).
        let mut actions = Self(unsafe { std::mem::zeroed() });
        // SAFETY: `actions.0` is writable storage for a file-actions object.
        cvt(unsafe { libc::posix_spawn_file_actions_init(&mut actions.0) })?;
        Ok(actions)
    }

    /// `source` must stay open until the spawn call returns.
    fn dup2(&mut self, source: libc::c_int, target: libc::c_int) -> io::Result<()> {
        // SAFETY: `self.0` is initialized; descriptors are plain integers here.
        cvt(unsafe { libc::posix_spawn_file_actions_adddup2(&mut self.0, source, target) })
    }

    fn open(&mut self, target: libc::c_int, path: &CStr, flags: libc::c_int) -> io::Result<()> {
        // SAFETY: `self.0` is initialized; the action copies `path`.
        cvt(unsafe { libc::posix_spawn_file_actions_addopen(&mut self.0, target, path.as_ptr(), flags, 0) })
    }

    /// Returns `false` when libc lacks `addchdir_np` (glibc < 2.29).
    fn chdir(&mut self, directory: &CStr) -> io::Result<bool> {
        #[cfg(target_os = "linux")]
        {
            let Some(symbol) = libc_symbol(c"posix_spawn_file_actions_addchdir_np") else {
                return Ok(false);
            };
            // SAFETY: `symbol` is the address of the glibc function with this
            // signature; both are pointer-sized on supported targets.
            let add_chdir = unsafe { std::mem::transmute::<*mut libc::c_void, AddChdirFn>(symbol) };
            // SAFETY: `self.0` is initialized; the action copies `directory`.
            cvt(unsafe { add_chdir(&mut self.0, directory.as_ptr()) })?;
        }
        #[cfg(target_vendor = "apple")]
        {
            // SAFETY: `self.0` is initialized; the action copies `directory`.
            cvt(unsafe { libc::posix_spawn_file_actions_addchdir_np(&mut self.0, directory.as_ptr()) })?;
        }
        Ok(true)
    }

    /// Close every descriptor from `lowest` up in the child. Returns `false`
    /// when libc lacks `addclosefrom_np` (glibc < 2.34), which is the case in
    /// the cross image that builds the aarch64 release archive.
    #[cfg(target_os = "linux")]
    fn close_from(&mut self, lowest: libc::c_int) -> io::Result<bool> {
        let Some(symbol) = libc_symbol(c"posix_spawn_file_actions_addclosefrom_np") else {
            return Ok(false);
        };
        // SAFETY: `symbol` is the address of the glibc function with this
        // signature; both are pointer-sized on supported targets.
        let add_close_from = unsafe { std::mem::transmute::<*mut libc::c_void, AddCloseFromFn>(symbol) };
        // SAFETY: `self.0` is initialized.
        cvt(unsafe { add_close_from(&mut self.0, lowest) })?;
        Ok(true)
    }
}

impl Drop for FileActions {
    fn drop(&mut self) {
        // SAFETY: initialized by `posix_spawn_file_actions_init` in `new`.
        unsafe {
            libc::posix_spawn_file_actions_destroy(&mut self.0);
        }
    }
}

/// Owned `posix_spawnattr_t`; movable after `_init` for the same reason as
/// [`FileActions`] (Apple: opaque pointer; glibc: plain value struct).
struct Attributes(libc::posix_spawnattr_t);

impl Attributes {
    fn new() -> io::Result<Self> {
        // SAFETY: zeroed storage is valid input for `_init`, which fully
        // initializes it before any other use (and `Drop` destroys it).
        let mut attrs = Self(unsafe { std::mem::zeroed() });
        // SAFETY: `attrs.0` is writable storage for an attribute object.
        cvt(unsafe { libc::posix_spawnattr_init(&mut attrs.0) })?;
        Ok(attrs)
    }

    /// Reset `signals` to their default disposition in the child
    /// (effective with `POSIX_SPAWN_SETSIGDEF`).
    fn set_signal_defaults(&mut self, signals: &[libc::c_int]) -> io::Result<()> {
        let set = signal_set(signals)?;
        // SAFETY: `self.0` is initialized and `set` is a valid signal set.
        cvt(unsafe { libc::posix_spawnattr_setsigdefault(&mut self.0, &set) })
    }

    /// Start the child with no blocked signals (effective with
    /// `POSIX_SPAWN_SETSIGMASK`).
    fn clear_signal_mask(&mut self) -> io::Result<()> {
        let set = signal_set(&[])?;
        // SAFETY: `self.0` is initialized and `set` is a valid signal set.
        cvt(unsafe { libc::posix_spawnattr_setsigmask(&mut self.0, &set) })
    }

    /// Set `flags` plus `POSIX_SPAWN_SETSID`. Returns `false` when the libc
    /// rejects them (glibc before 2.26 has no `POSIX_SPAWN_SETSID`).
    fn set_session_flags(&mut self, flags: libc::c_int) -> io::Result<bool> {
        let flags = libc::c_short::try_from(POSIX_SPAWN_SETSID | flags)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        // SAFETY: `self.0` is initialized.
        match cvt(unsafe { libc::posix_spawnattr_setflags(&mut self.0, flags) }) {
            Ok(()) => Ok(true),
            Err(error) if error.raw_os_error() == Some(libc::EINVAL) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized by `posix_spawnattr_init` in `new`.
        unsafe {
            libc::posix_spawnattr_destroy(&mut self.0);
        }
    }
}

fn signal_set(signals: &[libc::c_int]) -> io::Result<libc::sigset_t> {
    // SAFETY: zeroed storage is valid for `sigemptyset`, which initializes it.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `set` is a writable signal set.
    cvt_errno(unsafe { libc::sigemptyset(&mut set) })?;
    for &signal in signals {
        // SAFETY: `set` was initialized by `sigemptyset`.
        cvt_errno(unsafe { libc::sigaddset(&mut set, signal) })?;
    }
    Ok(set)
}

/// Keep a child-side descriptor above 0-2 so the `dup2` actions cannot clobber
/// one another when the parent itself runs with closed standard streams. The
/// copy is close-on-exec; only the `dup2` targets survive into the child.
fn above_stdio(fd: OwnedFd) -> io::Result<OwnedFd> {
    // SAFETY: `fcntl` duplicates a live descriptor we own.
    let duplicate = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    cvt_errno(duplicate)?;
    // SAFETY: `duplicate` is a new descriptor owned by nothing else.
    Ok(unsafe { OwnedFd::from_raw_fd(duplicate) })
}

fn null_terminated(strings: &[CString]) -> Vec<*mut libc::c_char> {
    strings
        .iter()
        .map(|string| string.as_ptr().cast_mut())
        .chain(std::iter::once(ptr::null_mut()))
        .collect()
}

fn c_string(value: &OsStr) -> io::Result<CString> {
    CString::new(value.as_bytes()).map_err(nul_error)
}

fn nul_error(error: std::ffi::NulError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

/// Convert a `posix_spawn*` return value, which is an error number, not `-1`.
fn cvt(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result))
    }
}

/// Convert a syscall's `-1` sentinel using `errno`.
fn cvt_errno(result: libc::c_int) -> io::Result<()> {
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::libc_symbol;

    #[test]
    fn libc_symbol_distinguishes_present_from_missing_symbols() {
        // Asymmetric inputs: a POSIX symbol every glibc exports and a name
        // that cannot exist. A stub returning a constant would fail one side.
        assert!(libc_symbol(c"posix_spawn").is_some());
        assert!(libc_symbol(c"vtcode_missing_posix_spawn_extension").is_none());
    }
}
