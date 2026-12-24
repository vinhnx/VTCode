//! Confined rename and trash for one workspace entry.
//!
//! Both act on the entry itself, never on what it points to: only the parent
//! directory is resolved, and it must stay inside the workspace. Following the
//! last component would rename or trash the target of a symlink instead of the
//! link the user picked.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use super::{file_name, missing_entry};

/// Check a same-folder replacement name. Without separators the join onto the
/// parent cannot leave it.
pub(crate) fn validated_file_name(raw: &str) -> Result<&str, String> {
    if raw.trim().is_empty() {
        return Err(rust_i18n::t!("app.files.name_blank").to_string());
    }
    if raw == "." || raw == ".." || raw.contains('/') || raw.chars().any(char::is_control) {
        return Err(rust_i18n::t!("app.files.name_invalid").to_string());
    }
    Ok(raw)
}

/// Locate an existing entry without following it.
fn confined_entry(root: &Path, rel_path: &str) -> Result<PathBuf, String> {
    let relative = Path::new(rel_path);
    let name = relative.file_name().ok_or_else(missing_entry)?;
    if !relative.components().all(|component| matches!(component, Component::Normal(_))) {
        return Err(missing_entry());
    }
    let root = vtcode_commons::paths::canonicalize(root).map_err(|_error| missing_entry())?;
    let parent = root.join(relative.parent().unwrap_or(Path::new("")));
    let parent = vtcode_commons::paths::canonicalize(parent).map_err(|_error| missing_entry())?;
    if !parent.starts_with(&root) {
        return Err(missing_entry());
    }
    let entry = parent.join(name);
    match fs::symlink_metadata(&entry) {
        Ok(_) => Ok(entry),
        Err(_) => Err(missing_entry()),
    }
}

/// Rename one entry inside its own folder and return its new relative path.
/// A failure leaves the filesystem untouched.
pub(crate) fn rename_entry(root: &Path, rel_path: &str, new_name: &str) -> Result<String, String> {
    let name = validated_file_name(new_name)?;
    let source = confined_entry(root, rel_path)?;
    let destination = source.with_file_name(name);
    let taken = || rust_i18n::t!("app.files.name_taken", name = name).to_string();
    // On a case-insensitive volume `readme.md` already "exists" as
    // `README.md`. The inode alone would also match a hard link, which rename
    // leaves in place while reporting success.
    let same_name = file_name(rel_path).to_lowercase() == name.to_lowercase();
    let renamed = if fs::symlink_metadata(&destination).is_err() {
        // Exclusive: the agent may create that name between check and rename.
        rename_exclusive(&source, &destination)
    } else if same_name && is_same_entry(&source, &destination) {
        fs::rename(&source, &destination)
    } else {
        return Err(taken());
    };
    renamed.map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => taken(),
        _ => error.to_string(),
    })?;
    Ok(match rel_path.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/{name}"),
        None => name.to_owned(),
    })
}

fn is_same_entry(a: &Path, b: &Path) -> bool {
    let id = |path| fs::symlink_metadata(path).map(|data| (data.dev(), data.ino())).ok();
    id(a).is_some_and(|a| Some(a) == id(b))
}

/// Rename that fails with `AlreadyExists` instead of replacing.
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some network volumes lack the exclusive form.
        Err(rustix::io::Errno::NOTSUP | rustix::io::Errno::INVAL) => fs::rename(from, to),
        result => result.map_err(Into::into),
    }
}

/// Move one entry to the Trash, where the user can restore it.
pub(crate) fn trash_entry(root: &Path, rel_path: &str) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let entry = confined_entry(root, rel_path)?;
    let path = entry.to_str().ok_or_else(missing_entry)?;
    let url = NSURL::fileURLWithPath_relativeToURL(&NSString::from_str(path), None);
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|error| error.localizedDescription().to_string())
}

