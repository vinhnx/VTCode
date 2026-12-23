//! Opening files and folders in other apps, and finding which apps are here.
//!
//! Every launch resolves its target first and passes a fixed argument list to
//! `/usr/bin/open`, never a shell command.

use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::{missing_entry, resolve_readable};
use crate::desktop::preferences::ExternalEditor;
use crate::desktop::strings::bundle;

/// Entries inspected per application folder.
const MAX_APP_ENTRIES: usize = 512;
/// `Info.plist` bytes read per app.
const MAX_INFO_PLIST_BYTES: u64 = 256 * 1024;

/// Open one workspace file in `app`. Finder reveals it, and a terminal opens at
/// its folder.
pub(crate) fn open_file(root: &Path, rel_path: &str, app: ExternalEditor) -> Result<(), String> {
    let path = resolve_readable(root, Path::new(rel_path)).ok_or_else(missing_entry)?;
    let target = if app.is_terminal() {
        path.parent().ok_or_else(missing_entry)?
    } else {
        &path
    };
    open(app, target)
}

/// Open `terminal` at a folder.
pub(crate) fn open_terminal(folder: &Path, terminal: ExternalEditor) -> Result<(), String> {
    if !terminal.is_terminal() || !folder.is_dir() {
        return Err(missing_entry());
    }
    open(terminal, folder)
}

/// `-t` matters for the system default: without it, opening a script or an app
/// bundle from the workspace would run it.
fn open(app: ExternalEditor, target: &Path) -> Result<(), String> {
    let mut args: Vec<&OsStr> = match (app, app.bundle_id()) {
        (_, Some(id)) => vec!["-b".as_ref(), id.as_ref()],
        (ExternalEditor::Finder, None) => vec!["-R".as_ref()],
        (_, None) => vec!["-t".as_ref()],
    };
    args.push(target.as_os_str());
    run_open(&args)
}

#[cfg(not(test))]
fn run_open(args: &[&OsStr]) -> Result<(), String> {
    let output = std::process::Command::new("/usr/bin/open")
        .args(args)
        .output()
        .map_err(|error| rust_i18n::t!("app.files.launch_failed", error = error.to_string()).to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(rust_i18n::t!("app.files.open_failed").to_string())
    }
}

/// Tests record the launch: a real one would open apps on the developer's Mac.
#[cfg(test)]
#[expect(clippy::unnecessary_wraps, reason = "Matches the signature of the real launch.")]
fn run_open(args: &[&OsStr]) -> Result<(), String> {
    let args = args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
    test_support::LAUNCHES.with_borrow_mut(|launches| launches.push(args));
    Ok(())
}

/// Folders that hold installed apps.
#[cfg(not(test))]
pub(crate) fn app_roots() -> Vec<PathBuf> {
    let user = dirs::home_dir().map(|home| home.join("Applications"));
    std::iter::once(PathBuf::from("/Applications")).chain(user).collect()
}

#[cfg(test)]
pub(crate) fn app_roots() -> Vec<PathBuf> {
    test_support::APP_ROOTS.with_borrow(Clone::clone)
}

/// The supported apps installed under `roots`, matched by bundle identifier
/// because people rename app bundles.
pub(crate) fn installed_apps(roots: &[PathBuf]) -> Vec<ExternalEditor> {
    let identifiers: Vec<String> = roots
        .iter()
        .filter_map(|root| fs::read_dir(root).ok())
        .flat_map(|entries| entries.flatten().take(MAX_APP_ENTRIES))
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case(bundle::APP_EXTENSION))
        })
        .filter_map(|app| bundle_identifier(&app))
        .collect();
    ExternalEditor::DETECTABLE
        .into_iter()
        .filter(|app| app.bundle_id().is_some_and(|id| identifiers.iter().any(|found| found == id)))
        .collect()
}

