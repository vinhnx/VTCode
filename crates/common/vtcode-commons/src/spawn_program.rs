//! Build child commands that Rust's standard library can launch with
//! `posix_spawn` instead of falling back to `fork` + `exec`.
//!
//! `fork` cost grows with the parent's address space (page tables and
//! copy-on-write mappings), so a long-running, memory-heavy agent pays more for
//! every child it starts. `std::process::Command` (Rust 1.100) uses
//! `posix_spawnp` unless, among other cases:
//!
//! - the child environment changes `PATH` (`env_clear()` counts) and the
//!   program is a bare name, because `posix_spawnp` would search the parent's
//!   `PATH` instead of the child's;
//! - on Apple platforms, a relative program containing `/` is combined with
//!   `current_dir`, because of a historical `posix_spawnp` bug.
//!
//! Resolving the program to an absolute path up front, using the same search
//! `execvp` would perform in the child, keeps both cases on `posix_spawn`
//! without changing which executable runs or what `argv[0]` it sees.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The `PATH` the child process will see.
#[derive(Debug, Clone, Copy)]
pub enum ChildPath<'a> {
    /// The child inherits the parent environment's `PATH` unchanged.
    Inherited,
    /// The child environment sets `PATH` to this value.
    Set(&'a OsStr),
    /// The child environment has no `PATH` (for example `env_clear()` without
    /// re-adding it); `execvp` then uses a libc-specific default.
    Unset,
}

impl<'a> ChildPath<'a> {
    /// Describe a child whose environment is exactly `env`.
    pub fn from_exact_env<K, V>(env: impl IntoIterator<Item = (&'a K, &'a V)>) -> Self
    where
        K: AsRef<OsStr> + ?Sized + 'a,
        V: AsRef<OsStr> + ?Sized + 'a,
    {
        // The last entry wins, matching how `Command::env` applies repeated keys.
        env.into_iter()
            .filter(|(key, _)| key.as_ref() == OsStr::new("PATH"))
            .last()
            .map_or(Self::Unset, |(_, value)| Self::Set(value.as_ref()))
    }
}

/// Create a `Command` for `program` that stays on the `posix_spawn` path when
/// the program can be resolved the way the child would resolve it.
///
/// When the program is rewritten to an absolute path, `argv[0]` keeps the
/// original `program`. Otherwise the command is exactly `Command::new(program)`,
/// so launch behavior and errors are unchanged.
#[must_use]
pub fn command_for_spawn(program: &OsStr, child_path: ChildPath<'_>, cwd: Option<&Path>) -> std::process::Command {
    let Some(resolved) = resolve_spawn_program(program, child_path, cwd) else {
        return std::process::Command::new(program);
    };
    let mut command = std::process::Command::new(resolved);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = command.arg0(program);
    }
    command
}

/// Create a `cmd /C` command that runs programs only from `PATH`.
///
/// By default `cmd` looks in the current folder first, where a sandboxed
/// command could have left a program with the same name.
#[cfg(windows)]
#[must_use]
pub fn windows_shell_command(command: &str) -> std::process::Command {
    let mut shell = std::process::Command::new("cmd");
    let _ = shell.arg("/C").arg(command).env("NoDefaultCurrentDirectoryInExePath", "1");
    shell
}

/// Resolve `program` to the absolute executable path the child would run.
///
/// Returns `None` when no rewrite is needed (absolute program, inherited
/// `PATH` with a bare name), when the child's search is libc-defined (`Unset`),
/// or when no candidate exists, leaving the original behavior in place.
#[must_use]
pub fn resolve_spawn_program(program: &OsStr, child_path: ChildPath<'_>, cwd: Option<&Path>) -> Option<PathBuf> {
    if !cfg!(unix) || program.is_empty() {
        return None;
    }
    let program_path = Path::new(program);
    if program_path.is_absolute() {
        return None;
    }
    let has_separator = program.as_encoded_bytes().contains(&b'/');
    if has_separator {
        // Only the cwd case needs a rewrite; without one, std already spawns
        // relative paths with `posix_spawnp`.
        return cwd
            .and_then(|cwd| child_base_dir(Some(cwd)))
            .map(|base| base.join(program_path));
    }
    let ChildPath::Set(search_path) = child_path else {
        return None;
    };
    let base = child_base_dir(cwd)?;
    search_path_like_execvp(program, search_path, &base)
}

/// The child's absolute working directory: `cwd` applies relative to the
/// parent's current directory, exactly as `chdir` in the child would.
fn child_base_dir(cwd: Option<&Path>) -> Option<PathBuf> {
    match cwd {
        Some(cwd) if cwd.is_absolute() => Some(cwd.to_path_buf()),
        Some(cwd) => std::env::current_dir().ok().map(|current| current.join(cwd)),
        None => std::env::current_dir().ok(),
    }
}

/// Mirror `execvp`: try each `PATH` entry in order (an empty entry means the
/// current directory, relative entries are relative to it, no `~` expansion)
/// and take the first regular file this process may execute.
fn search_path_like_execvp(program: &OsStr, search_path: &OsStr, base: &Path) -> Option<PathBuf> {
    std::env::split_paths(search_path)
        .map(|entry| {
            if entry.as_os_str().is_empty() {
                base.join(program)
            } else {
                base.join(entry).join(program)
            }
        })
        .find(|candidate| is_executable_file(candidate))
}

/// A regular file this process may execute. Permission is checked like
/// `execve` does (effective IDs, owner/group/other classes), not by "any
/// execute bit", so a candidate `execvp` would skip with `EACCES` is skipped
/// here too instead of being chosen and then failing to launch.
#[cfg(unix)]
#[expect(unsafe_code, reason = "faccessat has no safe std wrapper")]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    if !std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return false;
    }
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a live NUL-terminated string for the duration of the
    // call; `faccessat` only reads it and writes nothing.
    unsafe { libc::faccessat(libc::AT_FDCWD, c_path.as_ptr(), libc::X_OK, libc::AT_EACCESS) == 0 }
}

#[cfg(not(unix))]
fn is_executable_file(_path: &Path) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests {
    #[test]
    fn shell_command_does_not_run_a_program_from_the_current_folder() {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::write(folder.path().join("vtcode-planted.cmd"), "@echo ran> ran.txt").expect("program");

        let output = super::windows_shell_command("vtcode-planted")
            .current_dir(folder.path())
            .output()
            .expect("cmd");
        assert!(!output.status.success());
        assert!(!folder.path().join("ran.txt").exists());
    }
}
