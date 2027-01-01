use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use ratatui::crossterm::ExecutableCommand;
use ratatui::crossterm::event;
use ratatui::crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
    is_raw_mode_enabled,
};
use tempfile::NamedTempFile;
use tracing::debug;
use vtcode_commons::EditorTarget;
use vtcode_commons::fs::read_file_with_context_sync;

const TERMINAL_EVENT_DRAIN_WAIT: Duration = Duration::from_millis(10);

/// Result from running a terminal application
#[derive(Debug)]
pub struct TerminalAppResult {
    /// Exit code from the application
    pub exit_code: i32,
    /// Whether the application completed successfully
    pub success: bool,
}

/// Runtime configuration for launching an external editor.
#[derive(Debug, Clone)]
pub struct EditorLaunchConfig {
    /// Preferred editor command override (supports args, e.g. `code --wait`)
    pub preferred_editor: Option<String>,
    /// Wait for the editor process to exit before returning.
    pub wait_for_editor: bool,
}

impl Default for EditorLaunchConfig {
    fn default() -> Self {
        Self { preferred_editor: None, wait_for_editor: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalCommandStrategy {
    Shell,
    PowerShell,
}

/// Manages launching terminal applications
pub struct TerminalAppLauncher {
    workspace_root: PathBuf,
}

impl TerminalAppLauncher {
    /// Create a new terminal app launcher
    pub fn new(workspace_root: PathBuf) -> Self {
        Self { workspace_root }
    }

    /// Launch user's preferred editor with explicit launch configuration.
    ///
    /// `preferred_editor`, when set, takes precedence over VISUAL/EDITOR env vars.
    pub fn launch_editor_with_config(
        &self,
        file: Option<PathBuf>,
        config: EditorLaunchConfig,
    ) -> Result<Option<String>> {
        let target = file.map(|path| EditorTarget::new(path, None));
        self.launch_editor_target_with_config(target, config)
    }

    /// Launch user's preferred editor with an optional file target and location.
    ///
    /// `preferred_editor`, when set, takes precedence over VISUAL/EDITOR env vars.
    pub fn launch_editor_target_with_config(
        &self,
        target: Option<EditorTarget>,
        config: EditorLaunchConfig,
    ) -> Result<Option<String>> {
        self.launch_editor_target_with_config_and_reuse(target, config, false)
    }

    /// Launch an existing file without waiting for a GUI editor process.
    ///
    /// Recognized GUI editor adapters receive their focus/reuse-window flags,
    /// while terminal editors retain the synchronous suspend-and-wait behavior.
    pub fn launch_editor_target_non_waiting(
        &self,
        target: EditorTarget,
        preferred_editor: Option<String>,
    ) -> Result<()> {
        self.launch_editor_target_with_config_and_reuse(
            Some(target),
            EditorLaunchConfig { preferred_editor, wait_for_editor: false },
            true,
        )
        .map(|_| ())
    }

    fn launch_editor_target_with_config_and_reuse(
        &self,
        target: Option<EditorTarget>,
        config: EditorLaunchConfig,
        reuse_existing_window: bool,
    ) -> Result<Option<String>> {
        let (target, is_temp) = if let Some(target) = target {
            (target, false)
        } else {
            // Create temp file for editing
            let temp = NamedTempFile::new().context("failed to create temporary file for editing")?;
            // Keep temp file alive by persisting it
            let (_, path) = temp.keep().context("failed to persist temporary file")?;
            (EditorTarget::new(path, None), true)
        };
        let file_path = target.path().to_path_buf();
        let mut wait_for_editor = is_temp || config.wait_for_editor;
        let preferred_editor = config
            .preferred_editor
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);

        debug!(
            path = %file_path.display(),
            wait_for_editor,
            "launching editor"
        );

        let mut cmd = if let Some(preferred) = preferred_editor.as_deref() {
            debug!("using configured preferred editor command: {}", preferred);
            Self::build_editor_command_from_string_with_reuse(
                preferred,
                &target,
                wait_for_editor,
                reuse_existing_window,
            )
            .with_context(|| format!("failed to parse tools.editor.preferred_editor '{preferred}'"))?
        } else if let Some(env_command) = Self::editor_command_from_env() {
            debug!("using editor command from environment: {}", env_command);
            Self::build_editor_command_from_string_with_reuse(
                &env_command,
                &target,
                wait_for_editor,
                reuse_existing_window,
            )
            .with_context(|| format!("failed to parse editor command '{env_command}'"))?
        } else {
            // If EDITOR/VISUAL not set, search for available editors in PATH
            debug!("EDITOR/VISUAL not set, searching for available editors");
            Self::try_common_editors(&target, wait_for_editor, reuse_existing_window).context(
                "failed to detect editor: set tools.editor.preferred_editor, \
                 or set EDITOR/VISUAL, or install an editor in PATH",
            )?
        };

        if !wait_for_editor {
            let program = cmd.get_program().to_string_lossy().to_string();
            if Self::program_requires_terminal(&program) {
                debug!(
                    program = %program,
                    "forcing synchronous launch for terminal-based editor"
                );
                wait_for_editor = true;
            }
        }

        if wait_for_editor {
            self.suspend_terminal_for_command(|| {
                let status = cmd
                    .current_dir(&self.workspace_root)
                    .status()
                    .context("failed to spawn editor")?;

                if !status.success() {
                    return Err(anyhow!("editor exited with non-zero status: {}", status.code().unwrap_or(-1)));
                }

                Ok(())
            })?;
        } else {
            let mut child = cmd
                .current_dir(&self.workspace_root)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .context("failed to spawn editor")?;
            std::thread::Builder::new()
                .name("vtcode-editor-reaper".to_string())
                .spawn(move || {
                    if let Err(error) = child.wait() {
                        debug!(%error, "failed to reap detached editor process");
                    }
                })
                .context("failed to supervise detached editor process")?;
        }

        // Read temp file contents if it was a temp file
        let content = if is_temp {
            let content = read_file_with_context_sync(&file_path, "edited temporary file")
                .context("failed to read edited content from temporary file")?;
            fs::remove_file(&file_path).context("failed to remove temporary file")?;
            Some(content)
        } else {
            None
        };

        Ok(content)
    }

    #[cfg(test)]
    fn build_editor_command_from_string(
        command: &str,
        target: &EditorTarget,
        wait_for_editor: bool,
    ) -> Result<Command> {
        Self::build_editor_command_from_string_with_reuse(command, target, wait_for_editor, false)
    }

    fn build_editor_command_from_string_with_reuse(
        command: &str,
        target: &EditorTarget,
        wait_for_editor: bool,
        reuse_existing_window: bool,
    ) -> Result<Command> {
        let tokens = shell_words::split(command).with_context(|| format!("invalid editor command: {command}"))?;
        let (program, args) = tokens.split_first().ok_or_else(|| anyhow!("editor command cannot be empty"))?;
        let adapter = EditorAdapter::from_program(program);
        let mut cmd = Command::new(program);
        cmd.args(editor_args_with_wait_policy(adapter, args, wait_for_editor));
        if reuse_existing_window
            && matches!(adapter, EditorAdapter::Vscode)
            && !args.iter().any(|arg| arg == "--reuse-window")
        {
            cmd.arg("--reuse-window");
        }
        Self::append_editor_target_args(&mut cmd, program, target);
        Ok(cmd)
    }

    /// Try common editors in priority order as fallback when EDITOR/VISUAL not set.
    fn try_common_editors(
        target: &EditorTarget,
        wait_for_editor: bool,
        reuse_existing_window: bool,
    ) -> Result<Command> {
        let candidate = Self::common_editor_command().ok_or_else(|| {
            anyhow!(
                "no editor found in PATH. Install an editor (e.g. nvim, code, zed, emacs), \
                 or configure tools.editor.preferred_editor"
            )
        })?;
        debug!("found fallback editor: {}", candidate);
        Self::build_editor_command_from_string_with_reuse(candidate, target, wait_for_editor, reuse_existing_window)
    }

    fn editor_command_from_env() -> Option<String> {
        ["VISUAL", "EDITOR"]
            .into_iter()
            .find_map(|key| std::env::var(key).ok())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    /// Return whether a configured editor command names a terminal editor.
    pub fn editor_command_requires_terminal(command: Option<&str>) -> bool {
        Self::resolve_editor_command(command)
            .and_then(|command| Self::program_from_command(&command))
            .is_some_and(|program| Self::program_requires_terminal(&program))
    }

    /// The command that opens `file` in the user's editor and ends once the
    /// window is closed, or `None` when the editor may need the terminal.
    ///
    /// It shares nothing with the terminal, so the TUI can stay live beside it.
    /// An editor counts as windowed only when its wait flag is known.
    pub fn windowed_editor_command(&self, file: PathBuf, preferred_editor: Option<&str>) -> Result<Option<Command>> {
        let Some(editor) = Self::resolve_editor_command(preferred_editor) else {
            return Ok(None);
        };
        let mut command =
            Self::build_editor_command_from_string_with_reuse(&editor, &EditorTarget::new(file, None), true, false)?;
        let adapter = EditorAdapter::from_program(&command.get_program().to_string_lossy());
        if adapter.default_wait_flag().is_none() {
            return Ok(None);
        }
        command
            .current_dir(&self.workspace_root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(Some(command))
    }

    /// `preferred`, else `VISUAL` or `EDITOR`, else the first common editor.
    fn resolve_editor_command(preferred: Option<&str>) -> Option<String> {
        preferred
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .map(ToOwned::to_owned)
            .or_else(Self::editor_command_from_env)
            .or_else(|| Self::common_editor_command().map(ToOwned::to_owned))
    }

    fn common_editor_command() -> Option<&'static str> {
        common_editor_candidates().iter().copied().find(|candidate| {
            Self::program_from_command(candidate).is_some_and(|program| which::which(program).is_ok())
        })
    }

    fn program_from_command(command: &str) -> Option<String> {
        shell_words::split(command).ok()?.into_iter().next()
    }

    fn program_requires_terminal(program: &str) -> bool {
        let normalized = Path::new(program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(program)
            .to_ascii_lowercase();

        matches!(normalized.as_str(), "vi" | "vim" | "nvim" | "nano" | "emacs" | "pico" | "hx" | "helix")
    }

    fn append_editor_target_args(cmd: &mut Command, program: &str, target: &EditorTarget) {
        let adapter = EditorAdapter::from_program(program);
        let file_path = target.path();

        match (adapter, target.point()) {
            (EditorAdapter::Vscode, Some(point)) => {
                cmd.arg("-g");
                cmd.arg(format_location_arg(file_path, point.line, point.column));
            }
            (EditorAdapter::ColonLocation, Some(point)) => {
                cmd.arg(format_location_arg(file_path, point.line, point.column));
            }
            (EditorAdapter::Vim, Some(point)) => {
                if let Some(column) = point.column {
                    cmd.arg(format!("+call cursor({},{})", point.line, column));
                } else {
                    cmd.arg(format!("+{}", point.line));
                }
                cmd.arg(file_path);
            }
            _ => {
                cmd.arg(file_path);
            }
        }
    }

    /// Suspend terminal UI state and run external command
    ///
    /// This is the unified method for launching external applications while
    /// properly managing terminal state. It follows the Ratatui recipe:
    /// <https://ratatui.rs/recipes/apps/spawn-vim/>
    ///
    /// The sequence ensures:
    /// 1. Event handler is stopped (if applicable)
    /// 2. Alternate screen is left
    /// 3. Pending events are drained (CRITICAL!)
    /// 4. Raw mode is disabled
    /// 5. External command runs freely
    /// 6. Raw mode is re-enabled
    /// 7. Alternate screen is re-entered
    /// 8. Terminal is cleared (removes artifacts)
    /// 9. Event handler is restarted (if applicable)
    ///
    /// # Errors
    ///
    /// Returns an error if terminal state management fails or command fails.
    fn suspend_terminal_for_command<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Result<T>,
    {
        let was_raw_mode = match is_raw_mode_enabled() {
            Ok(enabled) => enabled,
            Err(error) => {
                debug!(%error, "failed to query raw mode status; assuming non-raw terminal state");
                false
            }
        };

        if was_raw_mode {
            // Purge the alternate viewport before leaving so the external
            // app never reveals the last TUI frame in the main scrollback
            // (mirrors the canonical `panic_hook::restore_tui` ordering).
            // Best-effort: a failed clear must not block leaving.
            let _ = io::stdout().execute(Clear(ClearType::All));
            // Leave alternate screen
            io::stdout()
                .execute(LeaveAlternateScreen)
                .context("failed to leave alternate screen")?;

            // CRITICAL: Drain any pending crossterm events BEFORE disabling raw mode.
            // This prevents the external app from receiving garbage input (like terminal
            // capability responses or buffered keystrokes) that might have been sent to the TUI.
            drain_terminal_events();

            // Disable raw mode
            disable_raw_mode().context("failed to disable raw mode")?;
        }

        // Run the command
        let result = f();

        if was_raw_mode {
            // Always attempt every restore step so we minimize the chance of leaving the terminal
            // in a partially restored state.
            let mut restore_errors: Vec<String> = Vec::new();

            if let Err(error) = enable_raw_mode() {
                restore_errors.push(format!("failed to re-enable raw mode: {error}"));
            }

            if let Err(error) = io::stdout().execute(EnterAlternateScreen) {
                restore_errors.push(format!("failed to re-enter alternate screen: {error}"));
            }

            // Drain terminal replies triggered by the fullscreen app while raw mode is active.
            // Without this, Kitty keyboard protocol responses can be interpreted as shell input
            // after returning from apps like lazygit.
            drain_terminal_events();

            // This prevents ANSI escape codes from external apps' background color requests
            // from appearing in the TUI.
            if let Err(error) = io::stdout().execute(Clear(ClearType::All)) {
                restore_errors.push(format!("failed to clear terminal: {error}"));
            }

            if !restore_errors.is_empty() {
                let restore_errors = restore_errors.join("; ");
                return match result {
                    Ok(_) => Err(anyhow!("terminal restore failed: {restore_errors}")),
                    Err(command_error) => {
                        Err(command_error.context(format!("terminal restore also failed: {restore_errors}")))
                    }
                };
            }
        }

        result
    }

    pub fn run_command_with_strategy(
        &self,
        command: &str,
        strategy: TerminalCommandStrategy,
    ) -> Result<TerminalAppResult> {
        self.suspend_terminal_for_command(|| {
            let mut cmd = match strategy {
                TerminalCommandStrategy::Shell => {
                    #[cfg(target_os = "windows")]
                    {
                        let mut command_builder = Command::new("cmd");
                        command_builder.arg("/C").arg(command);
                        command_builder
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        let mut command_builder = Command::new("/bin/sh");
                        command_builder.arg("-lc").arg(command);
                        command_builder
                    }
                }
                TerminalCommandStrategy::PowerShell => {
                    let mut command_builder = if cfg!(target_os = "windows") {
                        Command::new("powershell")
                    } else {
                        Command::new("pwsh")
                    };
                    command_builder.arg("-NoLogo").arg("-NoProfile").arg("-Command").arg(command);
                    command_builder
                }
            };

            let status = cmd
                .current_dir(&self.workspace_root)
                .status()
                .with_context(|| format!("failed to spawn update command: {command}"))?;

            Ok(TerminalAppResult {
                exit_code: status.code().unwrap_or(-1),
                success: status.success(),
            })
        })
    }
}

fn drain_terminal_events() {
    if event::poll(TERMINAL_EVENT_DRAIN_WAIT).unwrap_or(false) {
        let _ = event::read();
    }

    while event::poll(Duration::from_millis(0)).unwrap_or(false) {
        let _ = event::read();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorAdapter {
    Plain,
    Vscode,
    ColonLocation,
    Mate,
    MacOpen,
    Vim,
}

impl EditorAdapter {
    fn from_program(program: &str) -> Self {
        let program = Path::new(program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(program)
            .to_ascii_lowercase();

        match program.as_str() {
            "code" | "code-insiders" => Self::Vscode,
            "zed" | "subl" => Self::ColonLocation,
            "mate" => Self::Mate,
            "open" => Self::MacOpen,
            "nvim" | "vim" | "vi" => Self::Vim,
            _ => Self::Plain,
        }
    }

    /// Flags that make this adapter block until the edited document is saved.
    ///
    /// Terminal editors block inherently and unknown commands have no known
    /// wait protocol, so both report an empty set.
    fn wait_flags(self) -> &'static [&'static str] {
        match self {
            EditorAdapter::Vscode | EditorAdapter::ColonLocation | EditorAdapter::Mate => &["--wait", "-w"],
            EditorAdapter::MacOpen => &["-W"],
            EditorAdapter::Plain | EditorAdapter::Vim => &[],
        }
    }

    /// Flag appended when a waiting launch is requested but the user's command
    /// omitted it. VS Code and other editor CLIs default to a detached window,
    /// so `code` without `--wait` would return before the buffer is saved and
    /// the launcher's read-back would see stale (or empty) content.
    fn default_wait_flag(self) -> Option<&'static str> {
        self.wait_flags().first().copied()
    }
}

/// Build the editor arguments honoring the caller's wait policy.
///
/// When `wait_for_editor` is set, GUI adapters that launch detached windows
/// receive their canonical wait flag if the user's command omitted it, so the
/// launcher blocks until the buffer is saved and the read-back is accurate.
/// When it is unset, wait flags are stripped so the open returns immediately.
fn editor_args_with_wait_policy(adapter: EditorAdapter, args: &[String], wait_for_editor: bool) -> Vec<String> {
    if !wait_for_editor {
        return args.iter().filter(|arg| !matches_wait_flag(adapter, arg)).cloned().collect();
    }

    let mut effective = args.to_vec();
    if !args.iter().any(|arg| matches_wait_flag(adapter, arg))
        && let Some(flag) = adapter.default_wait_flag()
    {
        effective.push(flag.to_string());
    }
    effective
}

fn common_editor_candidates() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &[
            "code --wait",
            "code",
            "zed --wait",
            "zed",
            "subl -w",
            "subl",
            "notepad++",
            "notepad",
        ]
    } else if cfg!(target_os = "macos") {
        &[
            "code --wait",
            "code",
            "zed --wait",
            "zed",
            "subl -w",
            "subl",
            "mate -w",
            "mate",
            "open -a TextEdit",
            "nvim",
            "vim",
            "vi",
            "nano",
            "emacs",
        ]
    } else {
        &[
            "code --wait",
            "code",
            "zed --wait",
            "zed",
            "subl -w",
            "subl",
            "mate -w",
            "mate",
            "nvim",
            "vim",
            "vi",
            "nano",
            "emacs",
        ]
    }
}

fn matches_wait_flag(adapter: EditorAdapter, arg: &str) -> bool {
    adapter.wait_flags().contains(&arg)
}

fn format_location_arg(path: &Path, line: usize, column: Option<usize>) -> String {
    let column = column.unwrap_or(1);
    format!("{}:{}:{}", path.display(), line, column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn test_launcher_creation() {
        let launcher = TerminalAppLauncher::new(PathBuf::from("/tmp"));
        // Just verify it can be created without panicking
        assert_eq!(launcher.workspace_root, PathBuf::from("/tmp"));
    }

    #[test]
    fn test_build_editor_command_supports_arguments() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "code --wait",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), None),
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(command.get_program(), OsStr::new("code"));
        assert_eq!(args, vec!["--wait".to_string(), "/tmp/test.rs".to_string()]);
    }

    #[test]
    fn test_build_editor_command_rejects_empty_string() {
        let result = TerminalAppLauncher::build_editor_command_from_string(
            "   ",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), None),
            true,
        );
        result.unwrap_err();
    }

    #[test]
    fn test_build_editor_command_uses_vscode_go_to_location() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "code --wait",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), Some(":12:4".to_string())),
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["--wait".to_string(), "-g".to_string(), "/tmp/test.rs:12:4".to_string()]);
    }

    #[test]
    fn test_build_editor_command_uses_colon_location_for_zed() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "zed",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), Some(":12".to_string())),
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        // A waiting launch injects the adapter's wait flag so read-back blocks
        // until the buffer is saved.
        assert_eq!(args, vec!["--wait".to_string(), "/tmp/test.rs:12:1".to_string()]);
    }

    #[test]
    fn test_build_editor_command_uses_cursor_command_for_vim() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "nvim",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), Some(":12:4".to_string())),
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["+call cursor(12,4)".to_string(), "/tmp/test.rs".to_string()]);
    }

    #[test]
    fn test_build_editor_command_degrades_unknown_commands_to_file_only() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "custom-editor --flag",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), Some(":12:4".to_string())),
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["--flag".to_string(), "/tmp/test.rs".to_string()]);
    }

    #[test]
    fn test_build_editor_command_strips_vscode_wait_flag_when_not_waiting() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "code --wait",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), Some(":12:4".to_string())),
            false,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["-g".to_string(), "/tmp/test.rs:12:4".to_string()]);
    }

    #[test]
    fn test_build_editor_command_injects_wait_flag_for_bare_vscode() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "code",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), None),
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["--wait".to_string(), "/tmp/test.rs".to_string()]);
    }

    #[test]
    fn test_build_editor_command_keeps_short_wait_flag_without_duplicating() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "code -w",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), None),
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["-w".to_string(), "/tmp/test.rs".to_string()]);
    }

    #[test]
    fn test_build_editor_command_strips_short_wait_flag_when_not_waiting() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "code -w",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), None),
            false,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["/tmp/test.rs".to_string()]);
    }

    #[test]
    fn test_build_editor_command_reuses_vscode_window_for_non_waiting_opens() {
        let command = TerminalAppLauncher::build_editor_command_from_string_with_reuse(
            "code --wait",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), Some(":12:4".to_string())),
            false,
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(
            args,
            vec![
                "--reuse-window".to_string(),
                "-g".to_string(),
                "/tmp/test.rs:12:4".to_string()
            ]
        );
    }

    #[test]
    fn test_build_editor_command_does_not_add_reuse_flags_to_custom_editors() {
        let command = TerminalAppLauncher::build_editor_command_from_string_with_reuse(
            "custom-editor --focus",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), Some(":12:4".to_string())),
            false,
            true,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["--focus".to_string(), "/tmp/test.rs".to_string()]);
    }

    #[test]
    fn test_build_editor_command_strips_sublime_wait_flag_when_not_waiting() {
        let command = TerminalAppLauncher::build_editor_command_from_string(
            "subl -w",
            &EditorTarget::new(PathBuf::from("/tmp/test.rs"), None),
            false,
        )
        .expect("command should parse");
        let args: Vec<String> = command.get_args().map(|value| value.to_string_lossy().to_string()).collect();

        assert_eq!(args, vec!["/tmp/test.rs".to_string()]);
    }

    #[test]
    fn only_editors_with_a_known_wait_flag_run_beside_the_tui() {
        let launcher = TerminalAppLauncher::new(PathBuf::from("/work"));
        let command = |editor: &str| {
            launcher
                .windowed_editor_command(PathBuf::from("/tmp/draft"), Some(editor))
                .expect("command should parse")
        };

        let code = command("/usr/local/bin/code").expect("VS Code opens a window");
        assert_eq!(code.get_args().collect::<Vec<_>>(), ["--wait", "/tmp/draft"]);
        assert_eq!(code.get_current_dir(), Some(Path::new("/work")));
        for editor in ["nvim", "micro", "emacsclient -t"] {
            assert!(command(editor).is_none(), "{editor}");
        }
    }

    #[test]
    fn test_program_requires_terminal_detects_terminal_editors() {
        assert!(TerminalAppLauncher::program_requires_terminal("nvim"));
        assert!(TerminalAppLauncher::program_requires_terminal("/usr/bin/vim"));
        assert!(TerminalAppLauncher::program_requires_terminal("helix"));
        assert!(!TerminalAppLauncher::program_requires_terminal("code"));
        assert!(!TerminalAppLauncher::program_requires_terminal("zed"));
    }
}
