use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::Stdio;

fn write_file(path: &Path, mode: u32) -> std::io::Result<()> {
    std::fs::write(path, "#!/bin/sh\nexit 0\n")?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[test]
fn bare_name_resolves_through_child_path_and_keeps_argv0() {
    let dir = tempfile::tempdir().unwrap();
    symlink("/bin/sh", dir.path().join("vtcode-test-sh")).unwrap();

    let mut command = command_for_spawn(OsStr::new("vtcode-test-sh"), ChildPath::Set(dir.path().as_os_str()), None);
    assert_eq!(Path::new(command.get_program()), dir.path().join("vtcode-test-sh"));

    // With no command_name operand, `sh -c` binds `$0` to the child's argv[0].
    let output = command
        .args(["-c", "printf %s \"$0\""])
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"vtcode-test-sh");
}

#[test]
fn search_follows_path_order_and_skips_non_executables() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let third = tempfile::tempdir().unwrap();
    write_file(&first.path().join("tool"), 0o644).unwrap();
    std::fs::create_dir(second.path().join("tool")).unwrap();
    write_file(&third.path().join("tool"), 0o755).unwrap();
    let search = std::env::join_paths([first.path(), second.path(), third.path()]).unwrap();

    let resolved = resolve_spawn_program(OsStr::new("tool"), ChildPath::Set(&search), None);
    assert_eq!(resolved, Some(third.path().join("tool")));
}

#[test]
fn relative_and_empty_path_entries_are_relative_to_child_cwd() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir(cwd.path().join("bin")).unwrap();
    write_file(&cwd.path().join("bin/tool"), 0o755).unwrap();
    write_file(&cwd.path().join("here"), 0o755).unwrap();

    let relative = resolve_spawn_program(OsStr::new("tool"), ChildPath::Set(OsStr::new("bin")), Some(cwd.path()));
    assert_eq!(relative, Some(cwd.path().join("bin/tool")));

    let empty_entry =
        resolve_spawn_program(OsStr::new("here"), ChildPath::Set(OsStr::new(":/nonexistent")), Some(cwd.path()));
    assert_eq!(empty_entry, Some(cwd.path().join("here")));

    // `~` is not expanded by execvp, so it must not be expanded here either.
    let tilde = resolve_spawn_program(OsStr::new("tool"), ChildPath::Set(OsStr::new("~/bin")), Some(cwd.path()));
    assert_eq!(tilde, None);
}

#[test]
fn relative_program_with_cwd_becomes_absolute_and_runs() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir(cwd.path().join("scripts")).unwrap();
    std::fs::write(cwd.path().join("scripts/run"), "#!/bin/sh\npwd -P\n").unwrap();
    std::fs::set_permissions(cwd.path().join("scripts/run"), std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut command = command_for_spawn(OsStr::new("./scripts/run"), ChildPath::Inherited, Some(cwd.path()));
    assert_eq!(Path::new(command.get_program()), cwd.path().join("./scripts/run"));

    let output = command.current_dir(cwd.path()).output().unwrap();
    assert!(output.status.success());
    let printed = String::from_utf8(output.stdout).unwrap();
    assert_eq!(Path::new(printed.trim_end()), crate::canonicalize(cwd.path()).unwrap());
}

#[test]
fn unchanged_when_no_rewrite_is_needed_or_possible() {
    let dir = tempfile::tempdir().unwrap();
    let search = dir.path().as_os_str();
    assert_eq!(resolve_spawn_program(OsStr::new("sh"), ChildPath::Inherited, Some(dir.path())), None);
    assert_eq!(resolve_spawn_program(OsStr::new("sh"), ChildPath::Unset, None), None);
    assert_eq!(resolve_spawn_program(OsStr::new("/bin/sh"), ChildPath::Set(search), Some(dir.path())), None);
    assert_eq!(resolve_spawn_program(OsStr::new("./x"), ChildPath::Set(search), None), None);
    assert_eq!(resolve_spawn_program(OsStr::new("missing-tool"), ChildPath::Set(search), None), None);
    assert_eq!(resolve_spawn_program(OsStr::new(""), ChildPath::Set(search), None), None);

    let command = command_for_spawn(OsStr::new("missing-tool"), ChildPath::Set(search), None);
    assert_eq!(command.get_program(), OsStr::new("missing-tool"));
}

#[test]
fn child_path_reads_path_from_exact_env() {
    let env = [("HOME", "/h"), ("PATH", "/a:/b")];
    assert!(matches!(
        ChildPath::from_exact_env(env.iter().map(|(k, v)| (*k, *v))),
        ChildPath::Set(path) if path == OsStr::new("/a:/b")
    ));
    let no_path = [("HOME", "/h")];
    assert!(matches!(ChildPath::from_exact_env(no_path.iter().map(|(k, v)| (*k, *v))), ChildPath::Unset));
}