/// [`trash_entry`] into a scratch folder, so tests never touch `~/.Trash`.
#[cfg(test)]
pub(crate) fn trash_entry_into(root: &Path, rel_path: &str, trash: &Path) -> Result<(), String> {
    let entry = confined_entry(root, rel_path)?;
    let name = entry.file_name().ok_or_else(missing_entry)?;
    fs::rename(&entry, trash.join(name)).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path().join("workspace");
        fs::create_dir_all(root.join("src")).expect("workspace dir");
        fs::write(root.join("src/a.rs"), "a").expect("fixture");
        fs::write(root.join("src/b.rs"), "b").expect("fixture");
        (dir, root)
    }

    #[test]
    fn names_reject_separators_and_reserved_words() {
        for name in ["notes.md", "with spaces.txt", ".hidden", "名前.rs", "back\\slash"] {
            assert_eq!(validated_file_name(name), Ok(name));
        }
        for name in ["", "  ", ".", "..", "a/b", "/etc", "line\nbreak"] {
            assert!(validated_file_name(name).is_err(), "{name:?} must be rejected");
        }
    }

    #[test]
    fn rename_stays_in_the_folder_and_never_overwrites() {
        let (_dir, root) = workspace();
        assert_eq!(rename_entry(&root, "src/a.rs", "c.rs").as_deref(), Ok("src/c.rs"));
        assert!(rename_entry(&root, "src/c.rs", "b.rs").is_err());
        assert_eq!(fs::read_to_string(root.join("src/b.rs")).unwrap(), "b", "the other file is intact");
        assert_eq!(rename_entry(&root, "src", "lib").as_deref(), Ok("lib"));
        assert!(root.join("lib/c.rs").is_file());
        assert!(rename_entry(&root, "src/c.rs", "d.rs").is_err(), "the old path is gone");
    }

    #[test]
    fn an_exclusive_rename_leaves_a_late_arrival_alone() {
        let (_dir, root) = workspace();
        let (a, b) = (root.join("src/a.rs"), root.join("src/b.rs"));
        assert_eq!(rename_exclusive(&a, &b).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&b).unwrap(), "b");
        assert!(a.is_file());
    }

    #[test]
    fn a_hard_link_of_the_same_file_counts_as_taken() {
        let (_dir, root) = workspace();
        fs::hard_link(root.join("src/a.rs"), root.join("src/link.rs")).unwrap();
        assert!(rename_entry(&root, "src/a.rs", "link.rs").is_err());
        assert!(root.join("src/a.rs").is_file());
    }

    #[test]
    fn a_backslash_in_a_name_never_selects_another_file() {
        let (_dir, root) = workspace();
        fs::write(root.join("src\\a.rs"), "odd").unwrap();
        let snapshot = super::super::model::scan_snapshot(&root, false, || false).unwrap();
        let odd = snapshot.entries.iter().find(|entry| entry.rel_path.contains('\\')).unwrap();
        assert_eq!(rename_entry(&root, &odd.rel_path, "even.rs").as_deref(), Ok("even.rs"));
        assert_eq!(fs::read_to_string(root.join("even.rs")).unwrap(), "odd");
        assert_eq!(fs::read_to_string(root.join("src/a.rs")).unwrap(), "a");
    }

    #[test]
    fn rename_can_change_only_the_case() {
        let (_dir, root) = workspace();
        assert_eq!(rename_entry(&root, "src/a.rs", "A.rs").as_deref(), Ok("src/A.rs"));
        let names: Vec<_> = fs::read_dir(root.join("src"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(names.contains(&"A.rs".into()), "{names:?}");
    }

    #[test]
    fn a_link_is_renamed_and_trashed_itself_not_its_target() {
        let (dir, root) = workspace();
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, "outside").unwrap();
        symlink(&outside, root.join("link")).unwrap();
        assert_eq!(rename_entry(&root, "link", "renamed").as_deref(), Ok("renamed"));
        assert!(fs::symlink_metadata(root.join("renamed")).unwrap().is_symlink());

        let trash = dir.path().join("trash");
        fs::create_dir(&trash).unwrap();
        trash_entry_into(&root, "renamed", &trash).unwrap();
        assert!(fs::symlink_metadata(root.join("renamed")).is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    }

    #[test]
    fn mutations_cannot_reach_outside_the_workspace() {
        let (dir, root) = workspace();
        fs::create_dir(dir.path().join("other")).unwrap();
        fs::write(dir.path().join("other/keep.txt"), "keep").unwrap();
        symlink(dir.path().join("other"), root.join("escape")).unwrap();
        let absolute = dir.path().join("other/keep.txt");
        for path in [
            "escape/keep.txt",
            "../other/keep.txt",
            absolute.to_str().unwrap(),
            "",
            "..",
            "src/../src/a.rs",
        ] {
            assert!(rename_entry(&root, path, "moved.txt").is_err(), "rename {path:?}");
            assert!(trash_entry_into(&root, path, dir.path()).is_err(), "trash {path:?}");
        }
        assert!(absolute.is_file());
    }
}