fn bundle_identifier(app: &Path) -> Option<String> {
    let path = app.join(bundle::CONTENTS_DIR).join(bundle::INFO_PLIST);
    // Opening a fifo or a device could block forever.
    if !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let _read = fs::File::open(path)
        .ok()?
        .take(MAX_INFO_PLIST_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    plist::from_bytes::<plist::Value>(&bytes)
        .ok()?
        .into_dictionary()?
        .remove("CFBundleIdentifier")?
        .into_string()
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    std::thread_local! {
        pub(super) static LAUNCHES: RefCell<Vec<Vec<String>>> = const { RefCell::new(Vec::new()) };
        pub(super) static APP_ROOTS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    /// Arguments of each `/usr/bin/open` call since the last one of these.
    pub(crate) fn take_launches() -> Vec<Vec<String>> {
        LAUNCHES.take()
    }

    pub(crate) fn set_app_roots(roots: Vec<PathBuf>) {
        APP_ROOTS.set(roots);
    }

    /// Put an app bundle with this identifier in `root`.
    pub(crate) fn install_app(root: &Path, name: &str, identifier: &str) {
        let contents = root.join(name).join("Contents");
        std::fs::create_dir_all(&contents).expect("app bundle");
        let plist = format!(
            "<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{identifier}</string></dict></plist>"
        );
        std::fs::write(contents.join("Info.plist"), plist).expect("Info.plist");
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::test_support::{install_app, take_launches};
    use super::*;

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = vtcode_commons::paths::canonicalize(dir.path())
            .expect("real path")
            .join("workspace");
        fs::create_dir_all(root.join("src")).expect("workspace");
        (dir, root)
    }

    #[test]
    fn each_app_gets_one_literal_argument_for_its_target() {
        let (_dir, root) = workspace();
        let name = "src/-weird $(touch nope).rs";
        fs::write(root.join(name), "").unwrap();
        let (file, folder) = (root.join(name), root.join("src"));
        for (app, flags, target) in [
            (ExternalEditor::System, &["-t"][..], &file),
            (ExternalEditor::Finder, &["-R"], &file),
            (ExternalEditor::VsCode, &["-b", "com.microsoft.VSCode"], &file),
            (ExternalEditor::Sublime, &["-b", "com.sublimetext.4"], &file),
            (ExternalEditor::Xcode, &["-b", "com.apple.dt.Xcode"], &file),
            (ExternalEditor::AndroidStudio, &["-b", "com.google.android.studio"], &file),
            (ExternalEditor::Terminal, &["-b", "com.apple.Terminal"], &folder),
            (ExternalEditor::ITerm2, &["-b", "com.googlecode.iterm2"], &folder),
            (ExternalEditor::Ghostty, &["-b", "com.mitchellh.ghostty"], &folder),
            (ExternalEditor::Rex, &["-b", "com.superlogical.rex"], &folder),
        ] {
            open_file(&root, name, app).unwrap();
            let mut expected: Vec<String> = flags.iter().map(ToString::to_string).collect();
            expected.push(target.display().to_string());
            assert_eq!(take_launches(), [expected], "{app:?}");
        }
    }

    #[test]
    fn nothing_opens_outside_the_workspace_or_without_a_real_target() {
        let (dir, root) = workspace();
        fs::write(dir.path().join("secret.txt"), "secret").unwrap();
        symlink(dir.path().join("secret.txt"), root.join("link.txt")).unwrap();
        for app in [ExternalEditor::System, ExternalEditor::VsCode, ExternalEditor::Terminal] {
            for path in ["link.txt", "../secret.txt", "src", "src/../../secret.txt", "missing.rs"] {
                assert!(open_file(&root, path, app).is_err(), "{path} must not open in {app:?}");
            }
        }
        assert!(open_terminal(&root.join("missing"), ExternalEditor::Terminal).is_err());
        assert!(open_terminal(&root, ExternalEditor::VsCode).is_err(), "not a terminal");
        assert!(take_launches().is_empty());
    }

    #[test]
    fn installed_apps_match_by_identifier_across_roots() {
        let (system, user) = (tempfile::TempDir::new().unwrap(), tempfile::TempDir::new().unwrap());
        install_app(system.path(), "Renamed.app", "com.mitchellh.ghostty");
        install_app(system.path(), "Visual Studio Code.app", "com.example.impostor");
        install_app(system.path(), "Not an app", "com.apple.dt.Xcode");
        install_app(user.path(), "Code.APP", "com.microsoft.VSCode");
        fs::create_dir_all(user.path().join("Broken.app/Contents")).unwrap();
        fs::write(user.path().join("Broken.app/Contents/Info.plist"), "not a plist").unwrap();

        let roots = [
            system.path().to_owned(),
            user.path().join("missing"),
            user.path().to_owned(),
        ];
        assert_eq!(installed_apps(&roots), [ExternalEditor::VsCode, ExternalEditor::Ghostty]);
    }
}
