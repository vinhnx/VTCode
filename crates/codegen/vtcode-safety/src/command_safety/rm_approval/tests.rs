use super::*;
use std::fs;

fn command(args: &[&str]) -> Vec<String> {
    args.iter().map(|argument| (*argument).to_owned()).collect()
}

/// Approval decision with injected mount points, mirroring the production
/// path without touching the host mount table.
fn approval_with_mount_points(
    command: &[String],
    script: Option<&str>,
    working_directory: &Path,
    mount_points: Option<&[PathBuf]>,
) -> bool {
    let targets = recursive_rm_targets(command, script, Some(working_directory));
    if targets.is_empty() {
        return false;
    }
    let Some(mount_points) = mount_points else {
        return true;
    };
    rm_targets_are_sensitive(&targets, &normalized_mount_points(mount_points))
}

/// Sensitivity of a command's recursive-`rm` targets against injected
/// mount points.
fn recursive_rm_targets_are_sensitive(command: &[String], working_directory: &Path, mount_points: &[PathBuf]) -> bool {
    let targets = recursive_rm_targets(command, None, Some(working_directory));
    rm_targets_are_sensitive(&targets, &normalized_mount_points(mount_points))
}

#[test]
fn rm_parser_reads_recursive_options_and_end_of_options_targets() {
    for args in [
        command(&["-r", "/mnt/c"]),
        command(&["-rf", "/mnt/c"]),
        command(&["-fiR", "/mnt/c"]),
        command(&["--recursive", "/mnt/c"]),
    ] {
        let parsed = parse_rm_arguments(&args);
        assert!(parsed.recursive, "expected recursive option: {args:?}");
        assert_eq!(parsed.targets, ["/mnt/c"]);
    }

    let args = command(&["--", "-r", "/mnt/c"]);
    let after_separator = parse_rm_arguments(&args);
    assert!(!after_separator.recursive);
    assert_eq!(after_separator.targets, ["-r", "/mnt/c"]);

    let args = command(&["-fiR", "--", "-target", "/mnt/c"]);
    let parsed = parse_rm_arguments(&args);
    assert!(parsed.recursive);
    assert_eq!(parsed.targets, ["-target", "/mnt/c"]);
}

#[test]
fn recursive_rm_prompts_for_mount_roots_and_immediate_children() {
    let mounts = [PathBuf::from("/"), PathBuf::from("/custom/archive")];
    for target in [
        "/Applications",
        "/Volumes",
        "/Volumes/Backup",
        "/Volumes/Backup/Photos",
        "/media",
        "/media/user/USB/Photos",
        "/mnt/c",
        "/mnt/c/Users",
        "/custom/archive",
        "/custom/archive/Photos",
    ] {
        assert!(
            recursive_rm_targets_are_sensitive(&command(&["rm", "--recursive", target]), Path::new("/tmp"), &mounts),
            "expected prompt for {target}"
        );
    }

    for invocation in [
        command(&["rm", "-r", "/Volumes"]),
        command(&["rm", "-rf", "/Volumes/Backup"]),
        command(&["rm", "-fiR", "/media/user/USB/Photos"]),
        command(&["rm", "--recursive", "/mnt/c/Users"]),
        command(&["rm", "-r", "--", "/custom/archive/Photos"]),
        command(&["bash", "-lc", "rm --recursive /custom/archive/Photos"]),
    ] {
        assert!(
            recursive_rm_targets_are_sensitive(&invocation, Path::new("/tmp"), &mounts),
            "expected prompt for {invocation:?}"
        );
    }

    for target in [
        "/Volumes/Backup/Photos/2026",
        "/custom/archive/Photos/2026",
        "/tmp/project/target",
    ] {
        assert!(
            !recursive_rm_targets_are_sensitive(&command(&["rm", "-r", target]), Path::new("/tmp"), &mounts),
            "ordinary nested target should not be newly classified: {target}"
        );
    }
}

