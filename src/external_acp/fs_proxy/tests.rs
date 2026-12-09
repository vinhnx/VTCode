use std::fs;
use std::path::{Path, PathBuf};

use agent_client_protocol::v1::schema::{ReadTextFileRequest, WriteTextFileRequest};

use super::{FsProxy, MAX_READ_BYTES};

/// A workspace root inside a scratch directory, so tests can also place
/// files *outside* the root (as siblings) to probe escapes.
struct Scratch {
    _dir: tempfile::TempDir,
    root: PathBuf,
    outside: PathBuf,
}

fn scratch() -> Scratch {
    let dir = tempfile::tempdir().expect("scratch dir");
    let base = vtcode_commons::paths::canonicalize(dir.path()).expect("canonical scratch");
    let root = base.join("workspace");
    let outside = base.join("outside");
    fs::create_dir_all(&root).expect("workspace");
    fs::create_dir_all(&outside).expect("outside");
    Scratch { _dir: dir, root, outside }
}

fn proxy(scratch: &Scratch) -> FsProxy {
    FsProxy::new([scratch.root.as_path()]).expect("proxy")
}

fn read(proxy: &FsProxy, path: &Path, line: Option<u32>, limit: Option<u32>) -> anyhow::Result<String> {
    let request = ReadTextFileRequest::new("s", path).line(line).limit(limit);
    proxy.read_text_file(&request).map(|response| response.content)
}

fn write(proxy: &FsProxy, path: &Path, content: &str) -> anyhow::Result<()> {
    proxy.write_text_file(&WriteTextFileRequest::new("s", path, content)).map(drop)
}

fn refusal(result: anyhow::Result<impl std::fmt::Debug>) -> String {
    format!("{:#}", result.expect_err("request must be refused"))
}

#[test]
fn external_acp_fs_reads_whole_files_and_pages_by_line() {
    let scratch = scratch();
    let proxy = proxy(&scratch);
    let file = scratch.root.join("notes.txt");
    fs::write(&file, "one\r\ntwo\nthree\nfour").expect("fixture");

    assert_eq!(read(&proxy, &file, None, None).expect("whole"), "one\r\ntwo\nthree\nfour");
    assert_eq!(read(&proxy, &file, Some(2), Some(2)).expect("page"), "two\nthree\n");
    assert_eq!(read(&proxy, &file, Some(4), None).expect("tail"), "four");
    // Line 0 is treated as the first line; past the end is empty, not an error.
    assert_eq!(read(&proxy, &file, Some(0), Some(1)).expect("line 0"), "one\r\n");
    assert_eq!(read(&proxy, &file, Some(9), None).expect("past end"), "");
}

#[test]
fn external_acp_fs_refuses_paths_outside_the_root() {
    let scratch = scratch();
    let proxy = proxy(&scratch);
    let secret = scratch.outside.join("secret.txt");
    fs::write(&secret, "token").expect("fixture");

    assert!(refusal(read(&proxy, &secret, None, None)).contains("outside the session workspace"));
    let traversal = scratch.root.join("..").join("outside").join("secret.txt");
    assert!(refusal(read(&proxy, &traversal, None, None)).contains("`..`"));
    assert!(refusal(read(&proxy, Path::new("notes.txt"), None, None)).contains("not an absolute path"));
    assert!(refusal(write(&proxy, &scratch.outside.join("new.txt"), "x")).contains("outside the session workspace"));
    assert!(!scratch.outside.join("new.txt").exists());
    // The root itself is not a file target.
    assert!(refusal(write(&proxy, &scratch.root, "x")).contains("workspace root"));
}

#[cfg(unix)]
#[test]
fn external_acp_fs_follows_symlinks_only_inside_the_root() {
    use std::os::unix::fs::symlink;

    let scratch = scratch();
    let proxy = proxy(&scratch);
    let secret = scratch.outside.join("secret.txt");
    fs::write(&secret, "token").expect("fixture");
    symlink(&secret, scratch.root.join("leak.txt")).expect("file link");
    symlink(&scratch.outside, scratch.root.join("escape")).expect("dir link");
    symlink(scratch.root.join("missing"), scratch.root.join("dangling")).expect("dangling link");
    fs::write(scratch.root.join("real.txt"), "real").expect("fixture");
    symlink(scratch.root.join("real.txt"), scratch.root.join("alias.txt")).expect("inner link");

    assert!(refusal(read(&proxy, &scratch.root.join("leak.txt"), None, None)).contains("outside"));
    assert!(refusal(read(&proxy, &scratch.root.join("escape/secret.txt"), None, None)).contains("outside"));
    assert!(refusal(write(&proxy, &scratch.root.join("leak.txt"), "pwned")).contains("outside"));
    assert!(refusal(write(&proxy, &scratch.root.join("escape/new/file.txt"), "pwned")).contains("outside"));
    assert!(refusal(write(&proxy, &scratch.root.join("dangling"), "x")).contains("cannot resolve"));
    assert_eq!(fs::read_to_string(&secret).expect("secret"), "token");
    assert!(!scratch.outside.join("new").exists());
    assert!(!scratch.root.join("missing").exists());

    // A link that stays inside the root is followed, and the write replaces
    // the file it points at while the link itself survives.
    assert_eq!(read(&proxy, &scratch.root.join("alias.txt"), None, None).expect("alias"), "real");
    write(&proxy, &scratch.root.join("alias.txt"), "updated").expect("write through inner link");
    assert_eq!(fs::read_to_string(scratch.root.join("real.txt")).expect("real"), "updated");
    assert!(
        fs::symlink_metadata(scratch.root.join("alias.txt"))
            .expect("alias")
            .file_type()
            .is_symlink()
    );
}

