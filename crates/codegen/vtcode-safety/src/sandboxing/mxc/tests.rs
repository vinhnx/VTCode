use std::fs;

use super::*;
use crate::sandboxing::NetworkAllowlistEntry;

/// A canonical temporary folder with a workspace in it.
fn workspace() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().expect("root");
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).expect("workspace");
    let workspace = canonicalize(workspace).expect("canonical workspace");
    (root, workspace)
}

fn policy(workspace: &Path, sensitive: &[&Path]) -> SandboxPolicy {
    let sensitive = sensitive
        .iter()
        .map(|path| SensitivePath::new(path.display().to_string()))
        .collect();
    SandboxPolicy::workspace_write_with_sensitive_paths(vec![workspace.to_path_buf()], sensitive)
}

fn launch(policy: &SandboxPolicy, cwd: &Path) -> Result<MxcLaunch, SandboxTransformError> {
    MxcLaunch::new(PathBuf::from(EXECUTABLE_NAME), policy, cwd)
}

#[test]
fn workspace_is_writable_and_its_protected_folders_are_read_only() {
    let (_root, workspace) = workspace();
    let launch = launch(&SandboxPolicy::workspace_write(vec![workspace.clone()]), &workspace).expect("launch");

    assert_eq!(launch.writable, vec![workspace.clone()]);
    for name in crate::sandboxing::PROTECTED_WRITABLE_ROOT_DIR_NAMES {
        assert!(launch.read_only.contains(&workspace.join(name)), "{name}");
    }
    assert_eq!(launch.held_folders, vec![workspace]);
    assert!(!launch.network_access);
}

#[test]
fn read_only_policy_has_no_writable_folder() {
    let (_root, workspace) = workspace();
    let launch = launch(&SandboxPolicy::read_only(), &workspace).expect("launch");

    assert!(launch.writable.is_empty());
    assert!(launch.held_folders.is_empty());
}

#[test]
fn hidden_files_are_denied_and_their_folders_are_held() {
    let (_root, workspace) = workspace();
    let nested = workspace.join("app").join("config");
    fs::create_dir_all(&nested).expect("folders");
    let secret = nested.join("secret.txt");
    fs::write(&secret, "dummy").expect("secret");
    fs::write(workspace.join(".env"), "dummy").expect("env");

    let launch = launch(&policy(&workspace, &[&secret]), &workspace).expect("launch");

    assert!(launch.denied.contains(&secret));
    assert!(launch.denied.contains(&workspace.join(".env")));
    assert!(launch.held_folders.contains(&nested));
}

#[test]
fn a_rule_below_a_missing_folder_covers_that_folder() {
    let (_root, workspace) = workspace();
    let secret = workspace.join("missing").join("deeper").join("secret.txt");

    let launch = launch(&policy(&workspace, &[&secret]), &workspace).expect("launch");

    assert!(launch.denied.contains(&workspace.join("missing")));
}

#[test]
fn a_writable_folder_cannot_reopen_a_hidden_one() {
    let (root, workspace) = workspace();
    let hidden = canonicalize(root.path()).expect("root");
    let error = launch(&policy(&workspace, &[&hidden]), &workspace).expect_err("hidden working directory");
    assert!(error.to_string().contains("hides"), "{error}");

    let git = workspace.join(".git");
    fs::create_dir(&git).expect("git");
    let launch = launch(&policy(&workspace, &[]), &git).expect("launch");
    assert_eq!(launch.writable, vec![workspace]);
}

/// Make `link` a link to the folder `target`: a junction on Windows, because
/// symbolic links need Developer Mode.
fn link_folder(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("link");
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .args([link, target])
            .output()
            .expect("mklink")
            .status
            .success()
    );
}

#[test]
fn a_protected_path_behind_a_link_is_refused() {
    for name in [".vscode", "app"] {
        let (root, workspace) = workspace();
        let target = root.path().join("target");
        fs::create_dir(&target).expect("target");
        link_folder(&workspace.join(name), &target);

        let secret = workspace.join("app").join("secret.txt");
        let error = launch(&policy(&workspace, &[&secret]), &workspace).expect_err("link");
        assert!(error.to_string().contains("link"), "{error}");
    }
}

#[test]
fn a_link_that_a_command_could_have_made_does_not_become_writable() {
    let (root, workspace) = workspace();
    let target = root.path().join("target");
    fs::create_dir(&target).expect("target");
    let link = workspace.join("nested");
    link_folder(&link, &target);

    // As a second writable folder, and as the working folder.
    for (roots, cwd) in [
        (vec![workspace.clone(), link.clone()], &workspace),
        (vec![workspace.clone()], &link),
    ] {
        let error = launch(&SandboxPolicy::workspace_write(roots), cwd).expect_err("link in a writable folder");
        assert!(error.to_string().contains("link"), "{error}");
    }
}

#[test]
fn a_link_outside_the_writable_folders_keeps_working() {
    let (root, workspace) = workspace();
    let link = root.path().join("link");
    link_folder(&link, &workspace);

    let launch = launch(&policy(&link, &[]), &link).expect("launch");
    assert_eq!(launch.writable.first(), Some(&workspace));
}