#[test]
fn recursive_rm_resolves_relative_targets_from_working_directory() {
    let temp_dir = tempfile::tempdir().expect("temporary directory");
    let mount_point = temp_dir.path().join("drive");
    fs::create_dir_all(mount_point.join("Projects")).expect("create mount fixture");
    let mounts = [mount_point.clone()];

    assert!(recursive_rm_targets_are_sensitive(&command(&["rm", "-rf", "Projects"]), &mount_point, &mounts));
    assert!(recursive_rm_targets_are_sensitive(&command(&["rm", "-r", "--", "Projects"]), &mount_point, &mounts));
    assert!(!recursive_rm_targets_are_sensitive(
        &command(&["rm", "--", "-r", "Projects"]),
        &mount_point,
        &mounts
    ));
}

#[test]
fn recursive_rm_after_shell_directory_changes_requires_approval() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup")];

    for script in [
        "cd /Volumes/Backup && rm --recursive Photos",
        "cd /Volumes/Backup && rm --recursive Photos &&",
        "'cd' /Volumes/Backup && 'rm' '--recursive' 'Photos'",
        "$'cd' /Volumes/Backup && rm --recursive Photos",
        "builtin cd /Volumes/Backup; rm -r Photos",
        "command -- cd /Volumes/Backup && rm -R Photos",
        "pushd /Volumes/Backup && rm --recursive Photos",
        "popd; rm --recursive Photos",
        "if cd /Volumes/Backup; then rm --recursive Photos; fi",
        "(cd /Volumes/Backup && rm --recursive Photos)",
        "cd /Volumes/Backup && sh -c 'rm --recursive Photos'",
        "sh -c 'cd /Volumes/Backup && rm --recursive Photos'",
        // Flattening cannot establish directory scope or ordering safely.
        "rm --recursive Photos; cd /Volumes/Backup",
    ] {
        assert!(
            approval_with_mount_points(&command(&["bash", "-lc", script]), None, project.path(), Some(&mounts),),
            "relative recursive target needs approval with uncertain directory: {script}"
        );
    }

    let absolute_cleanup =
        format!("cd /Volumes/Backup && rm --recursive '{}'", project.path().join("build/cache").display());
    for script in [
        "rm --recursive Photos",
        "echo cd /Volumes/Backup && rm --recursive Photos",
        "cd /Volumes/Backup && rm -- Photos",
        absolute_cleanup.as_str(),
    ] {
        assert!(
            !approval_with_mount_points(&command(&["bash", "-lc", script]), None, project.path(), Some(&mounts),),
            "known ordinary targets or nonrecursive deletes should retain their classification: {script}"
        );
    }
}

#[test]
fn recursive_rm_preserves_directory_uncertainty_from_command_wrappers() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup")];
    for invocation in [
        command(&["sudo", "--chdir", "/Volumes/Backup", "rm", "--recursive", "Photos"]),
        command(&["sudo", "--chdir=/Volumes/Backup", "rm", "--recursive", "Photos"]),
        command(&[
            "env",
            "MODE=test",
            "sudo",
            "--chdir=/Volumes/Backup",
            "rm",
            "--recursive",
            "Photos",
        ]),
        command(&["sudo", "--chdir=/Volumes/Backup", "sh", "-c", "rm --recursive Photos"]),
    ] {
        assert!(!super::super::command_might_be_dangerous(&invocation));
        assert!(
            approval_with_mount_points(&invocation, None, project.path(), Some(&mounts)),
            "a directory-changing wrapper must invalidate relative target context: {invocation:?}"
        );
    }

    let absolute_cleanup = project.path().join("build/cache");
    for invocation in [
        command(&["sudo", "-u", "root", "rm", "--recursive", "Photos"]),
        command(&["sudo", "-C", "3", "rm", "--recursive", "Photos"]),
        command(&[
            "sudo",
            "--chdir=/Volumes/Backup",
            "rm",
            "--recursive",
            absolute_cleanup.to_str().unwrap(),
        ]),
    ] {
        assert!(
            !approval_with_mount_points(&invocation, None, project.path(), Some(&mounts)),
            "ordinary wrappers and absolute project targets retain their classification: {invocation:?}"
        );
    }
}

