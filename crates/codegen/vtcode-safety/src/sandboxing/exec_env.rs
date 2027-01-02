//! Command specification and execution environment types.

use hashbrown::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use vtcode_commons::spawn_program::{ChildPath, command_for_spawn};

/// Specification for a command to be executed.
#[derive(Debug, Clone, Default)]
pub struct CommandSpec {
    /// The program to execute.
    pub(crate) program: OsString,

    /// Arguments to pass to the program.
    pub(crate) args: Vec<String>,

    /// Working directory for the command.
    pub(crate) cwd: PathBuf,

    /// Environment variables to set.
    pub(crate) env: HashMap<String, String>,
}

impl CommandSpec {
    /// Create a new command specification.
    pub fn new(program: impl Into<OsString>) -> Self {
        Self { program: program.into(), ..Default::default() }
    }

    /// Add arguments to the command.
    pub fn with_args(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    /// Set the working directory.
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = cwd.into();
        self
    }

    /// Set environment variables.
    pub fn with_env(mut self, env: HashMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// Get the full command as a vector.
    #[cfg(test)]
    fn full_command(&self) -> Vec<OsString> {
        let mut cmd = vec![self.program.clone()];
        cmd.extend(self.args.iter().cloned().map(OsString::from));
        cmd
    }
}

/// The prepared execution environment after sandbox transformation.
#[derive(Debug, Clone)]
pub struct ExecEnv {
    /// The program to execute (may be wrapped).
    pub program: PathBuf,

    /// Arguments to the program (may include sandbox wrapper args).
    pub args: Vec<String>,

    /// Working directory.
    pub cwd: PathBuf,

    /// Environment variables.
    pub env: HashMap<String, String>,

    /// Whether the sandbox is active.
    pub sandbox_active: bool,
}

impl ExecEnv {
    /// Build a command that runs this environment exactly: the transformed
    /// program and arguments in `cwd`, with only `env` (nothing inherited).
    ///
    /// The program is resolved against `env`'s `PATH` first, so clearing the
    /// inherited environment does not force the standard library from
    /// `posix_spawn` back to `fork` (see `vtcode_commons::spawn_program`).
    #[must_use]
    pub fn to_command(&self) -> std::process::Command {
        let child_path = ChildPath::from_exact_env(self.env.iter());
        let mut command = command_for_spawn(self.program.as_os_str(), child_path, Some(&self.cwd));
        let _ = command.args(&self.args).current_dir(&self.cwd).env_clear().envs(&self.env);
        command
    }
}

/// How the Linux sandbox helper binary is invoked.
///
/// The default helper is the `vtcode` binary itself (busybox pattern): the
/// launcher subcommand token must be prepended before the helper-protocol
/// flags. An external helper configured via `VTCODE_LINUX_SANDBOX_EXECUTABLE`
/// receives the protocol flags directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxSandboxLauncher {
    /// The helper program to execute.
    pub(crate) program: PathBuf,
    /// Arguments inserted before the helper-protocol flags (e.g. the
    /// `sandbox-exec` subcommand token for busybox dispatch).
    pub(crate) prefix_args: Vec<String>,
}

impl LinuxSandboxLauncher {
    /// An external helper binary invoked as `<helper> --sandbox-policy …`.
    pub fn external(helper: PathBuf) -> Self {
        Self { program: helper, prefix_args: Vec::new() }
    }

    /// VT Code itself, dispatched to its hidden `sandbox-exec` subcommand.
    pub fn busybox(binary: PathBuf) -> Self {
        Self {
            program: binary,
            prefix_args: vec!["sandbox-exec".to_string()],
        }
    }

    /// Resolve the Linux sandbox helper: an explicit
    /// `VTCODE_LINUX_SANDBOX_EXECUTABLE` override is invoked directly;
    /// otherwise VT Code itself is the helper via busybox dispatch.
    #[cfg(target_os = "linux")]
    pub fn resolve() -> Option<Self> {
        if let Some(helper) = std::env::var_os("VTCODE_LINUX_SANDBOX_EXECUTABLE") {
            let helper = PathBuf::from(helper);
            // A helper named `vtcode` speaks the busybox protocol (dispatch to
            // the hidden sandbox-exec subcommand); anything else is an
            // external helper with its own invocation contract.
            if helper.file_stem().is_some_and(|stem| stem == "vtcode") {
                return Some(Self::busybox(helper));
            }
            return Some(Self::external(helper));
        }
        // The running binary always owns the sandbox-exec protocol, whatever
        // it is named (renamed/symlinked installs included), so production
        // launches wrap with current_exe unconditionally. Test harnesses that
        // cannot parse launcher flags opt out by setting
        // VTCODE_LINUX_SANDBOX_EXECUTABLE to a real helper (CI does).
        std::env::current_exe().ok().map(Self::busybox)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn resolve() -> Option<Self> {
        None
    }
}

/// Type of sandbox being used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SandboxType {
    /// No sandbox applied.
    #[default]
    None,

