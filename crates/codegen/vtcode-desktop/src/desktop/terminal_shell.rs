//! Which shell the terminal runs, and what the app may type into it.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use vtcode_commons::spawn_program::{ChildPath, resolve_spawn_program};
use vtcode_desktop_protocol::ConfigSettingsSnapshot;

const PREFERRED_SHELL_PATH: &str = "pty.preferred_shell";

/// Where shells are usually installed. An app opened from Finder inherits only
/// the system folders in `PATH`.
const SHELL_FOLDERS: [&str; 5] = [
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/opt/local/bin",
    "/home/linuxbrew/.linuxbrew/bin",
    "/run/current-system/sw/bin",
];

/// The user's `pty.preferred_shell` when it names an installed program, else
/// `$SHELL`. Tests start `/bin/sh` and never the developer's own shell.
#[cfg(not(test))]
pub(super) fn login_shell(settings: Option<&ConfigSettingsSnapshot>) -> PathBuf {
    let shell = default_shell();
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    preferred_shell(settings, &shell_search_path(&inherited, &shell)).unwrap_or(shell)
}

/// The inherited `PATH`, then the folder of `$SHELL` and the usual ones. Only
/// absolute entries: a relative one would resolve inside the workspace.
fn shell_search_path(inherited: &OsStr, shell: &Path) -> OsString {
    let folders = std::env::split_paths(inherited)
        .chain(shell.parent().map(Path::to_path_buf))
        .chain(SHELL_FOLDERS.map(PathBuf::from))
        .filter(|folder| folder.is_absolute());
    std::env::join_paths(folders).unwrap_or_default()
}

fn default_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|shell| !shell.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

fn preferred_shell(settings: Option<&ConfigSettingsSnapshot>, search_path: &OsStr) -> Option<PathBuf> {
    let setting = settings?.settings.iter().find(|setting| setting.path == PREFERRED_SHELL_PATH)?;
    // A repository can carry a workspace or project layer. Opening a terminal
    // in it must not run a program the repository chose.
    if !matches!(setting.origin.as_deref(), Some("system" | "user" | "runtime")) {
        return None;
    }
    let name = setting.value.as_str()?.trim();
    let program = Path::new(name);
    if program.is_absolute() {
        return program.is_file().then(|| program.to_path_buf());
    }
    // A relative path would resolve inside the workspace.
    if name.contains('/') {
        return None;
    }
    resolve_spawn_program(OsStr::new(name), ChildPath::Set(search_path), None)
}

/// Whether `command` is one of the app's own setup commands, on which it may
/// press Return. The last word can come from a repository's settings, such as a
/// provider name, so it must be a single name: nothing the shell could expand
/// or chain, and no option that would change what `vtcode` does.
pub(super) fn is_app_command(command: &str) -> bool {
    let words: Vec<&str> = command.split(' ').collect();
    match words.as_slice() {
        ["vtcode"] | ["vtcode", "auth"] => true,
        ["vtcode", "login" | "--fork-session", name] | ["vtcode", "secret", "add", name] => {
            name.starts_with(|first: char| first.is_ascii_alphanumeric())
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt as _;

    fn settings(origin: Option<&str>, shell: serde_json::Value) -> ConfigSettingsSnapshot {
        serde_json::from_value(json!({
            "settings": [{
                "path": PREFERRED_SHELL_PATH,
                "value": shell,
                "origin": origin,
            }],
            "targetVersions": [],
            "omittedSensitive": 0,
            "omittedLarge": 0,
            "omittedLimit": 0,
        }))
        .unwrap()
    }

    fn install(directory: &Path, name: &str) -> PathBuf {
        let program = directory.join(name);
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    #[test]
    fn default_shell_never_returns_empty() {
        assert!(!default_shell().as_os_str().is_empty());
    }

    #[test]
    fn only_the_users_own_layers_choose_the_shell() {
        let dir = tempfile::tempdir().unwrap();
        let shell = install(dir.path(), "myshell");
        let chosen = |origin| preferred_shell(Some(&settings(origin, json!(shell))), OsStr::new(""));
        for origin in ["system", "user", "runtime"] {
            assert_eq!(chosen(Some(origin)).as_ref(), Some(&shell), "{origin}");
        }
        for origin in [Some("workspace"), Some("project"), Some("something-new"), None] {
            assert_eq!(chosen(origin), None, "{origin:?}");
        }
        assert_eq!(preferred_shell(None, OsStr::new("")), None);
    }

    #[test]
    fn a_shell_name_never_resolves_inside_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let shell = install(dir.path(), "myshell");
        let chosen = |name: &str, path: &str| {
            let search_path = shell_search_path(OsStr::new(path), Path::new("sh"));
            preferred_shell(Some(&settings(Some("user"), json!(name))), &search_path)
        };
        let absolute = dir.path().to_str().unwrap();
        assert_eq!(chosen("myshell", &format!(":.:bin:{absolute}")), Some(shell));
        assert_eq!(chosen("myshell", ":.:bin"), None);
        assert_eq!(chosen("./myshell", absolute), None);
        assert_eq!(chosen("bin/myshell", absolute), None);
        assert_eq!(chosen("  ", absolute), None);
        assert_eq!(chosen(&format!("{absolute}/missing"), absolute), None);
        assert_eq!(chosen(absolute, absolute), None, "a folder is no shell");
    }

    /// Finder gives the app `/usr/bin:/bin:/usr/sbin:/sbin`.
    #[test]
    fn a_shell_name_is_found_outside_the_inherited_path() {
        let dir = tempfile::tempdir().unwrap();
        let shell = install(dir.path(), "myshell");
        let search_path = shell_search_path(OsStr::new("/usr/bin:/bin"), &dir.path().join("zsh"));
        assert_eq!(preferred_shell(Some(&settings(Some("user"), json!("myshell"))), &search_path), Some(shell));
        let folders: Vec<_> = std::env::split_paths(&search_path).collect();
        assert_eq!(folders[..3], [Path::new("/usr/bin"), Path::new("/bin"), dir.path()]);
        assert!(folders.contains(&PathBuf::from("/opt/homebrew/bin")));
    }

    #[test]
    fn only_the_apps_own_commands_may_run() {
        for command in [
            "vtcode",
            "vtcode auth",
            "vtcode login copilot",
            "vtcode secret add my-llm_2.0",
            "vtcode --fork-session a-1",
        ] {
            assert!(is_app_command(command), "{command}");
        }
        for command in [
            "",
            "  ",
            "vtcode login x; id",
            "vtcode login $(id)",
            "vtcode login `id`",
            "a | b",
            "a && b",
            "a > b",
            "a\nb",
            "a\rb",
            "a\u{1b}[A",
            "a 'b'",
            "a *",
            "~/x",
            "a !b",
            "a #b",
            "a \\b",
            "vtcode login ｘ",
            "vtcode login",
            "vtcode login ",
            "vtcode login --help",
            "vtcode login x --config other.toml",
            "vtcode secret add x -c y",
            "vtcode secret delete x",
            "vtcode exec x",
            "vtcode  login x",
            "touch x",
        ] {
            assert!(!is_app_command(command), "{command:?}");
        }
    }
}