#[test]
fn recursive_rm_with_unresolved_targets_fails_closed() {
    let command = command(&["rm", "--recursive", "$TARGET"]);
    assert!(recursive_rm_targets_are_sensitive(&command, Path::new("/tmp"), &[]));
    assert!(approval_with_mount_points(&command, None, Path::new("/tmp"), Some(&[])));
}

#[test]
fn ordinary_recursive_project_cleanup_stays_unchanged_with_mount_data() {
    let temp_dir = tempfile::tempdir().expect("temporary directory");
    let target = temp_dir.path().join("build/cache");
    fs::create_dir_all(&target).expect("create project fixture");
    let command = command(&["rm", "--recursive", "build/cache"]);
    let mount_points = [PathBuf::from("/"), PathBuf::from("/custom/archive")];

    assert!(!approval_with_mount_points(&command, None, temp_dir.path(), Some(&mount_points)));
}

#[test]
fn recursive_rm_requires_approval_when_mount_data_is_unavailable() {
    let command = command(&["rm", "--recursive", "build/cache"]);
    assert!(approval_with_mount_points(&command, None, Path::new("/tmp/project"), None));
}

#[test]
fn mount_tables_decode_paths_and_reject_incomplete_data() {
    let linux =
        parse_linux_mount_info("36 25 0:32 / /mnt/My\\040Drive rw - ext4 /dev/sda1 rw\n").expect("valid mountinfo");
    assert_eq!(linux, [PathBuf::from("/mnt/My Drive")]);
    assert!(parse_bsd_mount_output("/dev/disk3 on /Volumes/My\\040Drive (apfs, local)\n").is_some());
    assert!(parse_linux_mount_info("malformed\n").is_none());
    assert!(parse_bsd_mount_output("malformed\n").is_none());
}

/// A compound command string is tokenized before it reaches the safety
/// layer, so the shell structure only survives in the script text. The
/// script view must still find the recursive delete behind a non-`rm`
/// first token.
#[test]
fn compound_command_scripts_cannot_hide_a_recursive_delete() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup")];
    let compound = command(&["cd", "/Volumes/Backup", "&&", "rm", "--recursive", "Photos"]);

    // The tokenized argv alone carries no shell structure.
    assert!(
        !approval_with_mount_points(&compound, None, project.path(), Some(&mounts)),
        "the argv view alone cannot classify a compound command"
    );
    // The script view recovers the delete and keeps it reviewable.
    assert!(
        approval_with_mount_points(
            &compound,
            Some("cd /Volumes/Backup && rm --recursive Photos"),
            project.path(),
            Some(&mounts)
        ),
        "a compound command must not hide a mounted recursive delete"
    );

    // Asymmetric boundary: the same compound shape without a recursive
    // delete stays unclassified, and a relative delete in an ordinary
    // project directory stays unclassified.
    assert!(!approval_with_mount_points(
        &command(&["cd", "/Volumes/Backup", "&&", "rm", "Photos"]),
        Some("cd /Volumes/Backup && rm Photos"),
        project.path(),
        Some(&mounts)
    ));
    assert!(!approval_with_mount_points(
        &command(&["rm", "--recursive", "build"]),
        Some("rm --recursive build"),
        project.path(),
        Some(&mounts)
    ));
}