#[cfg(unix)]
#[test]
fn external_acp_fs_refuses_protected_directories_even_through_symlinks() {
    use std::os::unix::fs::symlink;

    let scratch = scratch();
    let proxy = proxy(&scratch);
    fs::create_dir_all(scratch.root.join(".git")).expect("git dir");
    fs::write(scratch.root.join(".git/config"), "[core]").expect("fixture");
    symlink(scratch.root.join(".git"), scratch.root.join("gitlink")).expect("link into .git");

    for target in [
        ".git/config",
        ".git/hooks/pre-commit",
        "pkg/.vtcode/settings.json",
        ".GIT/HEAD",
        "gitlink/config",
    ] {
        let message = refusal(write(&proxy, &scratch.root.join(target), "x"));
        assert!(message.contains("are not allowed"), "{target}: {message}");
    }
    assert_eq!(fs::read_to_string(scratch.root.join(".git/config")).expect("config"), "[core]");
    assert!(!scratch.root.join(".git/hooks").exists());
    assert!(!scratch.root.join("pkg").exists(), "no parent is created for a refused write");
    // Reading a protected directory is allowed.
    assert_eq!(read(&proxy, &scratch.root.join(".git/config"), None, None).expect("read"), "[core]");
}

#[test]
fn external_acp_fs_writes_create_parents_and_replace_atomically() {
    let scratch = scratch();
    let proxy = proxy(&scratch);
    let nested = scratch.root.join("src/new/mod.rs");
    write(&proxy, &nested, "fn main() {}\n").expect("create");
    assert_eq!(fs::read_to_string(&nested).expect("created"), "fn main() {}\n");

    write(&proxy, &nested, "").expect("truncate to empty");
    assert_eq!(fs::read_to_string(&nested).expect("emptied"), "");
    let leftovers: Vec<_> = fs::read_dir(scratch.root.join("src/new")).expect("dir").collect();
    assert_eq!(leftovers.len(), 1, "no staged temp file is left behind");

    fs::create_dir_all(scratch.root.join("adir")).expect("dir");
    assert!(refusal(write(&proxy, &scratch.root.join("adir"), "x")).contains("not a regular file"));
}

#[cfg(unix)]
#[test]
fn external_acp_fs_write_keeps_the_existing_file_mode() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = scratch();
    let proxy = proxy(&scratch);
    let script = scratch.root.join("run.sh");
    fs::write(&script, "#!/bin/sh\n").expect("fixture");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    write(&proxy, &script, "#!/bin/sh\necho hi\n").expect("rewrite");
    let mode = fs::metadata(&script).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode, 0o755);
}

#[test]
fn external_acp_fs_refuses_oversized_binary_and_directory_reads() {
    let scratch = scratch();
    let proxy = proxy(&scratch);
    let big = scratch.root.join("big.log");
    let file = fs::File::create(&big).expect("big");
    file.set_len(MAX_READ_BYTES + 1).expect("sparse size");
    assert!(refusal(read(&proxy, &big, None, None)).contains("read limit"));

    let at_limit = scratch.root.join("limit.log");
    fs::write(&at_limit, "a".repeat(usize::try_from(MAX_READ_BYTES).expect("cap fits"))).expect("at limit");
    assert_eq!(read(&proxy, &at_limit, Some(1), Some(1)).expect("at limit").len(), 8 * 1024 * 1024);

    fs::write(scratch.root.join("blob.bin"), [0xff, 0xfe, 0x00]).expect("blob");
    assert!(refusal(read(&proxy, &scratch.root.join("blob.bin"), None, None)).contains("not UTF-8"));
    assert!(refusal(read(&proxy, &scratch.root, None, None)).contains("not a regular file"));
    assert!(refusal(read(&proxy, &scratch.root.join("absent.txt"), None, None)).contains("cannot resolve"));
}

#[test]
fn external_acp_fs_accepts_any_of_several_roots() {
    let scratch = scratch();
    let proxy = FsProxy::new([scratch.root.as_path(), scratch.outside.as_path()]).expect("two roots");
    write(&proxy, &scratch.outside.join("shared.txt"), "ok").expect("second root");
    assert_eq!(read(&proxy, &scratch.outside.join("shared.txt"), None, None).expect("read"), "ok");
    assert!(FsProxy::new(std::iter::empty()).is_err());
}
