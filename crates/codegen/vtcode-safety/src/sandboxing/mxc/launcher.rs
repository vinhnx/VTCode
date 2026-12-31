//! The Windows half: resolving a launch and running a command in MXC.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use parking_lot::Mutex;
use vtcode_commons::paths::canonicalize;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::super::manager::SandboxTransformError;
use super::super::policy::SandboxPolicy;
use super::{BIN_DIR_ENV, MxcLaunch, find_executable, require_supported_tier, unexposed_program, writable_roots};

const REQUEST_ENV: &str = "MXC_CONFIG_BASE64";
/// Windows' limit for one environment variable, without its terminator.
const MAX_REQUEST_CHARS: usize = 32_766;
/// The exit code of `wxc-exec.exe` when it cannot run the command.
const MXC_ERROR: i32 = -1;
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Resolve how to run a command under `policy`, or why it cannot run. Also
/// returns the VT Code executable, which serves as the launcher.
pub(in crate::sandboxing) fn resolve(
    policy: &SandboxPolicy,
    cwd: &Path,
) -> Result<(PathBuf, MxcLaunch), SandboxTransformError> {
    // Both programs run outside the sandbox, and commands run in `cwd` even
    // when this policy does not let them write to it.
    let mut exposed = writable_roots(policy, cwd);
    exposed.extend(canonicalize(cwd).ok());
    let vtcode = std::env::current_exe().map_err(|_error| SandboxTransformError::MissingSandboxExecutable)?;
    let vtcode = unexposed_program(&vtcode, &exposed)?;
    // Commands can be granted the temporary folder.
    exposed.extend(canonicalize(std::env::temp_dir()).ok());
    let executable = find_executable(std::env::var_os(BIN_DIR_ENV).as_deref(), &exposed)?;

    let launch = MxcLaunch::new(executable, policy, cwd)?;
    ensure_supported(&launch.executable)?;
    Ok((vtcode, launch))
}

/// Probe Windows once per process and executable. Failures are not remembered,
/// so installing an update or MXC does not need a restart.
fn ensure_supported(executable: &Path) -> Result<(), SandboxTransformError> {
    static SUPPORTED: Mutex<Option<PathBuf>> = Mutex::new(None);
    if SUPPORTED.lock().as_deref() == Some(executable) {
        return Ok(());
    }
    let output = probe(executable)
        .map_err(|error| SandboxTransformError::CreationFailed(format!("the MXC probe failed: {error}")))?;
    require_supported_tier(&output)?;
    *SUPPORTED.lock() = Some(executable.to_path_buf());
    Ok(())
}

fn probe(executable: &Path) -> io::Result<Vec<u8>> {
    let mut child = Command::new(executable)
        .arg("--probe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    // The output is far smaller than a pipe buffer, so it is read at the end.
    let deadline = Instant::now() + PROBE_TIMEOUT;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            child.kill()?;
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(PROBE_POLL_INTERVAL);
    }
    Ok(child.wait_with_output()?.stdout)
}

/// Run `command` in MXC with this process's environment, working directory and
/// standard streams, and return its exit code.
///
/// # Errors
///
/// Returns an error, without having run the command, when any part of the
/// sandbox cannot be set up.
pub fn run_in_mxc(launch: &MxcLaunch, command: &[String]) -> Result<i32> {
    let cwd = std::env::current_dir().context("resolve the working directory")?;
    let _held_folders = launch
        .held_folders
        .iter()
        .map(|folder| hold_folder(folder).with_context(|| format!("protect the folder {}", folder.display())))
        .collect::<Result<Vec<File>>>()?;

    let request = launch.request(&command_line(command, &cwd)?, &cwd, &child_environment()?);
    let request = STANDARD.encode(request.to_string());
    if request.len() > MAX_REQUEST_CHARS {
        bail!(
            "the command, its environment and the sandbox policy are too large for MXC ({} of {MAX_REQUEST_CHARS} \
             characters)",
            request.len()
        );
    }

    let job = KillOnCloseJob::new().context("create the job object for MXC")?;
    // The request goes through the environment to keep the command's variables
    // off the command line and out of files. They must not affect MXC itself.
    let mut child = Command::new(&launch.executable)
        .arg("--config-env")
        .env_clear()
        .env(REQUEST_ENV, request)
        .spawn()
        .with_context(|| format!("start {}", launch.executable.display()))?;
    if let Err(error) = job.assign(&child) {
        drop(child.kill());
        return Err(error).context("add MXC to its job object");
    }
    let code = child.wait().context("wait for MXC")?.code().unwrap_or(MXC_ERROR);
    if code == MXC_ERROR && command.first().is_some_and(|program| is_posix_shell(program)) {
        bail!("the shell did not start. Git Bash needs Git for Windows 2.98 or later; use cmd or PowerShell instead");
    }
    Ok(code)
}