#[test]
fn writable_folders_are_held() {
    let (_root, workspace) = workspace();
    let nested = workspace.join("nested");
    fs::create_dir(&nested).expect("nested");

    let launch = launch(&policy(&workspace, &[]), &nested).expect("launch");
    assert!(launch.held_folders.contains(&workspace) && launch.held_folders.contains(&nested));
}

#[test]
fn hostname_allowlists_are_refused() {
    let (_root, workspace) = workspace();
    let policy = SandboxPolicy::read_only_with_network(vec![NetworkAllowlistEntry::https("api.example.com")]);
    let error = launch(&policy, &workspace).expect_err("allowlist");
    assert!(error.to_string().contains("allowlist"), "{error}");
}

#[test]
fn request_carries_the_policy_and_only_the_given_environment() {
    let mut launch = MxcLaunch {
        executable: PathBuf::from(EXECUTABLE_NAME),
        writable: vec![PathBuf::from("C:\\work")],
        read_only: vec![PathBuf::from("C:\\work\\.git")],
        denied: vec![PathBuf::from("C:\\work\\.env"), PathBuf::from("D:\\")],
        held_folders: vec![PathBuf::from("C:\\work")],
        network_access: false,
    };
    let request = launch.request("tool.exe", Path::new("C:\\work"), &["NAME=value".to_string()]);

    assert_eq!(request["process"]["env"], json!(["NAME=value"]));
    assert_eq!(request["filesystem"]["readwritePaths"], json!(["C:\\work"]));
    assert_eq!(request["filesystem"]["deniedPaths"], json!(["C:\\work\\.env", "D:\\"]));
    let readable = request["filesystem"]["readonlyPaths"].as_array().expect("read-only paths");
    assert!(readable.contains(&json!("C:\\")) && readable.contains(&json!("C:\\work\\.git")));
    assert!(!readable.contains(&json!("D:\\")), "a hidden drive must not be readable");
    for rule in [
        &request["network"]["egress"]["default"],
        &request["network"]["ingress"]["default"],
        &request["network"]["ingress"]["hostLoopback"],
    ] {
        assert_eq!(rule, "deny");
    }

    launch.network_access = true;
    let request = launch.request("tool.exe", Path::new("C:\\work"), &[]);
    assert_eq!(request["network"]["egress"]["default"], "allow");
}

#[test]
fn launch_survives_the_command_line_round_trip() {
    let (_root, workspace) = workspace();
    let launch = launch(&SandboxPolicy::workspace_write(vec![workspace.clone()]), &workspace).expect("launch");
    let json = serde_json::to_string(&launch).expect("serialize");
    assert_eq!(serde_json::from_str::<MxcLaunch>(&json).expect("deserialize"), launch);
}

/// A folder laid out like an MXC release, with an empty executable.
fn install_mxc(folder: &Path) -> PathBuf {
    let bin = folder.join(EXECUTABLE_ARCH);
    fs::create_dir_all(&bin).expect("install folder");
    fs::write(bin.join(EXECUTABLE_NAME), "").expect("executable");
    canonicalize(bin.join(EXECUTABLE_NAME)).expect("canonical executable")
}

#[test]
fn executable_comes_only_from_an_absolute_bin_dir() {
    let (root, workspace) = workspace();
    let installed = root.path().join("mxc");
    let executable = install_mxc(&installed);
    let find = |bin_dir: Option<&Path>| find_executable(bin_dir.map(Path::as_os_str), std::slice::from_ref(&workspace));

    assert_eq!(find(Some(&installed)).expect("installed"), executable);
    for bin_dir in [None, Some(Path::new(".")), Some(root.path())] {
        let error = find(bin_dir).expect_err("not installed").to_string();
        assert!(error.contains("not found") && error.contains(BIN_DIR_ENV), "{error}");
    }
}

#[test]
fn executable_that_a_command_could_have_replaced_is_refused() {
    let (root, workspace) = workspace();
    let installed = root.path().join("mxc");
    let _ = install_mxc(&installed);
    let inside = workspace.join("tools");
    let _ = install_mxc(&inside);
    // One link leads out of the workspace, the other leads into it.
    let link_inside = workspace.join("link");
    link_folder(&link_inside, &installed);
    let link_outside = root.path().join("link");
    link_folder(&link_outside, &inside);

    for bin_dir in [inside, link_inside, link_outside] {
        let error = find_executable(Some(bin_dir.as_os_str()), std::slice::from_ref(&workspace))
            .expect_err("replaceable executable")
            .to_string();
        assert!(error.contains("not safe to start"), "{error}");
    }
}

#[test]
fn only_the_enforcing_tier_is_accepted() {
    assert!(require_supported_tier(br#"{"tier":"base-container"}"#).is_ok());
    for output in [&br#"{"tier":"appcontainer"}"#[..], b"{}", b"", b"not json"] {
        assert!(require_supported_tier(output).is_err());
    }
    let error = require_supported_tier(b"{}").expect_err("unknown tier").to_string();
    assert!(error.contains("26100.9278"), "{error}");
}