/// Short-option clusters and wrapped interpreters carry the script too; a
/// fixed `-c|-lc|-ilc` list let `-lic`, `-icl`, `-x -c` and `dash -c` hide a
/// mounted recursive delete.
#[test]
fn clustered_shell_flags_cannot_hide_a_recursive_delete() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup")];
    let script = "rm --recursive /Volumes/Backup/Photos";
    for invocation in [
        command(&["bash", "-lic", script]),
        command(&["bash", "-icl", script]),
        command(&["bash", "-x", "-c", script]),
        // A bare `-`/`+` is an option marker, not the script: bash still runs
        // the mounted delete that follows it.
        command(&["bash", "-c", "-", script]),
        command(&["bash", "-c", "+", script]),
        command(&["bash", "-c", "--", script]),
        command(&["dash", "-c", script]),
        command(&["ksh", "-lc", script]),
        command(&["env", "bash", "-lic", script]),
    ] {
        assert!(
            approval_with_mount_points(&invocation, None, project.path(), Some(&mounts)),
            "a clustered shell flag must not hide a mounted recursive delete: {invocation:?}"
        );
    }

    // Asymmetric boundary: the same shapes with an ordinary target, and a
    // shell without an inline script, stay unclassified.
    assert!(!approval_with_mount_points(
        &command(&["bash", "-lic", "rm --recursive build"]),
        None,
        project.path(),
        Some(&mounts)
    ));
    assert!(!approval_with_mount_points(
        &command(&["bash", "-il", "/Volumes/Backup/clean.sh"]),
        None,
        project.path(),
        Some(&mounts)
    ));
}

/// A shell builtin that runs the next word must not hide the delete.
#[test]
fn eval_and_trap_text_cannot_hide_a_recursive_delete() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup")];
    for (script, expected) in [
        ("eval 'rm --recursive /Volumes/Backup/Photos'", true),
        ("eval rm --recursive /Volumes/Backup/Photos", true),
        ("trap 'rm --recursive /Volumes/Backup/Photos' EXIT", true),
        ("eval 'cd /Volumes/Backup'; rm --recursive Photos", true),
        ("trap 'rm --recursive build' EXIT", false),
        ("eval 'rm --recursive build'", false),
    ] {
        let argv = command(&["bash", "-c", script]);
        let approval = approval_with_mount_points(&argv, Some(script), project.path(), Some(&mounts));
        assert_eq!(approval, expected, "{script:?}");
    }
    // Hostile nesting must end quickly instead of exhausting the stack.
    let nested = format!("{}rm --recursive build", "command eval ".repeat(5_000));
    assert!(approval_with_mount_points(&[], Some(&nested), project.path(), Some(&mounts)));
}

#[test]
fn builtin_prefix_cannot_hide_a_recursive_delete() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup")];
    for invocation in [
        command(&["command", "rm", "--recursive", "/Volumes/Backup/Photos"]),
        command(&["builtin", "rm", "--recursive", "/Volumes/Backup/Photos"]),
        command(&["command", "--", "rm", "--recursive", "/Volumes/Backup/Photos"]),
    ] {
        assert!(
            approval_with_mount_points(&invocation, None, project.path(), Some(&mounts)),
            "a builtin prefix must not hide a mounted recursive delete: {invocation:?}"
        );
    }

    // A lookup is not a delete.
    assert!(!approval_with_mount_points(&command(&["command", "-v", "rm"]), None, project.path(), Some(&mounts)));
}

/// The script view must not turn ordinary commands into approvals.
#[test]
fn script_view_keeps_ordinary_commands_unclassified() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup"), PathBuf::from("/")];

    for script in [
        "ls -la",
        "cargo fmt --all",
        "echo 'rm -rf /'",
        "grep -r rm src",
        "rm build/cache",
        "rm -f build/cache",
    ] {
        assert!(
            !approval_with_mount_points(&command(&["sh", "-c", script]), Some(script), project.path(), Some(&mounts),),
            "ordinary command must not require approval: {script}"
        );
    }
}

/// A malformed script cannot be proven to delete only ordinary paths, so
/// it stays on the approval path instead of failing open.
#[test]
fn malformed_recursive_script_fails_closed() {
    let project = tempfile::tempdir().expect("project directory");
    let mounts = [PathBuf::from("/Volumes/Backup")];
    let malformed = "rm --recursive 'unterminated";

    assert!(approval_with_mount_points(
        &command(&["sh", "-c", malformed]),
        Some(malformed),
        project.path(),
        Some(&mounts),
    ));
}