fn is_posix_shell(program: &str) -> bool {
    Path::new(program)
        .file_stem()
        .is_some_and(|name| name.eq_ignore_ascii_case("bash") || name.eq_ignore_ascii_case("sh"))
}

/// Open a folder so that it and the folders above it cannot be renamed or
/// deleted until the handle closes. Files in it stay writable.
///
/// Another command that is still running could have put a link in its place
/// since `folder` was resolved, so that is checked once it cannot change.
fn hold_folder(folder: &Path) -> io::Result<File> {
    let held = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(folder)?;
    if canonicalize(folder)? != folder {
        return Err(io::Error::other("it was replaced by a link"));
    }
    Ok(held)
}

/// This process's environment, which VT Code has already sanitized, plus two
/// variables that sanitizing removes.
fn child_environment() -> Result<Vec<String>> {
    let mut env = Vec::new();
    for (name, value) in std::env::vars_os() {
        let (Ok(name), Ok(value)) = (name.into_string(), value.into_string()) else {
            bail!("the environment contains a variable that is not valid Unicode");
        };
        // Windows keeps the current folder of each drive in names like `=C:`.
        if !name.starts_with('=') {
            env.push(format!("{name}={value}"));
        }
    }
    // MXC refuses to start without this one.
    if std::env::var_os("LOCALAPPDATA").is_none()
        && let Some(folder) = dirs::data_local_dir()
    {
        env.push(format!("LOCALAPPDATA={}", folder.display()));
    }
    // Windows PowerShell takes seconds longer to start in MXC without this one.
    if std::env::var_os("PSModulePath").is_none()
        && let Ok(root) = std::env::var("SystemRoot")
    {
        env.push(format!("PSModulePath={root}\\System32\\WindowsPowerShell\\v1.0\\Modules"));
    }
    Ok(env)
}

/// Build the command line, quoted like `std::process::Command` does.
fn command_line(command: &[String], cwd: &Path) -> Result<String> {
    let (program, args) = command.split_first().context("no command to run")?;
    let program = find_program(program, cwd, std::env::var_os("PATH").as_deref())
        .ok_or_else(|| anyhow!("'{program}' was not found"))?;
    let program = program.to_str().context("the program path is not valid Unicode")?;

    // MXC cannot start batch files, such as npm.cmd, directly.
    if [".cmd", ".bat"]
        .iter()
        .any(|extension| program.to_ascii_lowercase().ends_with(extension))
    {
        let mut script = format!("\"{program}\"");
        for arg in args {
            if arg.contains(['"', '%', '\r', '\n']) {
                bail!("cannot pass the argument {arg:?} to the batch file {program}");
            }
            script.push_str(&format!(" \"{arg}\""));
        }
        let shell = std::env::var("ComSpec").context("ComSpec is not set")?;
        return Ok(format!("\"{shell}\" /d /s /c \"{script}\""));
    }

    let mut line = format!("\"{program}\"");
    for arg in args {
        line.push(' ');
        push_quoted(&mut line, arg);
    }
    Ok(line)
}