    /// macOS Seatbelt sandbox.
    MacosSeatbelt,

    /// Linux Landlock + Seccomp sandbox.
    LinuxLandlock,

    /// Windows restricted token sandbox.
    WindowsRestrictedToken,

    /// Microsoft MXC process container on Windows, used only when configured.
    WindowsMxc,
}

impl SandboxType {
    /// Get the platform-appropriate sandbox type.
    pub(crate) fn platform_default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacosSeatbelt
        }
        #[cfg(target_os = "linux")]
        {
            Self::LinuxLandlock
        }
        #[cfg(target_os = "windows")]
        {
            Self::WindowsRestrictedToken
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            Self::None
        }
    }

    /// Check if this sandbox type is available on the current platform.
    ///
    /// "Available" means the sandbox is **actually enforced**, not just that
    /// the type compiles on this platform. `WindowsRestrictedToken` is not
    /// yet implemented (the transform is a no-op pass-through), so it reports
    /// `false` on all platforms — callers who request a restrictive policy on
    /// Windows get an `UnavailableSandboxType` error instead of silently
    /// running unsandboxed.
    pub(crate) fn is_available(&self) -> bool {
        match self {
            Self::None => true,
            Self::MacosSeatbelt => cfg!(target_os = "macos"),
            // Available only when the kernel actually enforces Landlock
            // (Linux 5.13+); older kernels fail closed.
            #[cfg(target_os = "linux")]
            Self::LinuxLandlock => super::linux::landlock_supported(),
            #[cfg(not(target_os = "linux"))]
            Self::LinuxLandlock => false,
            // Not yet implemented — `transform_windows` is a pass-through.
            // Returning `false` here causes fail-closed behavior: requesting
            // a ReadOnly/WorkspaceWrite policy on Windows yields an explicit
            // error rather than silently running without a sandbox.
            Self::WindowsRestrictedToken => false,
            // Resolving the launch reports why MXC cannot run, so a missing
            // install or an old Windows version still fails closed there.
            Self::WindowsMxc => cfg!(windows),
        }
    }

    /// What the user can do about an unavailable sandbox type; empty if nothing.
    pub fn unavailable_hint(&self) -> &'static str {
        match self {
            Self::WindowsRestrictedToken => {
                " On Windows, sandboxing needs Microsoft MXC, a separate opt-in that sends telemetry to Microsoft: \
                 see \"Windows sandbox (MXC)\" in docs/guides/security.md."
            }
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_spec_builder() {
        let spec = CommandSpec::new("cat").with_args(vec!["file.txt"]).with_cwd("/tmp");

        assert_eq!(spec.program, OsString::from("cat"));
        assert_eq!(spec.args, vec!["file.txt"]);
        assert_eq!(spec.cwd, PathBuf::from("/tmp"));
    }

    #[test]
    fn test_full_command() {
        let spec = CommandSpec::new("echo").with_args(vec!["hello", "world"]);

        assert_eq!(spec.full_command(), vec![OsString::from("echo"), OsString::from("hello"), OsString::from("world")]);
    }

    #[test]
    fn test_command_spec_accepts_path_backed_program() {
        let program = PathBuf::from("/tmp/example-program");
        let spec = CommandSpec::new(program.clone());

        assert_eq!(spec.program, program.into_os_string());
    }

    /// The child sees only the transformed environment (nothing inherited from
    /// vtcode), and a bare program is found through that environment's PATH.
    #[cfg(unix)]
    #[test]
    fn to_command_runs_exact_env_and_resolves_through_its_path() {
        let cwd = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/bin/sh", cwd.path().join("vtcode-exec-sh")).unwrap();
        let exec_env = ExecEnv {
            program: PathBuf::from("vtcode-exec-sh"),
            args: vec![
                "-c".to_string(),
                "printf '%s|%s|%s' \"$0\" \"$ONLY_VAR\" \"${HOME-unset}\"".to_string(),
            ],
            cwd: cwd.path().to_path_buf(),
            env: HashMap::from_iter([
                ("PATH".to_string(), ".".to_string()),
                ("ONLY_VAR".to_string(), "kept".to_string()),
            ]),
            sandbox_active: false,
        };

        let mut command = exec_env.to_command();
        assert_eq!(std::path::Path::new(command.get_program()), cwd.path().join("vtcode-exec-sh"));
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        // HOME is set for this test process but absent from `env`.
        assert!(std::env::var_os("HOME").is_some());
        assert_eq!(stdout, "vtcode-exec-sh|kept|unset");
    }
}