/// Quote one argument by the rules of `CommandLineToArgvW`.
fn push_quoted(line: &mut String, arg: &str) {
    let quote = arg.is_empty() || arg.contains([' ', '\t']);
    if quote {
        line.push('"');
    }
    let mut backslashes = 0;
    for character in arg.chars() {
        if character == '"' {
            line.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if character == '\\' { backslashes + 1 } else { 0 };
        line.push(character);
    }
    if quote {
        line.extend(std::iter::repeat_n('\\', backslashes));
        line.push('"');
    }
}

/// Find a program by path, or by name on `search_path` with the usual extensions.
fn find_program(program: &str, cwd: &Path, search_path: Option<&OsStr>) -> Option<PathBuf> {
    let folders: Vec<PathBuf> = if program.contains(['/', '\\']) {
        vec![cwd.to_path_buf()]
    } else {
        search_path
            .map(|path| std::env::split_paths(path).filter(|folder| folder.is_absolute()).collect())
            .unwrap_or_default()
    };
    let extensions: &[&str] = if Path::new(program).extension().is_some() {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[".exe", ".cmd", ".bat"]
    };
    folders
        .iter()
        .flat_map(|folder| {
            extensions
                .iter()
                .map(move |extension| folder.join(format!("{program}{extension}")))
        })
        .find(|candidate| candidate.is_file())
}

/// A job object that ends its processes when this process ends for any reason,
/// so stopping the launcher also stops the command.
struct KillOnCloseJob(OwnedHandle);

impl KillOnCloseJob {
    #[expect(
        unsafe_code,
        reason = "Job objects require the Win32 FFI; the handle is validated and RAII-owned"
    )]
    fn new() -> io::Result<Self> {
        // SAFETY: Both pointers may be null: default security and no name.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateJobObjectW returned a valid, uniquely owned handle.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = u32::try_from(size_of_val(&limits)).map_err(io::Error::other)?;
        // SAFETY: The job handle is live, and the pointer and size describe
        // `limits`, which has the type this information class expects.
        let set = unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size,
            )
        };
        if set == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(job)
        }
    }

    #[expect(unsafe_code, reason = "Adding a process to a job object requires the Win32 FFI")]
    fn assign(&self, child: &Child) -> io::Result<()> {
        // SAFETY: Both handles are live for the duration of the call.
        let assigned = unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) };
        if assigned == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_keeps_each_argument_intact() {
        let mut line = String::new();
        for arg in ["plain", "two words", "", r#"say "hi""#, r"C:\with space\", r"C:\plain\"] {
            push_quoted(&mut line, arg);
            line.push('|');
        }
        assert_eq!(line, r#"plain|"two words"|""|"say \"hi\""|"C:\with space\\"|C:\plain\|"#);
    }

    #[test]
    fn batch_files_run_through_the_command_interpreter() {
        let folder = tempfile::tempdir().expect("folder");
        let script = folder.path().join("tool.cmd");
        std::fs::write(&script, "@echo off").expect("script");
        let program = script.display().to_string();

        let line = command_line(&[program.clone(), "a b".to_string()], folder.path()).expect("command line");
        assert!(line.ends_with(&format!("/d /s /c \"\"{program}\" \"a b\"\"")), "{line}");
        assert!(command_line(&[program, "%PATH%".to_string()], folder.path()).is_err());
    }

    #[test]
    fn programs_are_not_taken_from_the_working_directory() {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::write(folder.path().join("tool.exe"), "").expect("program");

        assert_eq!(find_program("tool", folder.path(), None), None);
        assert!(find_program("tool", Path::new("C:\\"), Some(folder.path().as_os_str())).is_some());
        assert!(find_program(".\\tool", folder.path(), None).is_some());
    }

    #[test]
    fn a_held_folder_cannot_be_renamed_but_stays_writable() {
        let root = tempfile::tempdir().expect("root");
        let folder = root.path().join("outer").join("inner");
        std::fs::create_dir_all(&folder).expect("folders");
        let folder = canonicalize(folder).expect("canonical folder");

        let held = hold_folder(&folder).expect("hold");
        assert!(std::fs::rename(&folder, root.path().join("outer").join("moved")).is_err());
        assert!(std::fs::rename(root.path().join("outer"), root.path().join("moved")).is_err());
        std::fs::write(folder.join("file.txt"), "ok").expect("write in a held folder");

        drop(held);
        std::fs::rename(&folder, root.path().join("outer").join("moved")).expect("rename after release");
    }

    #[test]
    fn a_folder_that_was_replaced_by_a_link_is_not_used() {
        let root = tempfile::tempdir().expect("root");
        let folder = canonicalize(root.path()).expect("canonical root").join("folder");
        let target = root.path().join("target");
        std::fs::create_dir(&target).expect("target");
        let status = Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .args([&folder, &target])
            .stdout(Stdio::null())
            .status()
            .expect("mklink");
        assert!(status.success());

        assert!(hold_folder(&folder).is_err());
    }
}
